//! Archive path rules and manifest index, checkpoint, terrain, and coverage invariants.

use crate::contract::component::{sweep_opt_str, sweep_str};
use crate::contract::{
    ArchiveEntry, Checkpoint, ContractError, Coverage, Manifest, TerrainIndex, TimelineEntry,
};
use crate::limits::{
    CHECKPOINT_INTERVAL_MS, CHUNK_SPAN_MS, CHUNK_TARGET_BYTES, MAX_ACTIVE_ENTITIES, MAX_COLLECTION,
    MAX_DURATION_MS, MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_ENTRY_PATH_BYTES, MAX_INPUT_BYTES,
    MAX_MANIFEST_BYTES, MAX_RECORD_BYTES, MAX_SAFE_INTEGER, MAX_TOTAL_ENTRY_BYTES,
};

/// Validate an archive entry path.
///
/// Paths are lower-case ASCII, at most [`MAX_ENTRY_PATH_BYTES`] bytes, with no
/// empty, `.`, or `..` segments and no leading slash, backslash, colon, or drive.
///
/// # Errors
///
/// Returns [`ContractError`] when the path violates the archive naming rules.
pub(crate) fn validate_entry_path(path: &str) -> Result<(), ContractError> {
    if path.len() > MAX_ENTRY_PATH_BYTES {
        return Err(ContractError::limit(
            path,
            "archive path bytes",
            MAX_ENTRY_PATH_BYTES as u64,
        ));
    }
    let valid = !path.is_empty()
        && path.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._/-".contains(&byte)
        });
    if !valid {
        return Err(ContractError::syntax(
            path,
            "expected lower-case ASCII archive path",
        ));
    }
    if path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(ContractError::syntax(path, "unsafe archive path"));
    }
    Ok(())
}

fn add_bytes(total: u64, value: u64) -> Result<u64, ContractError> {
    total
        .checked_add(value)
        .ok_or_else(|| ContractError::conflict("manifest", "decoded byte total overflows"))
}

fn record_entry(
    path: &str,
    bytes: u64,
    records: u64,
    expected: &str,
    seen: &mut rustc_hash::FxHashSet<String>,
) -> Result<u64, ContractError> {
    validate_entry_path(path)?;
    if path != expected {
        return Err(ContractError::conflict(expected, "unexpected archive path"));
    }
    if !seen.insert(expected.to_owned()) {
        return Err(ContractError::conflict(expected, "duplicate archive path"));
    }
    if seen.len() > MAX_ENTRIES {
        return Err(ContractError::limit(
            "manifest.entries",
            "archive entry count",
            MAX_ENTRIES as u64,
        ));
    }
    if records > MAX_COLLECTION as u64 {
        return Err(ContractError::range(expected, "record count"));
    }
    if bytes == 0 {
        return Err(ContractError::range(expected, "empty entry"));
    }
    if bytes > MAX_ENTRY_BYTES as u64 {
        return Err(ContractError::limit(
            expected,
            "decoded entry bytes",
            MAX_ENTRY_BYTES as u64,
        ));
    }
    Ok(bytes)
}

/// A chunk holds at most [`CHUNK_TARGET_BYTES`], unless it holds one record,
/// which may reach [`MAX_RECORD_BYTES`] plus one LF.
fn check_chunk_bytes(path: &str, bytes: u64, records: u64) -> Result<(), ContractError> {
    if records == 1 {
        let limit = MAX_RECORD_BYTES as u64 + 1;
        if bytes > limit {
            return Err(ContractError::limit(
                path,
                "single-record chunk bytes",
                limit,
            ));
        }
        return Ok(());
    }
    if bytes > CHUNK_TARGET_BYTES as u64 {
        return Err(ContractError::limit(
            path,
            "chunk bytes",
            CHUNK_TARGET_BYTES as u64,
        ));
    }
    Ok(())
}

