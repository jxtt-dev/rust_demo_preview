//! Live playback session: the export pipeline with an in-memory result.
//!
//! [`LiveReplay`] runs the decode and normalize stages of an export, but it
//! publishes each part as soon as it exists instead of writing an archive. A
//! reader can therefore play the start of a demo while the rest still decodes.
//! The event rows are held in the compact form of [`pack`], and the
//! checkpoints share entity state with each other through [`checkpoints`].
//! `docs/live-playback.md` describes what a reader sees.

mod checkpoints;
mod columns;
mod heights;
mod pack;
mod view_file;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;

use self::checkpoints::{CheckpointStore, Version};
use self::pack::{ChunkPacker, PackError};
pub(crate) use self::view_file::{VIEW_VERSION, ViewIndex};
use super::{
    DecodeWave, ExportItem, ExportSink, NormalizeError, NormalizedReduction, NormalizerStage,
    WRITER_LANE_DEPTH, WriterMessage, join_stage, normalize_waves,
};
use crate::contract::{
    ComponentMap, Coverage, DecorPlacement, EntityKey, Event, Manifest, ModelStateComponent,
    ParentComponent, PlayerCatalogEntry, SteamId, TransformComponent,
};
use crate::decode::Decoder;
use crate::demo::{DemoScanner, Header, RecordSlice, read_demo_bytes};
use crate::limits::{CHUNK_SPAN_MS, MAX_ENTRIES};
use crate::replay::driver::{WAVE_LANE_DEPTH, WAVE_SLICES};
use crate::replay::export::manifest::{build_manifest, coverage_from_decode};
use crate::replay::export::writer::{ActivityRow, RequiredAssets};
use crate::replay::players::{PlayerCatalog, recorder_from_client};
use crate::replay::{PipelineError, ReplayError};
use crate::state::{Normalizer, TransformPatch};
use crate::terrain::{PreparedMap, Terrain};

/// Records in the first decode wave. A small first wave shows the first frame
/// sooner; the later waves keep the export size.
const FIRST_WAVE_SLICES: usize = 4_096;
/// Events in one chunk. A chunk decodes in one step in the viewer, so this
/// bounds how long a playback step can block.
const EVENT_CHUNK_ROWS: usize = 4_096;
/// Entity rows in one checkpoint chunk.
const STATE_CHUNK_ROWS: usize = 2_048;
/// Look-ahead that a viewer needs past its cursor. The first player catalog
/// goes out once the timeline covers the first frame.
const LOOKAHEAD_MS: u64 = 250;
/// Event chunks that one read returns at most.
const MAX_READ_CHUNKS: usize = 256;

/// One terrain file of a live session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveTerrainPart {
    /// Terrain metadata as JSON.
    Metadata,
    /// Little-endian `f32` heights.
    Heights,
    /// PNG surface.
    Surface,
}

/// Result of a terrain load for [`LiveReplay`].
///
/// A demo without a map still plays, so the failure is only a message.
pub type LiveTerrain = Result<Option<Arc<PreparedMap>>, String>;

