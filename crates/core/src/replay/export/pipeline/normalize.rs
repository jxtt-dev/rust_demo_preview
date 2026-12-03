//! Normalize stage: reduces decoded waves into events, catalog rows, and archive batches.

use std::sync::mpsc::{Receiver, SyncSender};

use super::super::encode::ExportItem;
use super::super::writer::{RequiredAssets, observe_assets};
use super::sink::{EVENT_BATCH_ITEMS, ExportSink};
use super::{DecodeWave, ExportProgress, WriterMessage};
use crate::replay::ReplayError;
use crate::replay::players::PlayerCatalog;
use crate::state::Normalizer;

/// Normalize-stage failure.
#[derive(Debug)]
pub(super) enum NormalizeError {
    /// Reduction or catalog observation failed.
    Stage(ReplayError),
    /// Archive thread exited; join it for the real error.
    ArchiveGone,
}

impl From<ReplayError> for NormalizeError {
    fn from(error: ReplayError) -> Self {
        Self::Stage(error)
    }
}

/// Owned lanes and state for the normalize stage.
pub(super) struct NormalizerStage<'a> {
    /// Reduction state.
    pub(super) normalizer: Normalizer,
    /// Buffered export records and queued archive batches.
    pub(super) sink: ExportSink,
    /// Observed player catalog.
    pub(super) players: PlayerCatalog,
    /// Required asset combinations.
    pub(super) assets: RequiredAssets,
    /// Decoded waves from the prefetch thread.
    pub(super) waves: Receiver<DecodeWave>,
    /// Archive lane to the archive thread.
    pub(super) batches: SyncSender<WriterMessage>,
    /// Progress callback.
    pub(super) progress: Option<&'a dyn Fn(ExportProgress)>,
}

/// Reduction output handed from the normalize stage to the finish step.
pub(crate) struct NormalizedReduction {
    /// World and diagnostics after the last wave.
    pub(crate) normalizer: Normalizer,
    /// Observed player catalog.
    pub(crate) players: PlayerCatalog,
    /// Required asset combinations.
    pub(crate) assets: RequiredAssets,
    /// Archive lane; the finish step sends through it, then it closes.
    pub(crate) batches: SyncSender<WriterMessage>,
}

/// Reduce one observation, then forward fresh events to the catalog and archive.
fn observe_one(
    stage: &mut NormalizerStage<'_>,
    observation: crate::decode::Observation,
) -> Result<(), NormalizeError> {
    stage.sink.mark();
    stage
        .normalizer
        .observe(observation, &mut stage.sink)
        .map_err(ReplayError::Contract)?;
    // Only full events carry identity and asset data; live transform patches
    // never do.
    for item in stage.sink.new_items() {
        let ExportItem::Full(event) = item else {
            continue;
        };
        stage.players.observe(event)?;
        observe_assets(&mut stage.assets, stage.normalizer.world(), event);
    }
    if stage.sink.pending_events.len() >= EVENT_BATCH_ITEMS {
        stage.sink.flush_pending();
    }
    super::send_batches(&mut stage.sink, &stage.batches).map_err(|_| NormalizeError::ArchiveGone)
}

/// Queue trailing checkpoints and buffered events after the last wave.
fn flush_trailing(stage: &mut NormalizerStage<'_>) -> Result<(), NormalizeError> {
    stage.sink.flush_to_end(stage.normalizer.world());
    super::send_batches(&mut stage.sink, &stage.batches).map_err(|_| NormalizeError::ArchiveGone)
}

/// Run reduction over decoded waves for the normalize stage.
pub(crate) fn normalize_waves(
    mut stage: NormalizerStage<'_>,
) -> Result<NormalizedReduction, NormalizeError> {
    while let Ok(wave) = stage.waves.recv() {
        for observation in wave.chunks.into_iter().flatten() {
            observe_one(&mut stage, observation)?;
        }
        if let Some(report) = stage.progress {
            report(ExportProgress {
                offset: wave.offset,
                t_ms: wave.t_ms,
                ordinal: wave.ordinal,
            });
        }
    }
    flush_trailing(&mut stage)?;
    let NormalizerStage {
        normalizer,
        players,
        assets,
        batches,
        ..
    } = stage;
    Ok(NormalizedReduction {
        normalizer,
        players,
        assets,
        batches,
    })
}