fn validate_timeline_index(
    items: &[TimelineEntry],
    prefix: &str,
    duration_ms: u64,
    seen: &mut rustc_hash::FxHashSet<String>,
    contiguous: bool,
) -> Result<u64, ContractError> {
    let mut total = 0_u64;
    let mut previous_seq: i64 = -1;
    let mut previous_time: i64 = -1;
    for (index, item) in items.iter().enumerate() {
        let expected = format!("{prefix}/{index:06}.jsonl");
        total = add_bytes(
            total,
            record_entry(&item.path, item.bytes, item.records, &expected, seen)?,
        )?;
        let first_ms = item.first_t_ms.cast_signed();
        let last_ms = item.last_t_ms.cast_signed();
        let first_seq = item.first_seq.cast_signed();
        let last_seq = item.last_seq.cast_signed();
        if !(previous_time <= first_ms
            && first_ms <= last_ms
            && last_ms <= duration_ms.cast_signed())
        {
            return Err(ContractError::conflict(
                &expected,
                "invalid time bounds/order",
            ));
        }
        if item.last_t_ms.saturating_sub(item.first_t_ms) > CHUNK_SPAN_MS {
            return Err(ContractError::limit(
                &expected,
                "chunk time span in ms",
                CHUNK_SPAN_MS,
            ));
        }
        if item.first_seq > MAX_SAFE_INTEGER || item.last_seq > MAX_SAFE_INTEGER {
            return Err(ContractError::range(
                &expected,
                "sequence exceeds safe integer",
            ));
        }
        if !(previous_seq < first_seq && first_seq <= last_seq) {
            return Err(ContractError::conflict(
                &expected,
                "invalid sequence bounds/order",
            ));
        }
        let Some(span) = last_seq
            .checked_sub(first_seq)
            .and_then(|value| value.checked_add(1))
        else {
            return Err(ContractError::conflict(
                &expected,
                "invalid sequence bounds/order",
            ));
        };
        if item.records < 1 || i64::try_from(item.records).unwrap_or(i64::MAX) > span {
            return Err(ContractError::range(&expected, "invalid record count"));
        }
        if item.records == 1 && (first_ms != last_ms || span != 1) {
            return Err(ContractError::conflict(
                &expected,
                "single-record entry requires equal time and sequence endpoints",
            ));
        }
        if contiguous
            && (first_seq != previous_seq + 1 || i64::try_from(item.records).unwrap_or(-1) != span)
        {
            return Err(ContractError::conflict(
                &expected,
                "event sequences must be contiguous from zero",
            ));
        }
        check_chunk_bytes(&expected, item.bytes, item.records)?;
        previous_seq = last_seq;
        previous_time = last_ms;
    }
    Ok(total)
}

fn checkpoint_covers(
    checkpoint: &Checkpoint,
    events: &[TimelineEntry],
    path: &str,
) -> Result<(), ContractError> {
    for chunk in events {
        if chunk.last_t_ms <= checkpoint.t_ms
            && i64::try_from(chunk.last_seq).unwrap_or(i64::MAX) > checkpoint.after_seq
        {
            return Err(ContractError::conflict(
                path,
                "checkpoint omits completed chunk",
            ));
        }
        if chunk.first_t_ms > checkpoint.t_ms
            && i64::try_from(chunk.first_seq).unwrap_or(i64::MAX) <= checkpoint.after_seq
        {
            return Err(ContractError::conflict(
                path,
                "checkpoint includes future chunk",
            ));
        }
        if chunk.first_t_ms <= checkpoint.t_ms
            && i64::try_from(chunk.first_seq).unwrap_or(i64::MAX) > checkpoint.after_seq
        {
            return Err(ContractError::conflict(
                path,
                "checkpoint omits known first event",
            ));
        }
        if chunk.last_t_ms > checkpoint.t_ms
            && i64::try_from(chunk.last_seq).unwrap_or(i64::MAX) <= checkpoint.after_seq
        {
            return Err(ContractError::conflict(
                path,
                "checkpoint includes known future last event",
            ));
        }
    }
    Ok(())
}

fn validate_checkpoint_shard(
    shard: &ArchiveEntry,
    index: usize,
    position: usize,
    seen: &mut rustc_hash::FxHashSet<String>,
) -> Result<u64, ContractError> {
    let expected = format!("checkpoints/{index:06}/{position:06}.jsonl");
    let total = record_entry(&shard.path, shard.bytes, shard.records, &expected, seen)?;
    if shard.records == 0 {
        return Err(ContractError::range(&expected, "empty checkpoint shard"));
    }
    check_chunk_bytes(&expected, shard.bytes, shard.records)?;
    Ok(total)
}