/// One line of the update stream.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Update<'a> {
    /// First line: the manifest without event, checkpoint, and coverage data.
    Open { manifest: &'a Manifest },
    /// Event chunks that a reader can fetch now, and their chat events.
    Events {
        /// First and last time, first and last sequence number, row count, and
        /// byte count of each chunk.
        entries: Vec<[u64; 6]>,
        chat: Vec<&'a Event>,
    },
    /// The next checkpoint.
    #[serde(rename_all = "camelCase")]
    Checkpoint {
        t_ms: u64,
        after_seq: i64,
        entities: u64,
    },
    /// Player catalog, first for the opening frame and then for the whole demo.
    #[serde(rename_all = "camelCase")]
    Players {
        players: &'a [PlayerCatalogEntry],
        /// Recording player, once the demo has named one.
        recorder_id: Option<SteamId>,
    },
    /// The terrain loaded, or the demo plays without it.
    Terrain {
        present: bool,
        decor: &'a [DecorPlacement],
        warnings: &'a [String],
    },
    /// Last line: the whole demo is decoded.
    Done { coverage: &'a Coverage },
    /// Last line: the decode stopped. The parts before it stay readable.
    Error { message: &'a str },
}

/// Everything published so far.
struct Board {
    /// JSON lines for the reader, oldest first.
    updates: Vec<Arc<str>>,
    events: Vec<Arc<[u8]>>,
    checkpoints: CheckpointStore,
    terrain: Option<(Arc<[u8]>, Arc<Terrain>)>,
}

/// State shared by the decode threads and the readers.
struct Shared {
    board: Mutex<Board>,
    changed: Condvar,
    cancelled: AtomicBool,
}

impl Shared {
    fn board(&self) -> MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Change the board and publish one update line for the change.
    fn publish(
        &self,
        update: &Update<'_>,
        change: impl FnOnce(&mut Board),
    ) -> Result<(), ReplayError> {
        let line = serde_json::to_string(update).map_err(|source| PipelineError::Encode {
            what: "live update",
            source,
        })?;
        self.publish_line(line, change);
        Ok(())
    }

    /// Change the board and publish one finished update line for the change.
    fn publish_line(&self, line: String, change: impl FnOnce(&mut Board)) {
        let mut board = self.board();
        change(&mut board);
        board.updates.push(line.into());
        drop(board);
        self.changed.notify_all();
    }

    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

/// One demo that plays while it decodes. Dropping it stops the decode.
pub struct LiveReplay {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for LiveReplay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveReplay").finish_non_exhaustive()
    }
}

impl Drop for LiveReplay {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Ordering::Relaxed);
    }
}

impl LiveReplay {
    /// Read a `.dem` file and start a session for it.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] when the file cannot be read, is too large, or
    /// has no valid demo header.
    pub fn open<F>(path: &Path, terrain_loader: F) -> Result<Self, ReplayError>
    where
        F: FnOnce(&Header, &[u8]) -> LiveTerrain + Send + 'static,
    {
        Self::start(read_demo_bytes(path)?, terrain_loader)
    }

    /// Start a session for demo bytes that are already in memory.
    ///
    /// The header is checked before this returns; the records decode on other
    /// threads. `terrain_loader` gets the header and the demo bytes. It runs on
    /// its own thread and never delays the timeline.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] when the bytes have no valid demo header.
    pub fn start<F>(bytes: Vec<u8>, terrain_loader: F) -> Result<Self, ReplayError>
    where
        F: FnOnce(&Header, &[u8]) -> LiveTerrain + Send + 'static,
    {
        Self::start_shared(Arc::new(bytes), terrain_loader)
    }

    /// Start a session for demo bytes that the caller also reads.
    pub(crate) fn start_shared<F>(
        bytes: Arc<Vec<u8>>,
        terrain_loader: F,
    ) -> Result<Self, ReplayError>
    where
        F: FnOnce(&Header, &[u8]) -> LiveTerrain + Send + 'static,
    {
        let header = DemoScanner::new(&bytes)?.header().clone();
        let shared = Arc::new(Shared {
            board: Mutex::new(Board {
                updates: Vec::new(),
                events: Vec::new(),
                checkpoints: CheckpointStore::new(),
                terrain: None,
            }),
            changed: Condvar::new(),
            cancelled: AtomicBool::new(false),
        });
        let coverage = Coverage {
            packets: Vec::new(),
            unknown_prefab_ids: Vec::new(),
            unsupported_fields: Vec::new(),
            gaps: Vec::new(),
            warnings: Vec::new(),
        };
        let recorder = recorder_from_client(header.local_client_id);
        let mut manifest = build_manifest(&header, bytes.len() as u64, coverage, recorder);
        // The final coverage arrives with the `done` update.
        manifest.coverage.warnings.clear();
        manifest.coverage.unsupported_fields.clear();
        shared.publish(
            &Update::Open {
                manifest: &manifest,
            },
            |_| {},
        )?;

        let terrain_shared = Arc::clone(&shared);
        let terrain_bytes = Arc::clone(&bytes);
        spawn("live terrain", move || {
            let loaded = catch_unwind(AssertUnwindSafe(|| terrain_loader(&header, &terrain_bytes)))
                .unwrap_or_else(|_| Err("the terrain loader stopped".to_owned()));
            drop(terrain_bytes);
            publish_terrain(&terrain_shared, loaded);
        })?;
        let decode_shared = Arc::clone(&shared);
        spawn("live decode", move || {
            let result = catch_unwind(AssertUnwindSafe(|| run(&decode_shared, &bytes)));
            let error = match result {
                Ok(Ok(())) => return,
                Ok(Err(error)) => error.to_string(),
                Err(_) => "the demo decoder stopped".to_owned(),
            };
            // A plain text message always encodes.
            let _ = decode_shared.publish(&Update::Error { message: &error }, |_| {});
        })?;
        Ok(Self { shared })
    }

