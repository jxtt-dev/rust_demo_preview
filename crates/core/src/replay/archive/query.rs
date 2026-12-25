//! Archive and demo queries: players, chat, activity, and snapshots.
//!
//! The player and chat helpers accept archives and demos; snapshots accept
//! archives only. Activity is read during validation.

use std::fs::File;
use std::io::Read;
use std::ops::ControlFlow;
use std::path::Path;

use zip::ZipArchive;

use super::super::driver::decode_demo_events;
use super::super::error::{ArchiveError, QueryError, ReplayError};
use super::super::pack::{PackFile, is_pack};
use super::super::players::{PlayerCatalog, recorder_from_client};
use super::{
    CheckpointShards, ReplayArchive, check_aux_kind, check_checkpoint_entities, check_query_time,
    parse_timeline_chunk, read_entry_bounded,
};
use crate::contract::{
    self, ActivityEvent, Checkpoint, CoverageGapKind, Event, JsonKind, JsonReadError,
    PlayerCatalog as PlayerCatalogDocument, PlayerCatalogEntry, TimelineEntry,
};
use crate::decode::DecodeCoverage;
use crate::limits::{MAX_SAFE_INTEGER, MAX_STRING_BYTES};
use crate::state::{Snapshot, World};

impl ReplayArchive {
    /// Return all main timeline events in index order.
    ///
    /// This reads the whole timeline and collects every event, so the returned
    /// vector grows with the number of events. Use [`Self::snapshot`] for
    /// bounded state at one time.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] on corrupt entries or invalid event order.
    pub fn events(&self, after_seq: i64, until_ms: Option<u64>) -> Result<Vec<Event>, ReplayError> {
        if after_seq < -1 || (after_seq >= 0 && after_seq.cast_unsigned() > MAX_SAFE_INTEGER) {
            return Err(QueryError::Cursor { cursor: after_seq }.into());
        }
        if let Some(until) = until_ms {
            check_query_time(until, self.manifest.duration_ms)?;
        }
        let mut archive = self.open_zip()?;
        let mut out = Vec::new();
        self.for_each_event(&mut archive, after_seq, until_ms, &mut |event| {
            out.push(event);
            Ok(())
        })?;
        Ok(out)
    }

    /// Chat log records up to an optional time bound.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] on corrupt entries.
    pub fn chat(&self, until_ms: Option<u64>) -> Result<Vec<Event>, ReplayError> {
        if let Some(until) = until_ms {
            check_query_time(until, self.manifest.duration_ms)?;
        }
        self.read_aux_log(&self.manifest.aux.chat, until_ms, "chat.message")
    }

    /// Activity log records up to an optional time bound.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] on corrupt entries.
    #[cfg(test)]
    pub(crate) fn activity(
        &self,
        until_ms: Option<u64>,
    ) -> Result<Vec<ActivityEvent>, ReplayError> {
        if let Some(until) = until_ms {
            check_query_time(until, self.manifest.duration_ms)?;
        }
        let mut archive = self.open_zip()?;
        let mut out = Vec::new();
        for item in &self.manifest.aux.activity {
            if until_ms.is_some_and(|until| item.first_t_ms > until) {
                break;
            }
            let values: Vec<ActivityEvent> =
                Self::read_records(&mut archive, &item.path, item.bytes, item.records)?;
            append_activity_chunk(values, item, self.manifest.duration_ms, until_ms, &mut out)?;
        }
        Ok(out)
    }

    /// Player catalog entries in numeric Steam ID order.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] on corrupt catalog bytes.
    pub fn players(&self) -> Result<Vec<PlayerCatalogEntry>, ReplayError> {
        let mut archive = self.open_zip()?;
        self.players_in(&mut archive)
    }