fn validate_checkpoints_index(
    checkpoints: &[Checkpoint],
    events: &[TimelineEntry],
    duration_ms: u64,
    last_seq: i64,
    seen: &mut rustc_hash::FxHashSet<String>,
) -> Result<u64, ContractError> {
    if checkpoints.len() as u64 != duration_ms / CHECKPOINT_INTERVAL_MS + 1 {
        return Err(ContractError::missing(
            "manifest.checkpoints",
            "missing periodic checkpoint",
        ));
    }
    // The count above guarantees at least one checkpoint.
    let first = &checkpoints[0];
    if first.t_ms != 0 || first.after_seq != -1 || first.entities != 0 || !first.entries.is_empty()
    {
        return Err(ContractError::conflict(
            "manifest.checkpoints[0]",
            "before-events state must be empty",
        ));
    }
    let mut total = 0_u64;
    for (offset, checkpoint) in checkpoints.iter().enumerate().skip(1) {
        let path = format!("manifest.checkpoints[{offset}]");
        if checkpoint.t_ms != offset as u64 * CHECKPOINT_INTERVAL_MS {
            return Err(ContractError::conflict(
                &path,
                "checkpoint is off the fixed checkpoint grid",
            ));
        }
        let previous = &checkpoints[offset - 1];
        if !(previous.after_seq <= checkpoint.after_seq && checkpoint.after_seq <= last_seq) {
            return Err(ContractError::range(&path, "invalid checkpoint cursor"));
        }
        if checkpoint.after_seq == -1 && checkpoint.entities != 0 {
            return Err(ContractError::conflict(
                &path,
                "before-events state must be empty",
            ));
        }
        if checkpoint.entities > MAX_ACTIVE_ENTITIES as u64 {
            return Err(ContractError::limit(
                &path,
                "checkpoint entity count",
                MAX_ACTIVE_ENTITIES as u64,
            ));
        }
        let shard_sum = checkpoint.entries.iter().try_fold(0_u64, |sum, shard| {
            sum.checked_add(shard.records)
                .ok_or_else(|| ContractError::conflict(&path, "entity count overflows"))
        })?;
        if shard_sum != checkpoint.entities {
            return Err(ContractError::conflict(
                &path,
                "entity count does not match shard records",
            ));
        }
        for (position, shard) in checkpoint.entries.iter().enumerate() {
            total = add_bytes(
                total,
                validate_checkpoint_shard(shard, offset, position, seen)?,
            )?;
        }
        checkpoint_covers(checkpoint, events, &path)?;
    }
    Ok(total)
}

fn validate_terrain_index(
    terrain: Option<&TerrainIndex>,
    coverage: &Coverage,
    seen: &mut rustc_hash::FxHashSet<String>,
) -> Result<u64, ContractError> {
    let Some(terrain) = terrain else {
        if coverage.warnings.is_empty() {
            return Err(ContractError::missing(
                "manifest.terrain",
                "absent terrain requires a warning",
            ));
        }
        return Ok(0);
    };
    let mut total = 0_u64;
    for (entry, path, records) in [
        (&terrain.metadata, "terrain/metadata.json", 1_u64),
        (&terrain.heights, "terrain/heights.bin", 0_u64),
        (&terrain.surface, "terrain/surface.png", 0_u64),
    ] {
        total = add_bytes(
            total,
            record_entry(&entry.path, entry.bytes, entry.records, path, seen)?,
        )?;
        // The metadata document is one JSON record, so it has the record limit.
        if path == "terrain/metadata.json" && entry.bytes > MAX_RECORD_BYTES as u64 {
            return Err(ContractError::limit(
                path,
                "terrain metadata bytes",
                MAX_RECORD_BYTES as u64,
            ));
        }
        if entry.records != records {
            return Err(ContractError::range(path, "invalid terrain record count"));
        }
    }
    Ok(total)
}

/// Validate manifest fields and indexes without opening referenced ZIPs.
///
/// Asserts version 1, zero added delay, demo version 3, and the checkpoint,
/// timeline, terrain, and coverage invariants. `manifest_bytes` is the decoded
/// size of the `manifest.json` entry, which counts toward the total limit.
///
/// # Errors
///
/// Returns [`ContractError`] when any manifest field or index is invalid.
pub(crate) fn validate_manifest(
    manifest: &Manifest,
    manifest_bytes: u64,
) -> Result<(), ContractError> {
    if manifest_bytes > MAX_MANIFEST_BYTES as u64 {
        return Err(ContractError::limit(
            "manifest.json",
            "manifest JSON",
            MAX_MANIFEST_BYTES as u64,
        ));
    }
    check_collections(manifest)?;
    sweep_manifest(manifest)?;
    check_manifest_fields(manifest)?;
    let mut seen = rustc_hash::FxHashSet::default();
    seen.insert("manifest.json".to_owned());
    let mut total_bytes = manifest_bytes;
    total_bytes = add_bytes(total_bytes, check_manifest_indexes(manifest, &mut seen)?)?;
    total_bytes = add_bytes(
        total_bytes,
        validate_terrain_index(manifest.terrain.0.as_ref(), &manifest.coverage, &mut seen)?,
    )?;
    check_coverage_and_assets(manifest)?;
    if total_bytes > MAX_TOTAL_ENTRY_BYTES {
        return Err(ContractError::limit(
            "manifest.entries",
            "decoded archive bytes",
            MAX_TOTAL_ENTRY_BYTES,
        ));
    }
    Ok(())
}