    /// Update lines from number `from` on. Waits up to `wait` for the first.
    ///
    /// Each line is one JSON object without a line break.
    #[must_use]
    pub fn updates(&self, from: usize, wait: Duration) -> Vec<Arc<str>> {
        let deadline = Instant::now() + wait;
        let mut board = self.shared.board();
        while board.updates.len() <= from {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Vec::new();
            }
            board = self
                .shared
                .changed
                .wait_timeout(board, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        board.updates[from..].to_vec()
    }

    /// Event chunks `from..=to`, or `None` when one of them does not exist or
    /// the range is too long.
    #[must_use]
    pub fn events(&self, from: usize, to: usize) -> Option<Vec<Arc<[u8]>>> {
        if to.checked_sub(from)? >= MAX_READ_CHUNKS {
            return None;
        }
        Some(self.shared.board().events.get(from..=to)?.to_vec())
    }

    /// Chunks that turn checkpoint `base` into checkpoint `index`: first the
    /// removed entity keys, then the changed rows. Checkpoint 0 is empty.
    ///
    /// Returns `None` when one of the checkpoints does not exist.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] when a row cannot be encoded.
    pub fn checkpoint(
        &self,
        base: usize,
        index: usize,
    ) -> Result<Option<Vec<Vec<u8>>>, ReplayError> {
        use rayon::prelude::*;
        let Some(delta) = self.shared.board().checkpoints.delta(base, index) else {
            return Ok(None);
        };
        let mut chunks = vec![pack_rows(&delta.removed, |key| *key)?];
        let changed: Result<Vec<Vec<u8>>, ReplayError> = delta
            .changed
            .par_chunks(STATE_CHUNK_ROWS)
            .map(|rows| {
                pack_rows(rows, |Version { entity, components }| StateRow {
                    entity: *entity,
                    components,
                })
            })
            .collect();
        chunks.extend(changed?);
        Ok(Some(chunks))
    }

    /// One terrain file, or `None` while the session has no terrain.
    #[must_use]
    pub fn terrain(&self, part: LiveTerrainPart) -> Option<Vec<u8>> {
        let (metadata, terrain) = self.shared.board().terrain.clone()?;
        Some(match part {
            LiveTerrainPart::Metadata => metadata.to_vec(),
            LiveTerrainPart::Heights => terrain.heights.clone(),
            LiveTerrainPart::Surface => terrain.surface.clone(),
        })
    }
}

/// Start one named session thread.
fn spawn(name: &str, body: impl FnOnce() + Send + 'static) -> Result<(), ReplayError> {
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(body)
        .map(drop)
        .map_err(|source| ReplayError::io(name, source))
}

/// Entity state at a checkpoint, as the archive writes it.
#[derive(Serialize)]
struct StateRow<'a> {
    entity: EntityKey,
    components: &'a ComponentMap,
}

/// `entity.patch` event of a live movement packet, without its demo source.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PatchRow<'a> {
    kind: &'static str,
    t_ms: u64,
    seq: u64,
    entity: EntityKey,
    set: PatchSet<'a>,
    clear: [&'static str; 0],
}

