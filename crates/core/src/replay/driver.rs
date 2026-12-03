//! Shared demo decode driver for replay readers and the export pipeline.
//!
//! The constants bound the prefetch waves. [`decode_demo_events`] runs the
//! reader-side decode, normalize, and sink stages for one demo.

use std::ops::ControlFlow;
use std::path::Path;

use crate::contract::Event;
use crate::decode::{DecodeCoverage, Decoder, Observation};
use crate::state::{CatalogSink, Normalizer};

use super::error::{PipelineError, ReplayError};

/// Input records decoded per prefetch wave. Bounds the source records in
/// flight, not the decoded output.
pub(crate) const WAVE_SLICES: usize = 32_768;
/// Depth of the wave lane between prefetch decode and normalization.
pub(crate) const WAVE_LANE_DEPTH: usize = 2;

/// Decode one demo and pass each normalized event to `on_event`.
///
/// The whole demo is read into memory and indexed before the first callback, so
/// a time range in a query limits decoding and callbacks only, not memory: peak
/// use stays proportional to the input size. Streaming export is a separate
/// design change.
///
/// Stops when `on_event` returns [`ControlFlow::Break`]. The prefetch thread is
/// always joined, so a decoder panic becomes [`PipelineError::StagePanicked`].
/// The return value is the decode coverage, which holds the warnings for the
/// decoded part of the demo.
pub(crate) fn decode_demo_events(
    path: &Path,
    mut on_event: impl FnMut(&Event) -> Result<ControlFlow<()>, ReplayError>,
) -> Result<DecodeCoverage, ReplayError> {
    let raw = crate::demo::read_demo_bytes(path)?;
    let (header, slices) = crate::demo::scan_demo_bytes(&raw)?;
    std::thread::scope(|scope| -> Result<DecodeCoverage, ReplayError> {
        let (dec_tx, dec_rx) =
            std::sync::mpsc::sync_channel::<Vec<Vec<Observation>>>(WAVE_LANE_DEPTH);
        let prefetch_header = header.clone();
        let prefetch = scope.spawn(move || -> Result<DecodeCoverage, ReplayError> {
            let mut decoder = Decoder::new(prefetch_header, None)?;
            for wave in slices.chunks(WAVE_SLICES) {
                let chunks = decoder
                    .decode_slices_chunked(&raw, wave)
                    .map_err(ReplayError::Decode)?;
                if dec_tx.send(chunks).is_err() {
                    // The receiver stopped; the coverage so far still describes
                    // the decoded part of the demo.
                    break;
                }
            }
            Ok(decoder.coverage())
        });
        let mut normalizer = Normalizer::new(&header);
        let mut sink = CatalogSink::default();
        let mut callback_error: Option<ReplayError> = None;
        'outer: for chunks in dec_rx {
            for observation in chunks.into_iter().flatten() {
                if let Err(error) = normalizer.observe(observation, &mut sink) {
                    callback_error = Some(ReplayError::Contract(error));
                    break 'outer;
                }
                for event in sink.take_events() {
                    match on_event(&event) {
                        Ok(ControlFlow::Continue(())) => {}
                        Ok(ControlFlow::Break(())) => {
                            break 'outer;
                        }
                        Err(error) => {
                            callback_error = Some(error);
                            break 'outer;
                        }
                    }
                }
            }
        }
        let Ok(finished) = prefetch.join() else {
            return Err(PipelineError::StagePanicked { stage: "decoder" }.into());
        };
        if let Some(error) = callback_error {
            return Err(error);
        }
        finished
    })
}