/// Check every manifest array against [`MAX_COLLECTION`].
fn check_collections(manifest: &Manifest) -> Result<(), ContractError> {
    check_collection("manifest.events", manifest.events.len())?;
    check_collection("manifest.checkpoints", manifest.checkpoints.len())?;
    for checkpoint in &manifest.checkpoints {
        check_collection("manifest.checkpoints[].entries", checkpoint.entries.len())?;
    }
    check_collection("manifest.aux.chat", manifest.aux.chat.len())?;
    check_collection("manifest.aux.stats", manifest.aux.stats.len())?;
    check_collection("manifest.aux.activity", manifest.aux.activity.len())?;
    check_collection("manifest.requiredAssets", manifest.required_assets.len())?;
    check_collection("manifest.decor", manifest.decor.len())?;
    check_collection("manifest.coverage.packets", manifest.coverage.packets.len())?;
    check_collection(
        "manifest.coverage.unknownPrefabIds",
        manifest.coverage.unknown_prefab_ids.len(),
    )?;
    check_collection(
        "manifest.coverage.unsupportedFields",
        manifest.coverage.unsupported_fields.len(),
    )?;
    check_collection("manifest.coverage.gaps", manifest.coverage.gaps.len())?;
    check_collection(
        "manifest.coverage.warnings",
        manifest.coverage.warnings.len(),
    )
}

fn check_collection(path: &str, len: usize) -> Result<(), ContractError> {
    if len > MAX_COLLECTION {
        return Err(ContractError::limit(
            path,
            "collection members",
            MAX_COLLECTION as u64,
        ));
    }
    Ok(())
}

/// Check the free-text manifest fields against the UTF-8 byte limit.
///
/// Archive paths are bounded by [`MAX_ENTRY_PATH_BYTES`] in `record_entry`.
fn sweep_manifest(manifest: &Manifest) -> Result<(), ContractError> {
    sweep_str(&manifest.producer.version, "manifest.producer.version")?;
    sweep_str(
        &manifest.producer.schema_revision,
        "manifest.producer.schemaRevision",
    )?;
    sweep_opt_str(
        &manifest.producer.prefab_catalog_revision,
        "manifest.producer.prefabCatalogRevision",
    )?;
    sweep_opt_str(
        &manifest.producer.item_catalog_revision,
        "manifest.producer.itemCatalogRevision",
    )?;
    sweep_opt_str(
        &manifest.demo.recorded_at_raw,
        "manifest.demo.recordedAtRaw",
    )?;
    sweep_opt_str(
        &manifest.demo.recorded_at_iso,
        "manifest.demo.recordedAtIso",
    )?;
    sweep_opt_str(&manifest.map.name, "manifest.map.name")?;
    sweep_opt_str(&manifest.map.checksum, "manifest.map.checksum")?;
    for name in &manifest.coverage.unsupported_fields {
        sweep_str(name, "manifest.coverage.unsupportedFields")?;
    }
    for warning in &manifest.coverage.warnings {
        sweep_str(warning, "manifest.coverage.warnings")?;
    }
    for gap in &manifest.coverage.gaps {
        sweep_str(&gap.detail, "manifest.coverage.gaps.detail")?;
    }
    Ok(())
}

fn check_manifest_fields(manifest: &Manifest) -> Result<(), ContractError> {
    if manifest.version != 1 {
        return Err(ContractError::range(
            "manifest.version",
            "expected version 1",
        ));
    }
    if manifest.timing.added_delay_ms != 0 {
        return Err(ContractError::range(
            "manifest.timing.addedDelayMs",
            "expected zero delay",
        ));
    }
    if manifest.demo.version != 3 {
        return Err(ContractError::range(
            "manifest.demo.version",
            "expected demo version 3",
        ));
    }
    if manifest.input_bytes > MAX_INPUT_BYTES {
        return Err(ContractError::limit(
            "manifest.inputBytes",
            "input size",
            MAX_INPUT_BYTES,
        ));
    }
    if manifest.duration_ms > MAX_DURATION_MS {
        return Err(ContractError::limit(
            "manifest.durationMs",
            "duration",
            MAX_DURATION_MS,
        ));
    }
    if manifest.demo.recorded_at_iso.0.is_some() && manifest.demo.recorded_at_raw.0.is_none() {
        return Err(ContractError::missing(
            "manifest.demo.recordedAtIso",
            "decoded date requires recordedAtRaw",
        ));
    }
    if let Some(checksum) = manifest.map.checksum.0.as_deref()
        && !crate::contract::checksum_valid(checksum)
    {
        return Err(ContractError::syntax(
            "manifest.map.checksum",
            "expected algorithm:hex checksum with lower-case hex",
        ));
    }
    Ok(())
}