/// Components of a [`PatchRow`], in `ComponentMap` order.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PatchSet<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    transform: Option<&'a TransformComponent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent: Option<&'a ParentComponent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model_state: Option<&'a ModelStateComponent>,
}

impl<'a> From<&'a TransformPatch> for PatchRow<'a> {
    fn from(patch: &'a TransformPatch) -> Self {
        Self {
            kind: "entity.patch",
            t_ms: patch.t_ms,
            seq: patch.seq,
            entity: patch.entity,
            set: PatchSet {
                transform: patch.transform.as_ref(),
                parent: patch.parent.as_ref(),
                model_state: patch.model_state.as_ref(),
            },
            clear: [],
        }
    }
}

/// Wrap a row that the chunk format cannot hold.
fn encode_error(what: &'static str) -> impl Fn(PackError) -> ReplayError {
    move |error| {
        PipelineError::Encode {
            what,
            source: serde::ser::Error::custom(error),
        }
        .into()
    }
}

/// Encode one chunk of rows.
fn pack_rows<'a, T, R: Serialize>(
    rows: &'a [T],
    view: impl Fn(&'a T) -> R,
) -> Result<Vec<u8>, ReplayError> {
    let mut packer = ChunkPacker::new();
    for row in rows {
        packer
            .push(&view(row))
            .map_err(encode_error("checkpoint"))?;
    }
    packer.finish().map_err(encode_error("checkpoint"))
}

/// Encode one chunk of timeline events.
fn pack_events(items: &[ExportItem]) -> Result<Vec<u8>, ReplayError> {
    let mut packer = ChunkPacker::new();
    for item in items {
        match item {
            ExportItem::Full(event) => packer.push(event.as_ref()),
            ExportItem::TransformPatch(patch) => packer.push(&PatchRow::from(patch.as_ref())),
        }
        .map_err(encode_error("event"))?;
    }
    packer.finish().map_err(encode_error("event"))
}

/// Cut a batch into chunks of bounded length and time span.
fn split_batch(items: &[ExportItem]) -> Vec<&[ExportItem]> {
    let mut chunks = Vec::with_capacity(items.len() / EVENT_CHUNK_ROWS + 1);
    let mut rest = items;
    while let Some(first) = rest.first() {
        let limit = first.t_ms() + CHUNK_SPAN_MS;
        let window = &rest[..rest.len().min(EVENT_CHUNK_ROWS)];
        // Event times never go back, so the span limit is a partition point.
        let (chunk, tail) = rest.split_at(window.partition_point(|item| item.t_ms() <= limit));
        chunks.push(chunk);
        rest = tail;
    }
    chunks
}

/// Publish the terrain result, or the reason that there is none.
fn publish_terrain(shared: &Shared, loaded: LiveTerrain) {
    let warning = match loaded {
        Ok(Some(map)) => match offer_terrain(shared, &map) {
            Ok(()) => return,
            Err(error) => format!("Terrain is absent: {error}"),
        },
        Ok(None) => "Terrain is absent.".to_owned(),
        Err(reason) => format!("Terrain is absent: {reason}"),
    };
    let update = Update::Terrain {
        present: false,
        decor: &[],
        warnings: &[warning],
    };
    // A plain text message always encodes.
    let _ = shared.publish(&update, |_| {});
}

fn offer_terrain(shared: &Shared, map: &PreparedMap) -> Result<(), ReplayError> {
    let metadata =
        serde_json::to_vec(&map.terrain.metadata).map_err(|source| PipelineError::Encode {
            what: "terrain metadata",
            source,
        })?;
    let update = Update::Terrain {
        present: true,
        decor: &map.decor,
        warnings: &map.terrain.warnings,
    };
    shared.publish(&update, |board| {
        board.terrain = Some((metadata.into(), Arc::clone(&map.terrain)));
    })
}