    /// Player catalog entries read through an open archive handle.
    pub(super) fn players_in(
        &self,
        archive: &mut ZipArchive<File>,
    ) -> Result<Vec<PlayerCatalogEntry>, ReplayError> {
        let item = &self.manifest.aux.players;
        let data = read_entry_bounded(archive, &item.path, item.bytes)?;
        let final_seq = self.manifest.events.last().map(|entry| entry.last_seq);
        decode_player_catalog(&data, item, self.manifest.duration_ms, final_seq)
    }

    /// Restore the visible world at `t_ms`.
    ///
    /// The checkpoint cursor may lie inside an event chunk. Restore applies the
    /// checkpoint state, then the later events up to `t_ms`. The checkpoint
    /// records come from the archive and are applied without validation; `open`
    /// and [`Self::events`] check only the timeline. Call [`Self::validate`]
    /// first when the archive is untrusted, because a forged checkpoint can skip
    /// events.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] on out-of-range times or corrupt state.
    pub fn snapshot(&self, t_ms: u64) -> Result<Snapshot, ReplayError> {
        check_query_time(t_ms, self.manifest.duration_ms)?;
        let checkpoint = covering_checkpoint(self, t_ms);
        check_checkpoint_entities(checkpoint)?;
        let mut archive = self.open_zip()?;
        let mut shards: CheckpointShards<'_, '_> =
            Self::checkpoint_records(&mut archive, checkpoint);
        let mut world = World::new();
        let restored = world.restore(checkpoint, &mut shards);
        if let Some(error) = shards.error {
            return Err(error);
        }
        restored.map_err(ReplayError::Contract)?;
        self.for_each_event(&mut archive, world.after_seq(), Some(t_ms), &mut |event| {
            world.apply_validated(&event).map_err(ReplayError::Contract)
        })?;
        Ok(world.snapshot(t_ms))
    }
}

fn covering_checkpoint(archive: &ReplayArchive, t_ms: u64) -> &Checkpoint {
    archive
        .manifest()
        .checkpoints
        .iter()
        .rev()
        .find(|item| item.t_ms <= t_ms)
        .expect("manifest validation requires a root checkpoint at t = 0")
}

/// Check one activity chunk and append its rows up to `until_ms`.
pub(super) fn append_activity_chunk(
    values: Vec<ActivityEvent>,
    item: &TimelineEntry,
    duration_ms: u64,
    until_ms: Option<u64>,
    out: &mut Vec<ActivityEvent>,
) -> Result<(), ReplayError> {
    let mut previous: Option<(u64, u64)> = None;
    let mut first: Option<(u64, u64)> = None;
    for activity in values {
        contract::validate_activity_fields(&activity, duration_ms)
            .map_err(ReplayError::Contract)?;
        if let Some((last_t, last_seq)) = previous
            && (activity.t_ms < last_t || activity.seq <= last_seq)
        {
            return Err(ArchiveError::new(
                "activity log",
                "sequence numbers are not strictly increasing, or a time is earlier than the previous time",
            )
            .at(item.path.clone())
            .value(format!("seq {}, tMs {}", activity.seq, activity.t_ms))
            .into());
        }
        previous = Some((activity.t_ms, activity.seq));
        if first.is_none() {
            first = Some((activity.t_ms, activity.seq));
        }
        if until_ms.is_none_or(|until| activity.t_ms <= until) {
            out.push(activity);
        }
    }
    let index_mismatch = || -> ReplayError {
        ArchiveError::new(
            "activity log",
            "index endpoints or record count do not match the records",
        )
        .at(item.path.clone())
        .into()
    };
    let (Some((first_t, first_seq)), Some((last_t, last_seq))) = (first, previous) else {
        return Err(index_mismatch());
    };
    if first_t != item.first_t_ms
        || first_seq != item.first_seq
        || last_t != item.last_t_ms
        || last_seq != item.last_seq
    {
        return Err(index_mismatch());
    }
    Ok(())
}