fn check_manifest_indexes(
    manifest: &Manifest,
    seen: &mut rustc_hash::FxHashSet<String>,
) -> Result<u64, ContractError> {
    let duration = manifest.duration_ms;
    let mut total_bytes = 0_u64;
    total_bytes = add_bytes(
        total_bytes,
        validate_timeline_index(&manifest.events, "events", duration, seen, true)?,
    )?;
    let last_seq = manifest
        .events
        .last()
        .map_or(-1, |item| i64::try_from(item.last_seq).unwrap_or(i64::MAX));
    total_bytes = add_bytes(
        total_bytes,
        validate_checkpoints_index(
            &manifest.checkpoints,
            &manifest.events,
            duration,
            last_seq,
            seen,
        )?,
    )?;
    let players = &manifest.aux.players;
    total_bytes = add_bytes(
        total_bytes,
        record_entry(
            &players.path,
            players.bytes,
            players.records,
            "aux/players.json",
            seen,
        )?,
    )?;
    total_bytes = add_bytes(
        total_bytes,
        validate_timeline_index(&manifest.aux.chat, "aux/chat", duration, seen, false)?,
    )?;
    total_bytes = add_bytes(
        total_bytes,
        validate_timeline_index(&manifest.aux.stats, "aux/stats", duration, seen, false)?,
    )?;
    total_bytes = add_bytes(
        total_bytes,
        validate_timeline_index(&manifest.aux.activity, "aux/activity", duration, seen, true)?,
    )?;
    // Only the chat and stat logs end no later than the final event sequence;
    // activity sequences are their own contiguous series.
    for log in [&manifest.aux.chat, &manifest.aux.stats] {
        if let Some(item) = log.last()
            && i64::try_from(item.last_seq).unwrap_or(i64::MAX) > last_seq
        {
            return Err(ContractError::conflict(
                "manifest.aux",
                "auxiliary cursor exceeds timeline",
            ));
        }
    }
    Ok(total_bytes)
}

/// Checks per-packet counts, gap bounds, unknown prefabs, and required assets.
fn check_coverage_and_assets(manifest: &Manifest) -> Result<(), ContractError> {
    let mut previous_type: Option<u8> = None;
    for packet in &manifest.coverage.packets {
        if previous_type.is_some_and(|previous| packet.raw_type <= previous) {
            return Err(ContractError::conflict(
                "manifest.coverage.packets",
                "packet types must be unique and increasing",
            ));
        }
        if packet.count > MAX_SAFE_INTEGER {
            return Err(ContractError::range(
                "manifest.coverage.packets.count",
                "packet count exceeds safe integer",
            ));
        }
        previous_type = Some(packet.raw_type);
    }
    let mut prefab_seen = rustc_hash::FxHashSet::default();
    for prefab in &manifest.coverage.unknown_prefab_ids {
        if !prefab_seen.insert(*prefab) {
            return Err(ContractError::conflict(
                "manifest.coverage.unknownPrefabIds",
                "duplicate unknown prefab ID",
            ));
        }
    }
    let mut asset_seen = rustc_hash::FxHashSet::default();
    for asset in &manifest.required_assets {
        let key = (
            asset.prefab_id,
            asset.grade.0,
            asset.skin_id.0.map(|value| value.0),
            asset.model_id.0.map(|value| value.0),
        );
        if !asset_seen.insert(key) {
            return Err(ContractError::conflict(
                "manifest.requiredAssets",
                "duplicate asset combination",
            ));
        }
    }
    for gap in &manifest.coverage.gaps {
        if !(gap.from_ms <= gap.to_ms && gap.to_ms <= manifest.duration_ms) {
            return Err(ContractError::range(
                "manifest.coverage.gaps",
                "invalid data gap",
            ));
        }
    }
    Ok(())
}