/// Decode records into waves until the demo ends or the reducer stops.
///
/// Unlike an export, this scans the records wave by wave, so a long demo does
/// not delay the first frame.
fn decode_waves(
    mut decoder: Decoder,
    bytes: &[u8],
    waves: &SyncSender<DecodeWave>,
) -> Result<Decoder, ReplayError> {
    let mut scanner = DemoScanner::new(bytes)?;
    let mut slices: Vec<RecordSlice> = Vec::with_capacity(WAVE_SLICES);
    let mut size = FIRST_WAVE_SLICES;
    loop {
        slices.clear();
        // Records before a broken one still play.
        let mut broken = None;
        while slices.len() < size {
            match scanner.next_slice() {
                Ok(Some(slice)) => slices.push(slice),
                Ok(None) => break,
                Err(error) => {
                    broken = Some(error);
                    break;
                }
            }
        }
        if let Some(last) = slices.last() {
            let chunks = decoder
                .decode_slices_chunked(bytes, &slices)
                .map_err(ReplayError::Decode)?;
            let wave = DecodeWave {
                offset: last.offset,
                t_ms: last.t_ms,
                ordinal: last.ordinal,
                chunks,
            };
            if waves.send(wave).is_err() {
                return Err(PipelineError::StageStopped { stage: "normalize" }.into());
            }
        }
        if let Some(error) = broken {
            return Err(error.into());
        }
        if slices.len() < size {
            return Ok(decoder);
        }
        size = WAVE_SLICES;
    }
}

/// Publishes reduction batches as they arrive.
struct Publisher<'a> {
    shared: &'a Shared,
    /// Event chunks published so far.
    chunks: usize,
    /// Catalog of the first frame; `None` after it went out.
    first_players: Option<PlayerCatalog>,
}

impl Publisher<'_> {
    fn run(mut self, batches: Receiver<WriterMessage>) -> Result<(), ReplayError> {
        for batch in batches {
            if self.shared.cancelled() {
                return Err(PipelineError::StageStopped { stage: "viewer" }.into());
            }
            match batch {
                WriterMessage::Events(items) => self.events(&items)?,
                WriterMessage::Activity(rows) => self.activity(&rows)?,
                WriterMessage::Checkpoint(job) => {
                    let update = Update::Checkpoint {
                        t_ms: job.at,
                        after_seq: job.after_seq,
                        entities: job.entity_count,
                    };
                    self.shared
                        .publish(&update, |board| board.checkpoints.push(job.records))?;
                }
                // Only the archive writer finishes with a request.
                WriterMessage::Finish(_) => {}
            }
        }
        if self.first_players.is_some() {
            self.publish_first_players()?;
        }
        Ok(())
    }

    fn events(&mut self, items: &[ExportItem]) -> Result<(), ReplayError> {
        use rayon::prelude::*;
        let Some(last) = items.last() else {
            return Ok(());
        };
        let split = split_batch(items);
        let packed: Result<Vec<Vec<u8>>, ReplayError> =
            split.par_iter().map(|chunk| pack_events(chunk)).collect();
        let packed = packed?;
        self.chunks += packed.len();
        if self.chunks > MAX_LIVE_CHUNKS {
            return Err(crate::replay::ArchiveError::new(
                "live session",
                "has more event chunks than the limit",
            )
            .max(MAX_LIVE_CHUNKS as u64)
            .into());
        }
        let entries: Vec<[u64; 6]> = split
            .iter()
            .zip(&packed)
            .filter_map(|(chunk, bytes)| {
                let (first, last) = (chunk.first()?, chunk.last()?);
                Some([
                    first.t_ms(),
                    last.t_ms(),
                    first.seq(),
                    last.seq(),
                    chunk.len() as u64,
                    bytes.len() as u64,
                ])
            })
            .collect();
        let full = || {
            items.iter().filter_map(|item| match item {
                ExportItem::Full(event) => Some(event.as_ref()),
                ExportItem::TransformPatch(_) => None,
            })
        };
        let chat: Vec<&Event> = full()
            .filter(|event| matches!(event, Event::Chat(_)))
            .collect();
        self.shared
            .publish(&Update::Events { entries, chat }, |board| {
                board.events.extend(packed.into_iter().map(Arc::from));
            })?;
        if let Some(players) = self.first_players.as_mut() {
            for event in full() {
                players.observe(event)?;
            }
            if last.t_ms() > LOOKAHEAD_MS {
                self.publish_first_players()?;
            }
        }
        Ok(())
    }

    /// The rows are JSON lines already, so they go into the update as text.
    fn activity(&self, rows: &[ActivityRow]) -> Result<(), ReplayError> {
        let rows: Result<Vec<&str>, _> = rows
            .iter()
            .map(|row| std::str::from_utf8(&row.bytes).map(str::trim_end))
            .collect();
        let rows = rows.map_err(|error| PipelineError::Encode {
            what: "activity",
            source: serde::ser::Error::custom(error),
        })?;
        let line = format!(r#"{{"type":"activity","rows":[{}]}}"#, rows.join(","));
        self.shared.publish_line(line, |_| {});
        Ok(())
    }

    fn publish_first_players(&mut self) -> Result<(), ReplayError> {
        match self.first_players.take() {
            Some(players) => publish_players(self.shared, players),
            None => Ok(()),
        }
    }
}