fn decode_player_catalog(
    data: &[u8],
    item: &crate::contract::ArchiveEntry,
    duration_ms: u64,
    final_seq: Option<u64>,
) -> Result<Vec<PlayerCatalogEntry>, ReplayError> {
    let document: PlayerCatalogDocument =
        match contract::from_slice_typed(data, JsonKind::PlayerCatalog, &item.path) {
            Ok(document) => document,
            Err(JsonReadError::Contract(error)) => return Err(ReplayError::Contract(error)),
            Err(JsonReadError::Syntax(source)) => {
                return Err(ArchiveError::new("player catalog", "invalid JSON")
                    .at(&item.path)
                    .detail(source)
                    .into());
            }
        };
    if document.players.len() as u64 != item.records {
        return Err(
            ArchiveError::new("player catalog", "record count does not match the index")
                .at(&item.path)
                .value(format!("{} records", document.players.len()))
                .detail(format!("the index declares {} records", item.records))
                .into(),
        );
    }
    let mut previous_id: i128 = -1;
    for entry in &document.players {
        check_player_order(entry, &item.path, &mut previous_id)?;
        check_player_observations(entry, &item.path, duration_ms, final_seq)?;
    }
    Ok(document.players)
}

fn check_player_order(
    entry: &PlayerCatalogEntry,
    path: &str,
    previous_id: &mut i128,
) -> Result<(), ReplayError> {
    let current = i128::from(entry.steam_id.0);
    if current <= *previous_id {
        return Err(ArchiveError::new(
            "player catalog",
            "entries are not in ascending Steam ID order",
        )
        .at(path)
        .value(format!("Steam ID {}", entry.steam_id.0))
        .into());
    }
    *previous_id = current;
    Ok(())
}

fn check_player_observations(
    entry: &PlayerCatalogEntry,
    path: &str,
    duration_ms: u64,
    final_seq: Option<u64>,
) -> Result<(), ReplayError> {
    let mut previous_seq: i128 = -1;
    for observation in &entry.observations {
        if observation.t_ms > duration_ms
            || i128::from(observation.seq) <= previous_seq
            || observation.seq > MAX_SAFE_INTEGER
            || final_seq.is_some_and(|last| observation.seq > last)
        {
            return Err(ArchiveError::new(
                "player catalog",
                "observations are out of order or after the recording end",
            )
            .at(path)
            .value(format!(
                "steamId {}, seq {}, tMs {}",
                entry.steam_id.0, observation.seq, observation.t_ms
            ))
            .into());
        }
        if let Some(name) = &observation.name.0
            && name.len() > MAX_STRING_BYTES
        {
            return Err(
                ArchiveError::new("player catalog", "name exceeds the byte limit")
                    .at(path)
                    .value(format!(
                        "Steam ID {}, seq {}, {} bytes",
                        entry.steam_id.0,
                        observation.seq,
                        name.len()
                    ))
                    .max(MAX_STRING_BYTES as u64)
                    .into(),
            );
        }
        previous_seq = i128::from(observation.seq);
    }
    Ok(())
}

/// True when `path` names a replay archive.
///
/// The extension decides `.dem` and `.rustreplay` without I/O. Otherwise the
/// file must start with the ZIP local-header signature; a file shorter than
/// the signature is not an archive.
///
/// # Errors
///
/// Returns [`ReplayError::Io`] when the file cannot be opened or read.
pub fn is_replay(path: &Path) -> Result<bool, ReplayError> {
    if let Some(extension) = path.extension().and_then(|raw| raw.to_str()) {
        let lower = extension.to_lowercase();
        if lower == "dem" {
            return Ok(false);
        }
        if lower == "rustreplay" {
            return Ok(true);
        }
    }
    let mut file = File::open(path).map_err(|source| ReplayError::io(path, source))?;
    let mut magic = [0_u8; 4];
    match file.read_exact(&mut magic) {
        Ok(()) => Ok(magic == *b"PK\x03\x04"),
        Err(source) if source.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(source) => Err(ReplayError::io(path, source)),
    }
}

