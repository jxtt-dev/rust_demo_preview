//! Export pipeline: thread stages and channels.
//!
//! `run_export_pipeline` wires decode, normalize, and archive stages. The
//! export-side sink lives in `sink`, and the normalize stage in `normalize`.

mod live;
mod normalize;
mod sink;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender};
use std::thread::ScopedJoinHandle;

#[cfg(test)]
pub(crate) use live::tests::demo as test_demo;
pub use live::{LiveReplay, LiveTerrain, LiveTerrainPart};
pub(crate) use live::{VIEW_VERSION, ViewIndex};
pub(super) use normalize::NormalizedReduction;
use normalize::{NormalizeError, NormalizerStage, normalize_waves};
pub(super) use sink::ExportSink;

use super::encode::ExportItem;
use super::manifest::coverage_from_decode;
use super::writer::{
    ActivityRow, ArchiveWriter, CheckpointJob, FinishRequest, RequiredAssets, TerrainBlobs,
};
use crate::contract::Manifest;
use crate::decode::{Decoder, Observation};
use crate::demo::{Header, RecordSlice};
use crate::replay::driver::{WAVE_LANE_DEPTH, WAVE_SLICES};
use crate::replay::players::{PlayerCatalog, recorder_from_client};
use crate::replay::{PipelineError, ReplayError};
use crate::state::Normalizer;
use crate::terrain::PreparedMap;

/// Depth of the lane from normalization to the archive thread.
pub(crate) const WRITER_LANE_DEPTH: usize = 32;

/// Reduction batches sent from the normalizer thread to the archive thread.
pub(crate) enum WriterMessage {
    /// A batch of validated timeline events.
    Events(Vec<ExportItem>),
    /// Activity lines with endpoints.
    Activity(Vec<ActivityRow>),
    /// Checkpoint request with a world snapshot.
    Checkpoint(CheckpointJob),
    /// Finalize request carrying catalog, assets, and coverage.
    Finish(Box<FinishRequest>),
}

/// Streaming export progress for one demo record, in file order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportProgress {
    /// File offset of the leading zero boundary.
    pub offset: u64,
    /// Record timestamp in milliseconds.
    pub t_ms: u64,
    /// Zero-based record index.
    pub ordinal: u64,
}

/// One decoded wave from the prefetch thread.
struct DecodeWave {
    /// File offset of the wave boundary.
    offset: u64,
    /// Record timestamp in milliseconds.
    t_ms: u64,
    /// Zero-based record index.
    ordinal: u64,
    /// Decoded observations per decode chunk.
    chunks: Vec<Vec<Observation>>,
}

/// Terrain and decor source resolved right before the finish request.
pub(crate) struct PendingTerrain {
    /// Loader result channel.
    pub(crate) recv: std::sync::mpsc::Receiver<Result<Option<Arc<PreparedMap>>, ReplayError>>,
}

impl PendingTerrain {
    /// Resolve into serialized terrain blobs plus decor placements.
    fn resolve(
        self,
    ) -> Result<(Option<TerrainBlobs>, Vec<crate::contract::DecorPlacement>), ReplayError> {
        let loaded = self.recv.recv().map_err(|_| PipelineError::StageStopped {
            stage: "terrain loader",
        })??;
        Ok(match loaded {
            None => (None, Vec::new()),
            Some(prepared) => (
                Some(TerrainBlobs::from_terrain(&prepared.terrain)?),
                prepared.decor.to_vec(),
            ),
        })
    }
}

/// Pipeline inputs: pre-read demo bytes plus run configuration.
pub(crate) struct PipelineInput<'a> {
    /// Full `.dem` bytes already read from disk.
    pub(crate) raw_bytes: &'a [u8],
    /// Parsed demo header.
    pub(crate) header: &'a Header,
    /// Scanned record slices of `raw_bytes`.
    pub(crate) slices: &'a [RecordSlice],
    /// Final archive path.
    pub(crate) output: &'a Path,
    /// Voice export directory when enabled.
    pub(crate) voice_dir: Option<&'a Path>,
    /// Progress callback.
    pub(crate) progress: Option<&'a dyn Fn(ExportProgress)>,
    /// Terrain loader delivery.
    pub(crate) terrain: PendingTerrain,
}

/// Drain reduction batches into an archive writer on one thread.
pub(super) fn run_archive(rx: Receiver<WriterMessage>) -> Result<Manifest, ReplayError> {
    let mut archive = ArchiveWriter::new();
    for batch in rx {
        if let Some(manifest) = archive.apply(batch)? {
            return Ok(manifest);
        }
    }
    Err(PipelineError::Unfinished.into())
}

/// Queue drained sink batches to the archive thread.
///
/// A closed lane reports the archive stage; the archive join gives the cause.
pub(super) fn send_batches(
    sink: &mut ExportSink,
    batches: &SyncSender<WriterMessage>,
) -> Result<(), ReplayError> {
    for batch in sink.drain() {
        batches
            .send(batch)
            .map_err(|_| PipelineError::StageStopped { stage: "archive" })?;
    }
    Ok(())
}

/// Inputs for the finish step: archive path, header view, and terrain delivery.
pub(super) struct FinishInputs<'a> {
    /// Parsed demo header.
    pub(super) header: &'a Header,
    /// Input byte count.
    pub(super) input_bytes: u64,
    /// Final archive path.
    pub(super) output: &'a Path,
    /// Terrain loader delivery.
    pub(super) terrain: PendingTerrain,
}

