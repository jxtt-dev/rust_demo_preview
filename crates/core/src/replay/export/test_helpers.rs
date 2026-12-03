//! Shared fixtures and an event-list export driver for replay tests.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{SyncSender, sync_channel};

use super::pipeline::WriterMessage;
use super::pipeline::{
    ExportSink, FinishInputs, NormalizedReduction, PendingTerrain, WRITER_LANE_DEPTH,
    finish_export, run_archive, send_batches,
};
use super::writer::{RequiredAssets, observe_assets};
use crate::contract::{DecorPlacement, Event, Manifest};
use crate::decode::Decoder;
use crate::demo::Header;
use crate::replay::error::ReplayError;
use crate::replay::players::{PlayerCatalog, recorder_from_client};
use crate::state::{Normalizer, Sink};
use crate::terrain::{PreparedMap, Terrain};

/// Inputs for the event-list export driver.
pub(crate) struct ExportInputs<'a> {
    /// Reduced timeline events in sequence order.
    pub(crate) events: Vec<Event>,
    /// Parsed demo header.
    pub(crate) header: &'a Header,
    /// Final archive path.
    pub(crate) output: &'a Path,
    /// Input byte count recorded in the manifest.
    pub(crate) input_bytes: u64,
    /// Terrain delivered to the finish step; the decor comes from it.
    pub(crate) terrain: Option<&'a Terrain>,
}

/// Export a reduced event list to a `.rustreplay` archive.
///
/// The decode and normalize stages are replaced by the given event list, so
/// the tests drive the production sink, archive thread, and finish step.
///
/// A [`Normalizer`] observes decoded packets, not finished events, so this
/// driver cannot feed the events back through `normalize_waves`. The
/// normalizer world is the same one the sink sees, but reduction diagnostics
/// stay empty; tests that need them call `normalize_waves` with observations.
pub(crate) fn export_events(input: ExportInputs<'_>) -> Result<Manifest, ReplayError> {
    export_events_with_decor(input, &[])
}

/// Export an event list with the given decor placements.
///
/// The production pipeline takes the decor from `PreparedMap`; this driver keeps
/// the same finish step and lets a test supply placements without a baked map.
pub(crate) fn export_events_with_decor(
    input: ExportInputs<'_>,
    decor: &[DecorPlacement],
) -> Result<Manifest, ReplayError> {
    let ExportInputs {
        events,
        header,
        output,
        input_bytes,
        terrain,
    } = input;
    let decoder = Decoder::new(header.clone(), None)?;
    let mut sink = ExportSink::new(header.duration_ms);
    let mut normalizer = Normalizer::new(header);
    let mut players = PlayerCatalog::new(recorder_from_client(header.local_client_id));
    let mut assets = RequiredAssets::default();
    let (batch_tx, batch_rx) = sync_channel(WRITER_LANE_DEPTH);
    std::thread::scope(|scope| -> Result<Manifest, ReplayError> {
        let archive = scope.spawn(move || run_archive(batch_rx));
        let reduced = feed(
            &mut sink,
            &mut normalizer,
            &mut players,
            &mut assets,
            events,
            header.duration_ms,
            &batch_tx,
        );
        if let Err(error) = reduced {
            // Close the lane, then join the archive thread so it does not block
            // on the still-open sender and its panic cannot hide the error.
            drop(batch_tx);
            let _ = archive.join();
            return Err(error);
        }
        let prepared = terrain.map(|terrain| {
            Arc::new(PreparedMap {
                terrain: Arc::new(terrain.clone()),
                decor: Arc::from(decor),
            })
        });
        let (terrain_tx, terrain_rx) = sync_channel(1);
        terrain_tx
            .send(Ok(prepared))
            .expect("terrain receiver is local");
        let reduction = NormalizedReduction {
            normalizer,
            players,
            assets,
            batches: batch_tx,
        };
        finish_export(
            reduction,
            &decoder,
            FinishInputs {
                header,
                input_bytes,
                output,
                terrain: PendingTerrain { recv: terrain_rx },
            },
            archive,
        )
    })
}

/// Feed the given events through the production sink and archive lane.
fn feed(
    sink: &mut ExportSink,
    normalizer: &mut Normalizer,
    players: &mut PlayerCatalog,
    assets: &mut RequiredAssets,
    events: Vec<Event>,
    duration_ms: u64,
    batches: &SyncSender<WriterMessage>,
) -> Result<(), ReplayError> {
    for event in events {
        sink.before_event(normalizer.world(), &event)?;
        normalizer.world_mut().apply(&event, duration_ms)?;
        players.observe(&event)?;
        observe_assets(assets, normalizer.world(), &event);
        sink.event(event);
        send_batches(sink, batches)?;
    }
    sink.flush_to_end(normalizer.world());
    send_batches(sink, batches)
}

/// Decode the conformance fixture event list.
///
/// The fixture is hand-made and is not writer output: its producer version,
/// chunking, and required-asset list are fixed test values.
pub(crate) fn fixture_events() -> Vec<Event> {
    let text = include_str!("../../../tests/fixtures/conformance.json");
    let value: serde_json::Value = serde_json::from_str(text).expect("fixture parses");
    serde_json::from_value(value["events"].clone()).expect("fixture events decode")
}

/// Create a temporary directory plus the archive path inside it.
///
/// Keep the returned guard alive for the test body; dropping it removes the
/// directory and the archive.
pub(crate) fn temp_output() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::TempDir::new().expect("temporary directory");
    let output = dir.path().join("out.rustreplay");
    (dir, output)
}

/// Append one PNG chunk with its length and CRC.
fn png_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&u32::try_from(data.len()).expect("chunk fits").to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let mut crc = crc32fast::Hasher::new();
    crc.update(&kind);
    crc.update(data);
    out.extend_from_slice(&crc.finalize().to_be_bytes());
}

/// Build a complete black 8-bit RGB PNG with the given pixel size.
pub(crate) fn synthetic_png(width: u32, height: u32) -> Vec<u8> {
    use std::io::Write;
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    png_chunk(&mut out, *b"IHDR", &ihdr);
    let row = 1 + 3 * usize::try_from(width).expect("width fits");
    let rows = usize::try_from(height).expect("height fits");
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(&vec![0_u8; row * rows])
        .expect("pixels compress");
    png_chunk(
        &mut out,
        *b"IDAT",
        &encoder.finish().expect("zlib finishes"),
    );
    png_chunk(&mut out, *b"IEND", &[]);
    out
}

/// Build terrain with two height samples and a stored surface PNG.
pub(crate) fn synthetic_terrain() -> Terrain {
    use crate::contract::{F64InF32Range, GridOrder, HeightEncoding, TerrainMetadata};

    Terrain {
        metadata: TerrainMetadata {
            version: 1,
            width: 2,
            height: 2,
            origin: [F64InF32Range::ZERO; 3],
            step_x: [F64InF32Range::ZERO; 3],
            step_z: [F64InF32Range::ZERO; 3],
            height_encoding: HeightEncoding::Float32LeMetres,
            height_order: GridOrder::RowZColumnX,
            surface_width: 1,
            surface_height: 1,
            surface_order: GridOrder::RowZColumnX,
        },
        heights: vec![0; 4 * 4],
        surface: synthetic_png(1, 1),
        surface_size: (1, 1),
        warnings: vec!["synthetic bake warning".to_owned()],
    }
}