/// List player catalog entries, optionally filtered to `at_ms`.
///
/// Returns the entries and the warnings for records that the decoder skipped.
/// An archive has no decoder warnings.
///
/// # Errors
///
/// Returns [`ReplayError`] on unreadable input or out-of-range times.
fn players(
    path: &Path,
    at_ms: Option<u64>,
) -> Result<(Vec<PlayerCatalogEntry>, Vec<String>), ReplayError> {
    if is_pack(path) {
        let mut entries = PackFile::open(path)?.players()?;
        if let Some(at) = at_ms {
            keep_players_at(&mut entries, at);
        }
        return Ok((entries, Vec::new()));
    }
    if is_replay(path)? {
        let archive = ReplayArchive::open(path)?;
        let entries = if let Some(at) = at_ms {
            archive_players_at(&archive, at)?
        } else {
            archive.players()?
        };
        return Ok((entries, Vec::new()));
    }
    if at_ms.is_some() {
        return Err(QueryError::TimeNeedsArchive.into());
    }
    demo_players(path)
}

fn archive_players_at(
    archive: &ReplayArchive,
    at: u64,
) -> Result<Vec<PlayerCatalogEntry>, ReplayError> {
    check_query_time(at, archive.manifest().duration_ms)?;
    let mut entries = archive.players()?;
    keep_players_at(&mut entries, at);
    Ok(entries)
}

/// Drop everything that was observed after `at`.
fn keep_players_at(entries: &mut Vec<PlayerCatalogEntry>, at: u64) {
    for entry in entries.iter_mut() {
        entry.observations.retain(|item| item.t_ms <= at);
    }
    entries.retain(|entry| !entry.observations.is_empty());
}

/// Warnings for the records that the decoder skipped.
///
/// A clean demo returns no warnings here. The coverage notes are not repeated
/// for a stream read.
fn decode_failure_warnings(coverage: &DecodeCoverage) -> Vec<String> {
    if coverage
        .gaps
        .iter()
        .any(|gap| gap.kind == CoverageGapKind::DecodeFailure)
    {
        coverage.warnings.clone()
    } else {
        Vec::new()
    }
}

fn demo_players(path: &Path) -> Result<(Vec<PlayerCatalogEntry>, Vec<String>), ReplayError> {
    let header = crate::demo::read_header(path)?;
    let mut catalog = PlayerCatalog::new(recorder_from_client(header.local_client_id));
    let coverage = decode_demo_events(path, |event| {
        catalog.observe(event)?;
        Ok(ControlFlow::Continue(()))
    })?;
    Ok((catalog.into_values(), decode_failure_warnings(&coverage)))
}

/// Emit player catalog entries to `emit` in numeric Steam ID order.
///
/// Returns the warnings for records that the decoder skipped in a demo. An
/// archive returns no warnings.
///
/// # Errors
///
/// Returns [`ReplayError`] on unreadable input.
pub fn for_each_player(
    path: &Path,
    at_ms: Option<u64>,
    emit: &mut dyn FnMut(&PlayerCatalogEntry),
) -> Result<Vec<String>, ReplayError> {
    let (entries, warnings) = players(path, at_ms)?;
    for entry in entries {
        emit(&entry);
    }
    Ok(warnings)
}

