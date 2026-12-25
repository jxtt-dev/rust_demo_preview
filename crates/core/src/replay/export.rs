//! Public export entry point for `.rustreplay` archives.
//!
//! [`export_demo_to_replay`] runs the full demo-to-archive export.

mod encode;
mod manifest;
mod pipeline;
mod shard;
#[cfg(test)]
pub(crate) mod test_helpers;
mod writer;

#[cfg(test)]
pub(crate) use pipeline::test_demo;
pub use pipeline::{ExportProgress, LiveReplay, LiveTerrain, LiveTerrainPart};
use pipeline::{PendingTerrain, PipelineInput, join_stage, run_export_pipeline};
pub(crate) use pipeline::{VIEW_VERSION, ViewIndex};

use std::path::Path;
use std::sync::Arc;

use super::error::{PipelineError, ReplayError};
use crate::demo::Header;
use crate::fsutil::same_file;
use crate::terrain::PreparedMap;

/// Summary of one completed export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportSummary {
    /// Total number of events: the sum of the timeline entry record counts.
    pub events: u64,
    /// Recording duration in milliseconds.
    pub duration_ms: u64,
}

/// Collect the public facts of an exported manifest.
fn summarize(manifest: &crate::contract::Manifest) -> ExportSummary {
    ExportSummary {
        events: manifest.events.iter().map(|entry| entry.records).sum(),
        duration_ms: manifest.duration_ms,
    }
}

/// Export one `.dem` file while a terrain loader runs concurrently.
///
/// Reads and scans the demo once, then runs `terrain_loader` on its own thread
/// inside a `std::thread::scope` together with the decode, normalize, and
/// archive stages. The loader thread is joined on every path, so a loader
/// panic becomes [`ReplayError::Pipeline`] and never unwinds the caller.
///
/// A loader result of `Ok(None)` exports an archive without terrain.
///
/// # Errors
///
/// Returns [`ReplayError`] when `demo_path` and `output` name the same file,
/// on invalid demo bytes, decode failures, loader failures, or archive
/// violations.
pub fn export_demo_to_replay<F>(
    demo_path: &Path,
    output: &Path,
    terrain_loader: F,
    voice_dir: Option<&Path>,
    progress: Option<&dyn Fn(ExportProgress)>,
) -> Result<ExportSummary, ReplayError>
where
    F: FnOnce(&Header) -> Result<Option<Arc<PreparedMap>>, ReplayError> + Send,
{
    if same_file(demo_path, output) {
        return Err(ReplayError::io(
            output,
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "demo and output name the same file",
            ),
        ));
    }
    let raw_bytes = crate::demo::read_demo_bytes(demo_path)?;
    let (header, slices) = crate::demo::scan_demo_bytes(&raw_bytes)?;
    let (loader_tx, loader_rx) = std::sync::mpsc::sync_channel(1);
    std::thread::scope(|scope| -> Result<ExportSummary, ReplayError> {
        let header_ref = &header;
        let loader = scope.spawn(move || {
            let result = terrain_loader(header_ref);
            // Receiver dropped after an earlier pipeline error; it surfaces there.
            let _ = loader_tx.send(result);
        });
        let exported = run_export_pipeline(PipelineInput {
            raw_bytes: &raw_bytes,
            header: &header,
            slices: &slices,
            output,
            voice_dir,
            progress,
            terrain: PendingTerrain { recv: loader_rx },
        });
        let loader = join_stage(loader, "terrain loader");
        match exported {
            Ok(manifest) => match loader {
                Ok(()) => Ok(summarize(&manifest)),
                Err(error) => Err(error),
            },
            Err(error) => match loader {
                // The pipeline stopped because the loader thread died, so the
                // loader error is the cause.
                Err(loader_error)
                    if matches!(
                        &error,
                        ReplayError::Pipeline(PipelineError::StageStopped {
                            stage: "terrain loader"
                        })
                    ) =>
                {
                    Err(loader_error)
                }
                _ => Err(error),
            },
        }
    })
}