/// Join one pipeline thread, turning a panic into an error.
pub(super) fn join_stage<T>(
    handle: ScopedJoinHandle<'_, T>,
    stage: &'static str,
) -> Result<T, ReplayError> {
    handle
        .join()
        .map_err(|_| PipelineError::StagePanicked { stage }.into())
}

/// Decode `.dem` slices into waves on the prefetch thread.
fn prefetch_decode_waves(
    mut decoder: Decoder,
    raw_bytes: &[u8],
    slices: &[RecordSlice],
    waves: &SyncSender<DecodeWave>,
) -> Result<Decoder, ReplayError> {
    for wave in slices.chunks(WAVE_SLICES) {
        let chunks = decoder
            .decode_slices_chunked(raw_bytes, wave)
            .map_err(ReplayError::Decode)?;
        if let Some(last) = wave.last() {
            waves
                .send(DecodeWave {
                    offset: last.offset,
                    t_ms: last.t_ms,
                    ordinal: last.ordinal,
                    chunks,
                })
                .map_err(|_| PipelineError::StageStopped { stage: "normalize" })?;
        }
    }
    Ok(decoder)
}

/// Assemble coverage, resolve terrain, and send the finish message.
pub(super) fn finish_export(
    reduction: NormalizedReduction,
    decoder: &Decoder,
    context: FinishInputs<'_>,
    archive: ScopedJoinHandle<'_, Result<Manifest, ReplayError>>,
) -> Result<Manifest, ReplayError> {
    let NormalizedReduction {
        normalizer,
        players,
        assets,
        batches,
    } = reduction;
    let recorder = players.recorder;
    let recorder_warning = players.recorder_warning();
    let mut coverage = coverage_from_decode(&decoder.coverage());
    coverage.gaps.extend(normalizer.coverage_gaps());
    coverage.warnings.extend(normalizer.warning_diagnostics());
    coverage.warnings.extend(recorder_warning);
    let (terrain_blobs, resolved_decor) = match context.terrain.resolve() {
        Ok(value) => value,
        Err(error) => {
            // Close the lane, then join the archive thread so a panic there
            // cannot hide this error.
            drop(batches);
            let _ = join_stage(archive, "archive");
            return Err(error);
        }
    };
    let finish = WriterMessage::Finish(Box::new(FinishRequest {
        players: players.into_values(),
        recorder,
        assets,
        coverage,
        terrain: terrain_blobs,
        decor: resolved_decor,
        header: context.header.clone(),
        input_bytes: context.input_bytes,
        output: context.output.to_path_buf(),
    }));
    // A failed send means the archive thread already exited; the join surfaces its error.
    let _ = batches.send(finish);
    join_stage(archive, "archive")?
}

/// Run the three-stage export pipeline for one `.dem` file.
///
/// The prefetch and archive threads cooperate with the normalize stage
/// through bounded channels; terrain resolves right before the finish
/// request. Every thread is joined on every path, so the first stage error
/// stays visible. A dead archive lane reports the archive error, and a dead
/// prefetch lane reports the prefetch error.
///
/// # Errors
///
/// Returns [`ReplayError`] on invalid demo bytes, decode failures, or
/// archive violations.
pub(crate) fn run_export_pipeline(input: PipelineInput<'_>) -> Result<Manifest, ReplayError> {
    let PipelineInput {
        raw_bytes,
        header,
        slices,
        output,
        voice_dir,
        progress,
        terrain,
    } = input;
    let input_bytes = raw_bytes.len() as u64;
    let decoder = Decoder::new(header.clone(), voice_dir)?;
    let (batch_tx, batch_rx) = std::sync::mpsc::sync_channel::<WriterMessage>(WRITER_LANE_DEPTH);
    let (wave_tx, wave_rx) = std::sync::mpsc::sync_channel::<DecodeWave>(WAVE_LANE_DEPTH);
    let stage = NormalizerStage {
        normalizer: Normalizer::new(header),
        sink: ExportSink::new(header.duration_ms),
        players: PlayerCatalog::new(recorder_from_client(header.local_client_id)),
        assets: RequiredAssets::default(),
        waves: wave_rx,
        batches: batch_tx,
        progress,
    };
    let finish = FinishInputs {
        header,
        input_bytes,
        output,
        terrain,
    };
    std::thread::scope(|scope| {
        let archive = scope.spawn(move || run_archive(batch_rx));
        let prefetch =
            scope.spawn(move || prefetch_decode_waves(decoder, raw_bytes, slices, &wave_tx));
        let reduction = match normalize_waves(stage) {
            Ok(reduction) => reduction,
            // Join both lanes first, so a panic in either cannot hide the
            // reduction error. Their own errors are consequences of it.
            Err(NormalizeError::Stage(error)) => {
                let _ = prefetch.join();
                let _ = archive.join();
                return Err(error);
            }
            // The archive error caused the lane failure.
            Err(NormalizeError::ArchiveGone) => {
                let _ = prefetch.join();
                return join_stage(archive, "archive")?;
            }
        };
        let decoder = match join_stage(prefetch, "prefetch") {
            Ok(Ok(decoder)) => decoder,
            Ok(Err(error)) => {
                // Close the lane, then join the archive thread so a panic there
                // cannot hide this error.
                drop(reduction);
                let _ = join_stage(archive, "archive");
                return Err(error);
            }
            Err(error) => {
                drop(reduction);
                let _ = join_stage(archive, "archive");
                return Err(error);
            }
        };
        finish_export(reduction, &decoder, finish, archive)
    })
}