/// Emit chat events in the given range to `emit`. A `to_ms` of `None` runs to
/// the end of the recording and includes its final instant.
///
/// Returns the warnings for records that the decoder skipped in a demo. An
/// archive returns no warnings.
///
/// # Errors
///
/// Returns [`ReplayError`] on invalid ranges or unreadable input.
pub fn for_each_chat(
    path: &Path,
    from_ms: u64,
    to_ms: Option<u64>,
    include_endpoint: bool,
    emit: &mut dyn FnMut(&Event),
) -> Result<Vec<String>, ReplayError> {
    if is_pack(path) {
        let pack = PackFile::open(path)?;
        let events = pack.chat()?;
        let duration = pack.duration_ms().unwrap_or_default();
        let (end, inclusive) = chat_range(duration, from_ms, to_ms, include_endpoint)?;
        events
            .iter()
            .filter(|event| event.t_ms() >= from_ms)
            .take_while(|event| event.t_ms() < end || (event.t_ms() == end && inclusive))
            .for_each(emit);
        return Ok(Vec::new());
    }
    if is_replay(path)? {
        let archive = ReplayArchive::open(path)?;
        let duration = archive.manifest().duration_ms;
        let (end, inclusive) = chat_range(duration, from_ms, to_ms, include_endpoint)?;
        for_each_archive_chat(&archive, from_ms, end, inclusive, emit)?;
        return Ok(Vec::new());
    }
    for_each_demo_chat(path, from_ms, to_ms, include_endpoint, emit)
}

fn for_each_archive_chat(
    archive: &ReplayArchive,
    from_ms: u64,
    end: u64,
    inclusive: bool,
    emit: &mut dyn FnMut(&Event),
) -> Result<(), ReplayError> {
    let mut zip = archive.open_zip()?;
    for item in &archive.manifest().aux.chat {
        if item.first_t_ms > end {
            break;
        }
        if item.last_t_ms < from_ms {
            continue;
        }
        let values: Vec<Event> =
            ReplayArchive::read_records(&mut zip, &item.path, item.bytes, item.records)?;
        let parsed = parse_timeline_chunk(values, item, archive.manifest().duration_ms)?;
        for event in parsed {
            check_aux_kind(&event, &item.path, "chat.message")?;
            if event.t_ms() > end || (event.t_ms() == end && !inclusive) {
                return Ok(());
            }
            if event.t_ms() >= from_ms {
                emit(&event);
            }
        }
    }
    Ok(())
}