/// Largest event chunk count of one session. Every chunk but the last of a
/// batch is full or spans [`CHUNK_SPAN_MS`], so valid demos stay far below it.
const MAX_LIVE_CHUNKS: usize = MAX_ENTRIES * 4;

fn publish_players(shared: &Shared, catalog: PlayerCatalog) -> Result<(), ReplayError> {
    let recorder_id = catalog.recorder.map(SteamId);
    let players = &catalog.into_values();
    shared.publish(
        &Update::Players {
            players,
            recorder_id,
        },
        |_| {},
    )
}

/// Run every stage of one session and publish the final update.
fn run(shared: &Shared, bytes: &[u8]) -> Result<(), ReplayError> {
    let header = DemoScanner::new(bytes)?.header().clone();
    let recorder = recorder_from_client(header.local_client_id);
    let decoder = Decoder::new(header.clone(), None)?;
    let (batch_tx, batch_rx) = sync_channel::<WriterMessage>(WRITER_LANE_DEPTH);
    let (wave_tx, wave_rx) = sync_channel::<DecodeWave>(WAVE_LANE_DEPTH);
    let stage = NormalizerStage {
        normalizer: Normalizer::new(&header),
        sink: ExportSink::new(header.duration_ms),
        players: PlayerCatalog::new(recorder),
        assets: RequiredAssets::default(),
        waves: wave_rx,
        batches: batch_tx,
        progress: None,
    };
    let publisher = Publisher {
        shared,
        chunks: 0,
        first_players: Some(PlayerCatalog::new(recorder)),
    };
    std::thread::scope(|scope| {
        let publishing = scope.spawn(move || publisher.run(batch_rx));
        let decoding = scope.spawn(move || decode_waves(decoder, bytes, &wave_tx));
        // The reducer owns both lanes, so its end also ends the other stages.
        let reduced = normalize_waves(stage);
        let waves_done = join_stage(decoding, "prefetch");
        let NormalizedReduction {
            normalizer,
            players,
            batches,
            ..
        } = match reduced {
            Ok(reduction) => reduction,
            Err(NormalizeError::Stage(error)) => {
                let _ = publishing.join();
                return Err(error);
            }
            Err(NormalizeError::ArchiveGone) => return join_stage(publishing, "viewer")?,
        };
        drop(batches);
        join_stage(publishing, "viewer")??;
        let decoder = waves_done??;
        let mut coverage = coverage_from_decode(&decoder.coverage());
        coverage.gaps.extend(normalizer.coverage_gaps());
        coverage.warnings.extend(normalizer.warning_diagnostics());
        coverage.warnings.extend(players.recorder_warning());
        let recorder = players.recorder;
        let manifest = build_manifest(&header, bytes.len() as u64, coverage, recorder);
        publish_players(shared, players)?;
        let done = Update::Done {
            coverage: &manifest.coverage,
        };
        shared.publish(&done, |_| {})
    })
}

#[cfg(test)]
#[path = "live/tests.rs"]
pub(crate) mod tests;
