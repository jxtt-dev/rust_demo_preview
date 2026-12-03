//! Public API round trip: synthetic demos export, validate, and query.
//!
//! Covers export, validation, players, chat, snapshots, terrain, and progress.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use demo_parser_core::contract::{DecorPlacement, Manifest, TerrainMetadata};
use demo_parser_core::replay::{
    PipelineError, ReplayArchive, ReplayError, export_demo_to_replay, for_each_chat,
    for_each_player, is_replay,
};
use demo_parser_core::terrain::{PreparedMap, Terrain};

/// Encode one unsigned LEB128 varint for the synthetic demos.
fn encode_varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value > 127 {
        out.push(u8::try_from(value & 0x7f).expect("low seven bits fit") | 128);
        value >>= 7;
    }
    out.push(u8::try_from(value).expect("final byte fits"));
    out
}

fn header_payload(duration_ms: u64, level_size: Option<u32>) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(0x08);
    out.extend(encode_varint(3));
    if let Some(size) = level_size {
        out.push(0x20);
        out.extend(encode_varint(u64::from(size)));
    }
    out.push(0x58);
    out.extend(encode_varint(duration_ms));
    out
}

/// Build one demo container with the given header fields and records.
fn demo(records: &[u8], duration_ms: u64, level_size: Option<u32>) -> Vec<u8> {
    let payload = header_payload(duration_ms, level_size);
    let header_len = u32::try_from(payload.len()).expect("header fits in u32");
    let mut out = Vec::new();
    out.extend_from_slice(b"\x10RUST DEMO FORMAT");
    out.extend_from_slice(&header_len.to_le_bytes());
    out.extend_from_slice(&payload);
    out.extend_from_slice(records);
    out.push(0);
    out
}

fn varint_field(field: u32, value: u64) -> Vec<u8> {
    let mut out = encode_varint(u64::from(field) << 3);
    out.extend(encode_varint(value));
    out
}

fn message(field: u32, body: &[u8]) -> Vec<u8> {
    let mut out = encode_varint((u64::from(field) << 3) | 2);
    out.extend(encode_varint(u64::try_from(body.len()).expect("body fits")));
    out.extend_from_slice(body);
    out
}

fn fixed32_field(field: u32, value: f32) -> Vec<u8> {
    let mut out = encode_varint((u64::from(field) << 3) | 5);
    out.extend_from_slice(&value.to_le_bytes());
    out
}

fn frame(t_ms: u64, raw_type: u8, body: &[u8]) -> Vec<u8> {
    let size = u32::try_from(body.len() + 1).expect("body fits");
    let mut out = vec![0];
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&i64::try_from(t_ms).expect("time fits").to_le_bytes());
    out.push(raw_type);
    out.extend_from_slice(body);
    out.push(0);
    out
}