fn for_each_demo_chat(
    path: &Path,
    from_ms: u64,
    to_ms: Option<u64>,
    include_endpoint: bool,
    emit: &mut dyn FnMut(&Event),
) -> Result<Vec<String>, ReplayError> {
    let header = crate::demo::read_header(path)?;
    let duration = header.duration_ms;
    let (end, inclusive) = chat_range(duration, from_ms, to_ms, include_endpoint)?;
    let coverage = decode_demo_events(path, |event| {
        if event.t_ms() > end || (event.t_ms() == end && !inclusive) {
            return Ok(ControlFlow::Break(()));
        }
        if matches!(event, Event::Chat(_)) && event.t_ms() >= from_ms {
            emit(event);
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(decode_failure_warnings(&coverage))
}

fn chat_range(
    duration: u64,
    from_ms: u64,
    to_ms: Option<u64>,
    include_endpoint: bool,
) -> Result<(u64, bool), ReplayError> {
    let end = to_ms.unwrap_or(duration);
    if from_ms > end || end > duration {
        return Err(QueryError::Range {
            from_ms,
            to_ms: end,
        }
        .into());
    }
    if include_endpoint && end != duration {
        return Err(QueryError::InclusiveEndpoint.into());
    }
    Ok((end, to_ms.is_none() || include_endpoint))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::export::test_helpers::{
        ExportInputs, export_events, fixture_events, temp_output,
    };
    use crate::test_fixtures::{encode_varint, test_header};

    /// Write a version-3 demo with a header and no records.
    fn write_empty_demo(path: &Path, duration_ms: u64) {
        let mut header = Vec::new();
        header.push(0x08);
        header.extend(encode_varint(3));
        header.push(0x58);
        header.extend(encode_varint(duration_ms));
        let mut out = b"\x10RUST DEMO FORMAT".to_vec();
        out.extend_from_slice(
            &u32::try_from(header.len())
                .expect("header fits")
                .to_le_bytes(),
        );
        out.extend(header);
        out.push(0);
        std::fs::write(path, out).expect("demo writes");
    }

    fn collect_chat(
        path: &Path,
        from_ms: u64,
        to_ms: Option<u64>,
        include_end: bool,
    ) -> Vec<Event> {
        let mut out = Vec::new();
        for_each_chat(path, from_ms, to_ms, include_end, &mut |event| {
            out.push(event.clone());
        })
        .expect("chat reads");
        out
    }

    #[test]
    fn query_players_and_chat_ranges() {
        let mut events = fixture_events();
        let extra: Event = serde_json::from_value(serde_json::json!({
            "tMs": 31_000, "seq": 13, "kind": "stat.event", "name": "ownership.second",
            "subject": {"steamId": "9007199254741005", "name": null},
            "value": {"type": "none", "value": null}
        }))
        .expect("stat decodes");
        events.push(extra);
        let header = test_header(31_000, Some(9_007_199_254_740_995));
        let (_dir, output) = temp_output();
        export_events(ExportInputs {
            events: events.clone(),
            header: &header,
            output: &output,
            input_bytes: 0,
            terrain: None,
        })
        .expect("export works");
        let (listed, warnings) = players(&output, None).expect("players list");
        assert!(!listed.is_empty(), "exported archive lists players");
        assert!(warnings.is_empty(), "an archive has no decode warnings");
        let early = players(&output, Some(0)).expect("players at zero").0;
        assert!(!early.is_empty(), "players from the start include spawns");
        assert!(early.len() <= listed.len());
        let filtered = players(&output, Some(1_000))
            .expect("players at one second")
            .0;
        for entry in &filtered {
            assert!(
                entry.observations.iter().all(|item| item.t_ms <= 1_000),
                "archive_players_at keeps only observations up to the time"
            );
        }
        let chat = collect_chat(&output, 400, Some(401), false);
        assert_eq!(chat.len(), 2);
        let empty = collect_chat(&output, 400, Some(400), false);
        assert!(empty.is_empty(), "empty chat window returns no events");
        assert!(matches!(
            for_each_chat(&output, 2, Some(1), false, &mut |_| {}),
            Err(ReplayError::Query(QueryError::Range { .. }))
        ));
        let archive = ReplayArchive::open(&output).expect("archive opens");
        let snap = archive.snapshot(400).expect("snapshot works");
        assert!(snap.after_seq() >= 0, "snapshot applied events");
        assert_eq!(snap.t_ms(), 400);
    }

    #[test]
    fn demo_queries_read_an_empty_demo() {
        let (dir, _output) = temp_output();
        let demo = dir.path().join("empty.dem");
        write_empty_demo(&demo, 1_000);
        assert_eq!(players(&demo, None).expect("players read").0, []);
        assert!(
            collect_chat(&demo, 0, None, false).is_empty(),
            "an empty demo has no chat"
        );
        assert!(matches!(
            players(&demo, Some(0)),
            Err(ReplayError::Query(QueryError::TimeNeedsArchive))
        ));
    }

    #[test]
    fn chat_range_enforces_the_inclusive_endpoint() {
        assert_eq!(
            chat_range(1_000, 0, Some(1_000), true).expect("endpoint at the end"),
            (1_000, true)
        );
        assert_eq!(
            chat_range(1_000, 0, Some(999), false).expect("exclusive end"),
            (999, false)
        );
        assert!(matches!(
            chat_range(1_000, 5, Some(4), false),
            Err(ReplayError::Query(QueryError::Range { .. }))
        ));
        assert!(matches!(
            chat_range(1_000, 0, Some(500), true),
            Err(ReplayError::Query(QueryError::InclusiveEndpoint))
        ));
    }

    #[test]
    fn is_replay_reports_io_errors_and_short_files() {
        let (dir, _output) = temp_output();
        let missing = dir.path().join("missing");
        assert!(matches!(is_replay(&missing), Err(ReplayError::Io { .. })));
        let short = dir.path().join("short.bin");
        std::fs::write(&short, b"PK").expect("write short file");
        assert!(!is_replay(&short).expect("short file is not an archive"));
    }
}