/// One `EntityPosition` body: network ID, position, rotation, and sample time.
fn position_body(uid: u64, position: [f32; 3]) -> Vec<u8> {
    let mut out = uid.to_le_bytes().to_vec();
    for value in [position[0], position[1], position[2], 0.0, 0.0, 0.0, 1.0] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

fn network(uid: u64) -> Vec<u8> {
    [
        varint_field(1, uid),
        varint_field(2, 0),
        varint_field(3, 42),
    ]
    .concat()
}

fn entities_body(uid: u64, extra: &[u8]) -> Vec<u8> {
    let mut out = 0_u32.to_le_bytes().to_vec();
    out.extend(message(1, &network(uid)));
    out.extend_from_slice(extra);
    out
}

fn write_bytes(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("write synthetic file");
    path
}

fn export_without_terrain(demo: &Path, archive: &Path) -> demo_parser_core::replay::ExportSummary {
    export_demo_to_replay(demo, archive, |_header| Ok(None), None, None)
        .expect("export synthetic demo")
}

/// Manifest of an exported archive, as the public JSON document.
fn inspected_manifest(archive: &Path) -> serde_json::Value {
    let archive = ReplayArchive::open(archive).expect("archive opens");
    manifest_json(&archive.inspect().expect("inspect validates"))
}

fn synthetic_dir(prefix: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .expect("create temp dir")
}

/// Assert that the directory holds only the named input file.
fn assert_no_leftovers(dir: &Path, input: &str) {
    let leftovers: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("temp dir reads")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.file_name().is_some_and(|name| name != input))
        .collect();
    assert!(leftovers.is_empty(), "no temp files remain: {leftovers:?}");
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

/// Complete black 8-bit RGB PNG with the given pixel size.
fn synthetic_png(width: u32, height: u32) -> Vec<u8> {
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

/// Synthetic terrain with two height samples and a stored surface PNG.
fn synthetic_map() -> PreparedMap {
    let metadata: TerrainMetadata = serde_json::from_value(serde_json::json!({
        "version": 1,
        "width": 2,
        "height": 2,
        "origin": [0.0, 0.0, 0.0],
        "stepX": [0.0, 0.0, 0.0],
        "stepZ": [0.0, 0.0, 0.0],
        "heightEncoding": "float32-le-metres",
        "heightOrder": "row-z-column-x",
        "surfaceWidth": 1,
        "surfaceHeight": 1,
        "surfaceOrder": "row-z-column-x",
    }))
    .expect("terrain metadata decodes");
    PreparedMap {
        terrain: Arc::new(Terrain {
            metadata,
            heights: vec![0; 16],
            surface: synthetic_png(1, 1),
            surface_size: (1, 1),
            warnings: Vec::new(),
        }),
        decor: Arc::from(Vec::<DecorPlacement>::new()),
    }
}

/// Manifest as the public JSON document.
fn manifest_json(manifest: &Manifest) -> serde_json::Value {
    serde_json::to_value(manifest).expect("manifest serializes")
}

#[test]
fn empty_demo_exports_to_valid_archive() {
    let dir = synthetic_dir("export");
    let demo_path = write_bytes(dir.path(), "empty.dem", &demo(&[], 60_000, None));
    let archive_path = dir.path().join("empty.rustreplay");
    let summary = export_without_terrain(&demo_path, &archive_path);
    assert_eq!(summary.duration_ms, 60_000, "summary keeps demo duration");
    assert_eq!(summary.events, 0, "empty demo has no events");
    let manifest = inspected_manifest(&archive_path);
    assert_eq!(
        manifest["durationMs"],
        serde_json::json!(60_000),
        "manifest keeps demo duration"
    );
    assert_eq!(
        manifest["events"].as_array().map(Vec::len),
        Some(0),
        "empty demo has no events"
    );
    assert!(
        manifest["coverage"]["warnings"]
            .as_array()
            .expect("warnings array")
            .iter()
            .any(|warning| warning
                .as_str()
                .is_some_and(|warning| warning.contains("Terrain is absent"))),
        "archive without terrain warns"
    );
    let archive = ReplayArchive::open(&archive_path).expect("archive opens");
    archive.validate().expect("archive validates");
    let inspected = manifest_json(&archive.inspect().expect("inspect validates"));
    assert_eq!(
        inspected["durationMs"],
        serde_json::json!(60_000),
        "inspected duration matches"
    );
    assert!(
        is_replay(&archive_path).expect("archive path reads"),
        "rustreplay extension counts as replay"
    );
    assert!(
        !is_replay(&demo_path).expect("demo path reads"),
        "dem extension never counts as replay"
    );
}

#[test]
fn empty_archive_queries_return_empty_results() {
    let dir = synthetic_dir("queries");
    let demo_path = write_bytes(dir.path(), "empty.dem", &demo(&[], 60_000, None));
    let archive_path = dir.path().join("empty.rustreplay");
    export_without_terrain(&demo_path, &archive_path);
    let archive = ReplayArchive::open(&archive_path).expect("archive opens");
    assert!(
        archive.players().expect("players read").is_empty(),
        "empty archive has no players"
    );
    assert!(
        archive.chat(None).expect("chat reads").is_empty(),
        "empty archive has no chat"
    );
    assert!(
        archive.events(-1, None).expect("events read").is_empty(),
        "empty timeline has no events"
    );
    let snapshot = archive.snapshot(0).expect("snapshot at zero");
    let value = serde_json::to_value(&snapshot).expect("snapshot serializes");
    assert_eq!(
        value.get("afterSeq").and_then(serde_json::Value::as_i64),
        Some(-1),
        "empty snapshot cursor starts before any event"
    );
    assert_eq!(
        value
            .get("entities")
            .and_then(serde_json::Value::as_array)
            .map(Vec::len),
        Some(0),
        "empty snapshot has no entities"
    );
    let mut streamed_players = 0_usize;
    for_each_player(&archive_path, None, &mut |_entry| {
        streamed_players += 1;
    })
    .expect("stream players");
    assert_eq!(streamed_players, 0, "streamed players stay empty");
    let mut streamed_chat = 0_usize;
    for_each_chat(&archive_path, 0, None, false, &mut |_event| {
        streamed_chat += 1;
    })
    .expect("stream chat");
    assert_eq!(streamed_chat, 0, "streamed chat stays empty");
}

#[test]
fn header_level_size_reaches_the_manifest() {
    let dir = synthetic_dir("level");
    let demo_path = write_bytes(dir.path(), "level.dem", &demo(&[], 60_000, Some(3000)));
    let archive_path = dir.path().join("level.rustreplay");
    export_without_terrain(&demo_path, &archive_path);
    let manifest = inspected_manifest(&archive_path);
    assert_eq!(
        manifest["map"]["sizeMetres"],
        serde_json::json!(3000),
        "map size comes from the header"
    );
}

#[test]
fn omitted_vector_components_and_mount_fields_survive_export() {
    let position = [fixed32_field(1, 1.0), fixed32_field(3, 3.0)].concat();
    let rotation = fixed32_field(2, 90.0);
    let base_entity = [message(1, &position), message(2, &rotation)].concat();
    let player_name = message(1, b"Late Id");
    let unindexed_mount = varint_field(2, 3);
    let indexed_mount = [varint_field(1, 0), varint_field(2, 2)].concat();
    let vehicle = [message(1, &unindexed_mount), message(1, &indexed_mount)].concat();
    let spawn = entities_body(
        1,
        &[
            message(2, &base_entity),
            message(3, &player_name),
            message(29, &vehicle),
        ]
        .concat(),
    );
    let identity = entities_body(
        1,
        &[
            message(
                3,
                &[
                    message(1, b"Late Id"),
                    varint_field(2, 9_007_199_254_741_009),
                ]
                .concat(),
            ),
            message(29, &vehicle),
        ]
        .concat(),
    );
    let target = entities_body(2, &[]);
    let records = [
        frame(0, 145, &spawn),
        frame(1, 145, &identity),
        frame(2, 145, &target),
    ]
    .concat();

    let dir = synthetic_dir("absent");
    let demo_path = write_bytes(dir.path(), "absent.dem", &demo(&records, 1000, None));
    let archive_path = dir.path().join("absent.rustreplay");
    export_without_terrain(&demo_path, &archive_path);

    let archive = ReplayArchive::open(&archive_path).expect("archive opens");
    archive.validate().expect("archive validates");

    let players =
        serde_json::to_value(archive.players().expect("players read")).expect("players serialize");
    let players = players.as_array().expect("players array");
    assert_eq!(players.len(), 1, "only the identified player is cataloged");
    assert_eq!(players[0]["steamId"], serde_json::json!("9007199254741009"));
    let observations = players[0]["observations"]
        .as_array()
        .expect("observations array");
    assert_eq!(observations.len(), 1);
    assert_eq!(
        observations[0]["name"],
        serde_json::json!("Late Id"),
        "the pending name binds to the arriving Steam ID"
    );
    assert_eq!(observations[0]["entity"], serde_json::json!("1:0"));

    let snapshot = archive.snapshot(2).expect("snapshot at the target spawn");
    let value = serde_json::to_value(&snapshot).expect("snapshot serializes");
    let entities = value["entities"].as_array().expect("entities array");
    let entity = entities
        .iter()
        .find(|row| row["entity"] == "1:0")
        .expect("spawned entity");
    assert_eq!(
        entity["components"]["transform"]["position"],
        serde_json::json!([1.0, 0.0, 3.0]),
        "an omitted position component is zero"
    );
    assert_eq!(
        entity["components"]["transform"]["rotation"],
        serde_json::json!([0.0, 90.0, 0.0]),
        "an omitted rotation component is zero"
    );
    assert_eq!(
        entity["components"]["player"]["steamId"],
        serde_json::json!("9007199254741009"),
        "the identity is replaced by the later packet"
    );
    let mounts = entity["components"]["baseVehicle"]["mountPoints"]
        .as_array()
        .expect("mount points");
    assert_eq!(mounts[0]["index"], serde_json::Value::Null);
    assert_eq!(mounts[0]["mountableEntity"], serde_json::Value::Null);
    assert_eq!(mounts[1]["index"], serde_json::json!(0));
    assert_eq!(mounts[1]["mountableEntity"], serde_json::json!("2:0"));
}

#[test]
fn position_sample_round_trips_as_a_transform_patch() {
    let records = [
        frame(0, 145, &entities_body(1, &[])),
        frame(10, 150, &position_body(1, [1.0, 2.0, 3.0])),
    ]
    .concat();
    let dir = synthetic_dir("position");
    let demo_path = write_bytes(dir.path(), "position.dem", &demo(&records, 1000, None));
    let archive_path = dir.path().join("position.rustreplay");
    export_without_terrain(&demo_path, &archive_path);
    let archive = ReplayArchive::open(&archive_path).expect("archive opens");
    archive.validate().expect("archive validates");
    let events = archive.events(-1, None).expect("events read");
    assert_eq!(events.len(), 2, "spawn and transform patch");
    let value = serde_json::to_value(&events[1]).expect("event serializes");
    assert_eq!(value["kind"], "entity.patch");
    assert_eq!(
        value["set"]["transform"]["position"],
        serde_json::json!([1.0, 2.0, 3.0])
    );
    assert_eq!(
        value["set"]["transform"]["positionSource"],
        "entity-position"
    );
}

#[test]
fn terrain_loader_export_writes_the_terrain_entries() {
    let dir = synthetic_dir("terrain");
    let demo_path = write_bytes(dir.path(), "empty.dem", &demo(&[], 60_000, None));
    let archive_path = dir.path().join("terrain.rustreplay");
    let map = Arc::new(synthetic_map());
    export_demo_to_replay(
        &demo_path,
        &archive_path,
        move |_header| Ok(Some(Arc::clone(&map))),
        None,
        None,
    )
    .expect("terrain export works");
    let manifest = inspected_manifest(&archive_path);
    let index = &manifest["terrain"];
    assert_eq!(
        index["metadata"]["path"],
        serde_json::json!("terrain/metadata.json")
    );
    assert_eq!(index["heights"]["bytes"], serde_json::json!(16));
    assert_eq!(
        index["surface"]["bytes"],
        serde_json::json!(synthetic_png(1, 1).len())
    );
    let archive = ReplayArchive::open(&archive_path).expect("archive opens");
    archive.validate().expect("archive validates");
}

#[test]
fn terrain_loader_error_fails_without_output() {
    let dir = synthetic_dir("loader-error");
    let demo_path = write_bytes(dir.path(), "empty.dem", &demo(&[], 60_000, None));
    let archive_path = dir.path().join("failed.rustreplay");
    let result = export_demo_to_replay(
        &demo_path,
        &archive_path,
        |_header| {
            Err(ReplayError::Io {
                path: archive_path.clone(),
                source: std::io::Error::new(std::io::ErrorKind::NotFound, "no map"),
            })
        },
        None,
        None,
    );
    assert!(
        matches!(result, Err(ReplayError::Io { .. })),
        "loader error wins"
    );
    assert!(!archive_path.exists(), "a failed export leaves no archive");
    assert_no_leftovers(dir.path(), "empty.dem");
}

#[test]
fn terrain_loader_panic_is_a_stage_error() {
    let dir = synthetic_dir("loader-panic");
    let demo_path = write_bytes(dir.path(), "empty.dem", &demo(&[], 60_000, None));
    let archive_path = dir.path().join("panicked.rustreplay");
    let result = export_demo_to_replay(
        &demo_path,
        &archive_path,
        |_header| panic!("terrain loader panic"),
        None,
        None,
    );
    assert!(
        matches!(
            result,
            Err(ReplayError::Pipeline(PipelineError::StagePanicked {
                stage: "terrain loader"
            }))
        ),
        "a loader panic becomes a stage error: {result:?}"
    );
    assert!(
        !archive_path.exists(),
        "a panicked export leaves no archive"
    );
    assert_no_leftovers(dir.path(), "empty.dem");
}

#[test]
fn progress_callback_reports_each_wave() {
    let records = frame(0, 145, &entities_body(1, &[]));
    let dir = synthetic_dir("progress");
    let demo_path = write_bytes(dir.path(), "one.dem", &demo(&records, 1000, None));
    let archive_path = dir.path().join("one.rustreplay");
    let reports = std::cell::RefCell::new(Vec::new());
    export_demo_to_replay(
        &demo_path,
        &archive_path,
        |_header| Ok(None),
        None,
        Some(&|progress| reports.borrow_mut().push(progress)),
    )
    .expect("export works");
    let reports = reports.into_inner();
    assert_eq!(reports.len(), 1, "one wave for one record");
    assert_eq!(reports[0].ordinal, 0);
    assert_eq!(reports[0].t_ms, 0);
}

#[test]
fn non_regular_demo_input_is_rejected_before_the_read() {
    let dir = synthetic_dir("directory");
    let archive_path = dir.path().join("directory.rustreplay");
    let result = export_demo_to_replay(dir.path(), &archive_path, |_header| Ok(None), None, None);
    assert!(
        matches!(
            result,
            Err(ReplayError::Demo(
                demo_parser_core::demo::DemoError::NotRegularFile
            ))
        ),
        "a directory is not a demo container: {result:?}"
    );
    assert!(!archive_path.exists(), "a rejected export writes nothing");
}

#[test]
fn same_input_and_output_paths_are_rejected() {
    let dir = synthetic_dir("same");
    let bytes = demo(&[], 60_000, None);
    let demo_path = write_bytes(dir.path(), "same.dem", &bytes);
    let result = export_demo_to_replay(&demo_path, &demo_path, |_header| Ok(None), None, None);
    assert!(
        matches!(result, Err(ReplayError::Io { .. })),
        "the same file is rejected: {result:?}"
    );
    assert_eq!(
        std::fs::read(&demo_path).expect("demo reads"),
        bytes,
        "the rejected export does not change the demo"
    );
}

#[test]
fn truncated_demo_fails_export() {
    let dir = synthetic_dir("truncated");
    let mut bytes = demo(&[], 60_000, None);
    bytes.pop().expect("demo has a final boundary");
    let demo_path = write_bytes(dir.path(), "cut.dem", &bytes);
    let archive_path = dir.path().join("cut.rustreplay");
    assert!(
        matches!(
            export_demo_to_replay(&demo_path, &archive_path, |_header| Ok(None), None, None),
            Err(demo_parser_core::replay::ReplayError::Demo(_))
        ),
        "truncated demo cannot export"
    );
    assert!(
        !archive_path.exists(),
        "a rejected export leaves no archive"
    );
    assert_no_leftovers(dir.path(), "cut.dem");
}
