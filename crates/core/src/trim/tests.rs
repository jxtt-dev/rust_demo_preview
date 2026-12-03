use super::*;
use crate::contract::{F32, PositionSource};
use crate::state::Normalizer;
use crate::test_fixtures::{demo_bytes, frame, header_payload};
use crate::wire::encode_varint;
use std::fs;

/// A demo container with the 10 s header used by the trim tests.
fn demo(records: &[u8]) -> Vec<u8> {
    demo_bytes(Some(header_payload(10_000, b"", 3)), records)
}

fn entities_body(uid: u64) -> Vec<u8> {
    let mut network = vec![0x08];
    network.extend(encode_varint(uid));
    let mut out = 0_u32.to_le_bytes().to_vec();
    out.push(0x0a);
    out.push(u8::try_from(network.len()).expect("network part fits"));
    out.extend(network);
    out
}

/// An entity body with one extra unknown varint field, as a partial delta.
fn entities_delta(uid: u64, marker: u64) -> Vec<u8> {
    let mut out = entities_body(uid);
    out.extend(encode_varint(60 * 8));
    out.extend(encode_varint(marker));
    out
}

/// A length-delimited protobuf field.
fn blob(field: u64, data: &[u8]) -> Vec<u8> {
    let mut out = encode_varint(field * 8 + 2);
    out.extend(encode_varint(
        u64::try_from(data.len()).expect("field fits in u64"),
    ));
    out.extend_from_slice(data);
    out
}

/// An entity delta with a `BaseEntity` rotation and a parent link.
fn entities_with_rotation_and_parent(uid: u64, rotation: [f32; 3], parent: u64) -> Vec<u8> {
    let mut vector = Vec::new();
    for (index, value) in rotation.iter().enumerate() {
        vector.extend(encode_varint((index as u64 + 1) * 8 + 5));
        vector.extend_from_slice(&value.to_le_bytes());
    }
    let mut parent_info = vec![0x08];
    parent_info.extend(encode_varint(parent));
    let mut out = entities_body(uid);
    out.extend(blob(2, &blob(2, &vector)));
    out.extend(blob(10, &parent_info));
    out
}

fn remove_body(uid: u64) -> Vec<u8> {
    let mut out = uid.to_le_bytes().to_vec();
    out.push(0);
    out
}

fn position_body(uid: u64) -> Vec<u8> {
    position_at(uid, 1.0)
}

fn position_at(uid: u64, x: f32) -> Vec<u8> {
    let mut out = uid.to_le_bytes().to_vec();
    for value in [x, 2.0_f32, 3.0, 0.0, 0.0, 0.0, 0.0] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

fn position_with_parent_at(uid: u64, x: f32, parent: u64) -> Vec<u8> {
    let mut out = position_at(uid, x);
    out.extend_from_slice(&parent.to_le_bytes());
    out
}

fn flags_body(uid: u64, flags: u32) -> Vec<u8> {
    let mut out = u32::try_from(uid).expect("uid fits").to_le_bytes().to_vec();
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out
}

fn sync_body(uid: u64, value: f32) -> Vec<u8> {
    let mut out = u32::try_from(uid).expect("uid fits").to_le_bytes().to_vec();
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&2_u32.to_le_bytes());
    out.extend_from_slice(&value.to_le_bytes());
    out
}

/// An `UpdateItemContainer` RPC with one empty container.
fn rpc_body(target: u64) -> Vec<u8> {
    let mut out = target.to_le_bytes().to_vec();
    out.extend_from_slice(&1_571_447_769_u32.to_le_bytes());
    out.extend_from_slice(&[0x08, 0x01]);
    out.extend_from_slice(&[0x12, 0x00]);
    out
}

fn convar_body() -> Vec<u8> {
    vec![1, 0, 0, 0, 1, 0, 0, 0, b'a', 1, 0, 0, 0, b'b']
}

fn dir() -> tempfile::TempDir {
    tempfile::TempDir::new().expect("temp dir")
}

fn write_src(dir: &tempfile::TempDir, name: &str, data: &[u8]) -> PathBuf {
    let src = dir.path().join(name);
    fs::write(&src, data).expect("write");
    src
}

fn records(path: &Path) -> (Vec<(u64, u8, Vec<u8>)>, u64) {
    let mut demo = DemoReader::open(path).expect("open");
    let duration = demo.header().duration_ms;
    let mut out = Vec::new();
    let mut buf = Vec::new();
    while let Some(r) = demo.next_record_into(&mut buf).expect("record") {
        out.push((r.t_ms, r.raw_type, r.body.to_vec()));
    }
    (out, duration)
}

fn request<'a>(
    input: &'a Path,
    output: &'a Path,
    start_ms: i64,
    end_ms: Option<i64>,
    style: TrimStyle,
) -> TrimRequest<'a> {
    TrimRequest {
        input,
        output,
        start_ms,
        end_ms,
        style,
    }
}

#[test]
fn style_names() {
    for style in [TrimStyle::Synthetic, TrimStyle::Simple] {
        assert_eq!(TrimStyle::from_name(style.as_str()), Some(style));
    }
    assert_eq!(TrimStyle::from_name("unknown"), None);
}

#[test]
fn trim_window_checks_the_bounds() {
    assert_eq!(
        trim_window(2000, None, 10_000).expect("tail window"),
        TrimWindow {
            start_ms: 2000,
            end_ms: 10_000
        }
    );
    assert_eq!(
        trim_window(2000, Some(4000), 10_000).expect("closed window"),
        TrimWindow {
            start_ms: 2000,
            end_ms: 4000
        }
    );
    assert!(matches!(
        trim_window(9000, Some(9000), 10_000),
        Err(TrimError::StartBeforeEnd)
    ));
    assert!(matches!(
        trim_window(0, None, 10_000),
        Err(TrimError::NoCut)
    ));
    assert!(matches!(
        trim_window(0, Some(11_000), 10_000),
        Err(TrimError::EndExceedsDuration)
    ));
}

/// Parse header field 11 from a raw payload, as a wire reader would.
fn duration_field(payload: &[u8]) -> u64 {
    let mut reader = crate::wire::WireReader::new(payload);
    while let Some((field, wire)) = reader.read_key().expect("key") {
        if field == 11 {
            return reader.read_int64().expect("duration").cast_unsigned();
        }
        reader.skip(wire).expect("skip");
    }
    panic!("no duration field");
}

#[test]
fn header_duration_patched_at_each_varint_length() {
    for (from, to) in [(10_000_u64, 4_000_u64), (10_000, 100_000), (100_000, 4_000)] {
        let payload = header_payload(from, &[0x62, 0x01, 0x00], 3);
        let patched = patch_header_duration(&payload, to).expect("patch");
        assert_eq!(duration_field(&patched), to);
        let header = crate::demo::parse_header(&patched).expect("patched payload parses");
        assert_eq!(header.duration_ms, to, "the demo reader accepts the patch");
    }
    let mut without_duration = vec![0x08];
    without_duration.extend(encode_varint(3));
    assert!(matches!(
        patch_header_duration(&without_duration, 4_000),
        Err(TrimError::MalformedHeader(_))
    ));
}

#[test]
fn unwritable_output_reports_io_error() {
    let d = dir();
    let src = write_src(&d, "clip.dem", &demo(&frame(1000, 148, &[1, 2, 3, 4])));
    let blocked = d.path().join("blocked");
    fs::write(&blocked, b"x").expect("file");
    let error = trim_demo(
        request(
            &src,
            &blocked.join("out.dem"),
            2000,
            None,
            TrimStyle::Simple,
        ),
        None,
        None,
    )
    .expect_err("output under a file fails");
    assert!(matches!(error, TrimError::Io { .. }), "{error}");
    assert!(std::error::Error::source(&error).is_some());
}

#[test]
fn labels_and_default_naming() {
    assert_eq!(format_seconds_label(2000), "2");
    assert_eq!(format_seconds_label(1500), "1.5");
    let d = dir();
    let src = d.path().join("clip.dem");
    let out = default_trim_output(None, &src, 1000, 5000, TrimStyle::Synthetic);
    assert_eq!(out, d.path().join("clip-trim-1s-5s-synthetic.dem"));
    let sub = d.path().join("out");
    assert_eq!(
        default_trim_output(Some(&sub), &src, 1500, 5000, TrimStyle::Simple),
        sub.join("clip-trim-1.5s-5s-simple.dem")
    );
}

#[test]
fn tail_only() {
    let d = dir();
    let mut recs = frame(1000, 148, &[1, 2, 3, 4]);
    recs.extend(frame(3000, 148, &[1, 2, 3, 4]));
    recs.extend(frame(9000, 148, &[1, 2, 3, 4]));
    let src = write_src(&d, "tail.dem", &demo(&recs));
    let out = d.path().join("tail-out.dem");
    let summary = trim_demo(
        request(&src, &out, 0, Some(4000), TrimStyle::Synthetic),
        None,
        None,
    )
    .expect("trim");
    assert_eq!(
        (summary.start_ms, summary.end_ms, summary.duration_ms),
        (0, 4000, 4000)
    );
    let (rows, duration) = records(&out);
    assert_eq!(duration, 4000);
    assert_eq!(
        rows.iter().map(|r| r.0).collect::<Vec<_>>(),
        vec![1000, 3000]
    );
    assert_eq!(summary.records, 2);
}

#[test]
fn head_only_simple() {
    let d = dir();
    let mut recs = frame(1000, 148, &[1, 2, 3, 4]);
    recs.extend(frame(3000, 148, &[1, 2, 3, 4]));
    recs.extend(frame(9000, 148, &[1, 2, 3, 4]));
    let src = write_src(&d, "head.dem", &demo(&recs));
    let out = d.path().join("head-out.dem");
    let summary = trim_demo(
        request(&src, &out, 2000, None, TrimStyle::Simple),
        None,
        None,
    )
    .expect("trim");
    assert_eq!(summary.duration_ms, 8000);
    let (rows, _) = records(&out);
    assert_eq!(
        rows.iter().map(|r| r.0).collect::<Vec<_>>(),
        vec![1000, 7000]
    );
}

#[test]
fn head_only_synthetic_convar_dump_and_burst() {
    let d = dir();
    let mut recs = frame(500, 165, &convar_body());
    recs.extend(frame(1000, 145, &entities_body(9)));
    recs.extend(frame(1500, 145, &entities_body(7)));
    recs.extend(frame(3000, 148, &[1, 2, 3, 4]));
    recs.extend(frame(9000, 148, &[1, 2, 3, 4]));
    let src = write_src(&d, "syn.dem", &demo(&recs));
    let out = d.path().join("syn-out.dem");
    let summary = trim_demo(
        request(&src, &out, 2000, None, TrimStyle::Synthetic),
        None,
        None,
    )
    .expect("trim");
    let (rows, _) = records(&out);
    let times: Vec<u64> = rows.iter().map(|r| r.0).collect();
    let kinds: Vec<u8> = rows.iter().map(|r| r.1).collect();
    assert_eq!(times[..3].to_vec(), vec![0, 0, 0]);
    assert_eq!(kinds[..3].to_vec(), vec![165, 145, 145]);
    assert_eq!(rows[1].2, entities_body(9));
    assert_eq!(rows[2].2, entities_body(7));
    assert_eq!(times[3..].to_vec(), vec![1000, 7000]);
    assert_eq!(summary.records, 5);
}

#[test]
fn synthetic_baseline_replays_live_entity_state() {
    let d = dir();
    let first = entities_delta(9, 1);
    let second = entities_delta(9, 2);
    let mut recs = frame(100, 145, &first);
    recs.extend(frame(200, 145, &second));
    recs.extend(frame(300, 150, &position_body(9)));
    recs.extend(frame(400, 163, &flags_body(9, 0x20)));
    recs.extend(frame(500, 168, &sync_body(9, 1.5)));
    recs.extend(frame(600, 149, &rpc_body(9)));
    recs.extend(frame(700, 145, &entities_body(7)));
    recs.extend(frame(800, 146, &remove_body(7)));
    recs.extend(frame(900, 165, &convar_body()));
    recs.extend(frame(2000, 148, &[1, 2, 3, 4]));
    recs.extend(frame(9000, 148, &[1, 2, 3, 4]));
    let src = write_src(&d, "state.dem", &demo(&recs));
    let out = d.path().join("state-out.dem");
    trim_demo(
        request(&src, &out, 2000, None, TrimStyle::Synthetic),
        None,
        None,
    )
    .expect("trim");

    let (rows, _) = records(&out);
    let expected = vec![
        (165, convar_body()),
        (145, first),
        (145, second),
        (150, position_body(9)),
        (149, rpc_body(9)),
        (163, flags_body(9, 0x20)),
        (168, sync_body(9, 1.5)),
    ];
    let baseline: Vec<(u8, Vec<u8>)> = rows
        .iter()
        .take(expected.len())
        .map(|row| (row.1, row.2.clone()))
        .collect();
    assert_eq!(
        baseline, expected,
        "baseline keeps the current lifetime of every live entity"
    );
    assert!(
        baseline.iter().all(|(_, body)| *body != entities_body(7)),
        "a removed entity has no baseline packet"
    );
    assert_eq!(
        rows.len(),
        expected.len() + 2,
        "the baseline is followed by the two kept records only"
    );
}

#[test]
fn synthetic_baseline_keeps_only_the_last_absolute_sample_per_network() {
    let d = dir();
    let last8 = position_at(8, 4.0);
    let last9 = position_at(9, 5.0);
    let mut recs = frame(100, 145, &entities_body(8));
    recs.extend(frame(150, 145, &entities_body(9)));
    recs.extend(frame(200, 150, &position_at(8, 1.0)));
    recs.extend(frame(210, 163, &flags_body(8, 0x01)));
    recs.extend(frame(220, 168, &sync_body(8, 1.0)));
    recs.extend(frame(300, 150, &position_at(9, 2.0)));
    recs.extend(frame(310, 163, &flags_body(9, 0x02)));
    recs.extend(frame(320, 168, &sync_body(9, 2.0)));
    recs.extend(frame(400, 150, &last8));
    recs.extend(frame(410, 163, &flags_body(8, 0x04)));
    recs.extend(frame(420, 168, &sync_body(8, 4.0)));
    recs.extend(frame(430, 150, &last9));
    recs.extend(frame(2000, 148, &[1, 2, 3, 4]));
    recs.extend(frame(9000, 148, &[5, 6, 7, 8]));
    let src = write_src(&d, "samples.dem", &demo(&recs));
    let out = d.path().join("samples-out.dem");
    trim_demo(
        request(&src, &out, 2000, None, TrimStyle::Synthetic),
        None,
        None,
    )
    .expect("trim");

    let (rows, _) = records(&out);
    let expected = vec![
        (145, entities_body(8)),
        (145, entities_body(9)),
        (150, last8),
        (150, last9),
        (163, flags_body(8, 0x04)),
        (168, sync_body(8, 4.0)),
        (163, flags_body(9, 0x02)),
        (168, sync_body(9, 2.0)),
    ];
    let baseline: Vec<(u8, Vec<u8>)> = rows
        .iter()
        .take(expected.len())
        .map(|row| (row.1, row.2.clone()))
        .collect();
    assert_eq!(
        baseline, expected,
        "each live network keeps its last position, flags, and sync sample"
    );
}

#[test]
fn synthetic_baseline_drops_a_lifetime_removed_before_the_start() {
    let d = dir();
    let first = entities_delta(7, 1);
    let second = entities_delta(7, 2);
    let first_position = position_at(7, 1.0);
    let second_position = position_at(7, 4.0);
    let mut recs = frame(100, 145, &first);
    recs.extend(frame(200, 150, &first_position));
    recs.extend(frame(300, 146, &remove_body(7)));
    recs.extend(frame(400, 145, &second));
    recs.extend(frame(500, 150, &second_position));
    recs.extend(frame(600, 163, &flags_body(7, 0x08)));
    recs.extend(frame(2000, 148, &[1, 2, 3, 4]));
    let src = write_src(&d, "reuse.dem", &demo(&recs));
    let out = d.path().join("reuse-out.dem");
    let summary = trim_demo(
        request(&src, &out, 1000, None, TrimStyle::Synthetic),
        None,
        None,
    )
    .expect("trim");

    let (rows, _) = records(&out);
    let expected = vec![
        (145, second),
        (150, second_position),
        (163, flags_body(7, 0x08)),
    ];
    let baseline: Vec<(u8, Vec<u8>)> = rows
        .iter()
        .take(expected.len())
        .map(|row| (row.1, row.2.clone()))
        .collect();
    assert_eq!(
        baseline, expected,
        "only the second lifetime of the reused network ID is in the baseline"
    );
    assert!(
        rows.iter()
            .all(|row| row.2 != first && row.2 != first_position),
        "the first lifetime is not replayed"
    );
    assert_eq!(summary.records, 4);
}

#[test]
fn record_at_start_is_kept_not_part_of_the_baseline() {
    let d = dir();
    let mut recs = frame(1000, 145, &entities_body(9));
    recs.extend(frame(2000, 148, &[1, 2, 3, 4]));
    recs.extend(frame(2500, 148, &[5, 6, 7, 8]));
    let src = write_src(&d, "start.dem", &demo(&recs));
    let out = d.path().join("start-out.dem");
    let summary = trim_demo(
        request(&src, &out, 2000, None, TrimStyle::Synthetic),
        None,
        None,
    )
    .expect("trim");

    assert_eq!(summary.records, 3);
    let (rows, _) = records(&out);
    assert_eq!(
        rows.iter().map(|row| (row.0, row.1)).collect::<Vec<_>>(),
        vec![(0, 145), (0, 148), (500, 148)],
        "the baseline comes first, then the record exactly at start"
    );
    assert_eq!(rows[0].2, entities_body(9));
    assert_eq!(rows[1].2, vec![1, 2, 3, 4]);
    assert_eq!(rows[2].2, vec![5, 6, 7, 8]);
}

#[test]
fn synthetic_baseline_has_no_packet_for_an_entity_removed_before_the_start() {
    let d = dir();
    let mut recs = frame(100, 145, &entities_body(7));
    recs.extend(frame(200, 150, &position_body(7)));
    recs.extend(frame(300, 146, &remove_body(7)));
    recs.extend(frame(2000, 148, &[1, 2, 3, 4]));
    recs.extend(frame(4000, 148, &[5, 6, 7, 8]));
    let src = write_src(&d, "removed.dem", &demo(&recs));
    let out = d.path().join("removed-out.dem");
    let mut logs: Vec<String> = Vec::new();
    let mut log = |line: &str| logs.push(line.to_owned());
    let summary = trim_demo(
        request(&src, &out, 2500, None, TrimStyle::Synthetic),
        None,
        Some(&mut log),
    )
    .expect("trim");
    assert_eq!(summary.records, 1);
    let (rows, _) = records(&out);
    assert_eq!(rows.len(), 1, "no baseline packet for the removed entity");
    assert_eq!(rows[0].0, 1500, "the baseline burst is empty");
    assert!(
        logs.iter()
            .any(|line| line == "baseline 0 convar dump(s), 0 burst packet(s), 0 bytes"),
        "baseline counts reported, got {logs:?}"
    );
}

#[test]
fn trimmed_synthetic_output_rebuilds_the_live_world() {
    let d = dir();
    let mut recs = frame(100, 145, &entities_delta(9, 1));
    recs.extend(frame(200, 150, &position_body(9)));
    recs.extend(frame(210, 163, &flags_body(9, 0x20)));
    recs.extend(frame(220, 168, &sync_body(9, 1.5)));
    recs.extend(frame(300, 145, &entities_body(7)));
    recs.extend(frame(400, 150, &position_body(7)));
    recs.extend(frame(500, 146, &remove_body(7)));
    recs.extend(frame(2000, 148, &[1, 2, 3, 4]));
    let src = write_src(&d, "round-trip.dem", &demo(&recs));
    let out = d.path().join("round-trip-out.dem");
    trim_demo(
        request(&src, &out, 1000, None, TrimStyle::Synthetic),
        None,
        None,
    )
    .expect("trim");

    assert_eq!(
        live_networks_at_zero(&out),
        vec![9],
        "the baseline decodes and normalizes into the live world at t = 0"
    );
    assert!(
        !live_networks_at_zero(&out).contains(&7),
        "the removed entity is absent from the rebuilt world"
    );
}

#[test]
fn synthetic_baseline_keeps_the_later_delta_rotation_and_parent() {
    let d = dir();
    let later_rotation = [40.0, 50.0, 60.0];
    let mut recs = frame(100, 145, &entities_body(9));
    recs.extend(frame(200, 150, &position_with_parent_at(9, 4.0, 8)));
    recs.extend(frame(
        300,
        145,
        &entities_with_rotation_and_parent(9, later_rotation, 7),
    ));
    recs.extend(frame(2000, 148, &[1, 2, 3, 4]));
    let src = write_src(&d, "order.dem", &demo(&recs));
    let out = d.path().join("order-out.dem");
    trim_demo(
        request(&src, &out, 1000, None, TrimStyle::Synthetic),
        None,
        None,
    )
    .expect("trim");

    let (rows, _) = records(&out);
    assert_eq!(
        rows.iter().map(|row| row.1).take(3).collect::<Vec<_>>(),
        vec![145, 150, 145],
        "the last position is replayed at its recorded point in the delta chain"
    );

    let normalizer = normalizer_at_zero(&out);
    let world = normalizer.world();
    let key = *world.networks().get(&9).expect("network is live");
    let components = world.entities().get(&key).expect("entity exists");
    let transform = components.transform.as_ref().expect("transform");
    assert_eq!(
        transform
            .position
            .0
            .map(|values| values.map(|value| value.map(F32::get))),
        Some([Some(4.0), Some(2.0), Some(3.0)]),
        "the position sample keeps the position"
    );
    assert_eq!(
        transform.position_source.0,
        Some(PositionSource::EntityPosition)
    );
    assert_eq!(
        transform
            .rotation
            .0
            .map(|values| values.map(|value| value.map(F32::get))),
        Some(later_rotation.map(Some)),
        "the later delta wins the rotation"
    );
    let parent = components.parent.as_ref().expect("parent");
    assert_eq!(
        parent.network_id.0.map(|id| id.0),
        Some(7),
        "the later delta wins the parent"
    );
}

#[test]
fn trim_and_export_agree_on_the_live_entities_at_the_start() {
    let d = dir();
    let mut recs = frame(50, 145, &entities_body(8));
    recs.extend(frame(100, 145, &entities_delta(9, 1)));
    recs.extend(frame(200, 150, &position_body(9)));
    recs.extend(frame(
        300,
        145,
        &entities_with_rotation_and_parent(9, [10.0, 20.0, 30.0], 8),
    ));
    recs.extend(frame(400, 145, &entities_body(7)));
    recs.extend(frame(500, 150, &position_body(7)));
    recs.extend(frame(600, 146, &remove_body(7)));
    recs.extend(frame(2000, 148, &[1, 2, 3, 4]));
    let src = write_src(&d, "agree.dem", &demo(&recs));

    let original_archive = d.path().join("original.rustreplay");
    crate::replay::export_demo_to_replay(&src, &original_archive, |_header| Ok(None), None, None)
        .expect("export the original demo");

    let out = d.path().join("agree-out.dem");
    trim_demo(
        request(&src, &out, 1000, None, TrimStyle::Synthetic),
        None,
        None,
    )
    .expect("trim");
    let trimmed_archive = d.path().join("trimmed.rustreplay");
    crate::replay::export_demo_to_replay(&out, &trimmed_archive, |_header| Ok(None), None, None)
        .expect("export the trimmed demo");

    let exported = snapshot_state(&original_archive, 1000);
    assert_eq!(
        exported.iter().map(|row| row.0).collect::<Vec<_>>(),
        vec![8, 9],
        "the export path sees the live entities"
    );
    assert_eq!(
        snapshot_state(&trimmed_archive, 0),
        exported,
        "the trim baseline and the export path agree on the transform and parent at the start"
    );
}

/// Normalized world after the records at `t = 0` of a demo.
fn normalizer_at_zero(path: &Path) -> Normalizer {
    let mut demo = DemoReader::open(path).expect("open trimmed demo");
    let header = demo.header().clone();
    let mut decoder = crate::decode::Decoder::new(header.clone(), None).expect("decoder");
    let mut normalizer = Normalizer::new(&header);
    let mut sink = crate::state::DiscardSink;
    let mut body = Vec::new();
    while let Some(record) = demo.next_record_into(&mut body).expect("record") {
        if record.t_ms > 0 {
            break;
        }
        for observation in decoder.decode_record(&record).expect("decode") {
            normalizer
                .observe(observation, &mut sink)
                .expect("normalize");
        }
    }
    normalizer
}

/// Live networks after the records at `t = 0` of a demo.
fn live_networks_at_zero(path: &Path) -> Vec<u64> {
    let normalizer = normalizer_at_zero(path);
    let mut networks: Vec<u64> = normalizer.world().networks().keys().copied().collect();
    networks.sort_unstable();
    networks
}

/// Network, transform, and parent of every live entity in the archive snapshot
/// at `t_ms`.
fn snapshot_state(
    archive_path: &Path,
    t_ms: u64,
) -> Vec<(u64, serde_json::Value, serde_json::Value)> {
    let archive = crate::replay::ReplayArchive::open(archive_path).expect("archive opens");
    let snapshot = archive.snapshot(t_ms).expect("snapshot");
    let value = serde_json::to_value(snapshot).expect("snapshot serializes");
    let mut rows: Vec<(u64, serde_json::Value, serde_json::Value)> = value["entities"]
        .as_array()
        .expect("entities array")
        .iter()
        .map(|row| {
            let network = row["entity"]
                .as_str()
                .expect("entity key")
                .split(':')
                .next()
                .expect("network part")
                .parse()
                .expect("network id");
            (
                network,
                row["components"]["transform"].clone(),
                row["components"]["parent"].clone(),
            )
        })
        .collect();
    rows.sort_by_key(|row| row.0);
    rows
}

#[test]
fn simple_baseline_ignores_pre_window_state_packets() {
    let d = dir();
    // An entity body without a network ID fails to decode.
    let mut recs = frame(300, 165, &convar_body());
    recs.extend(frame(500, 145, &[0, 0, 0, 0]));
    recs.extend(frame(2000, 148, &[1, 2, 3, 4]));
    let src = write_src(&d, "broken.dem", &demo(&recs));
    let out = d.path().join("broken-out.dem");
    assert!(matches!(
        trim_demo(
            request(&src, &out, 2000, None, TrimStyle::Synthetic),
            None,
            None,
        ),
        Err(TrimError::Decode(_))
    ));
    let simple_out = d.path().join("simple-out.dem");
    let summary = trim_demo(
        request(&src, &simple_out, 2000, None, TrimStyle::Simple),
        None,
        None,
    )
    .expect("a simple trim does not decode pre-window state");
    assert_eq!(summary.records, 2);
    let (rows, _) = records(&simple_out);
    let baseline: Vec<(u8, Vec<u8>)> = rows.iter().map(|row| (row.1, row.2.clone())).collect();
    assert_eq!(
        baseline,
        vec![(165, convar_body()), (148, vec![1, 2, 3, 4])],
        "a simple baseline holds the convar dump and no pre-window state"
    );
}

#[test]
fn end_bound_is_inclusive() {
    let d = dir();
    let mut recs = frame(1000, 148, &[1, 2, 3, 4]);
    recs.extend(frame(4000, 148, &[5, 6, 7, 8]));
    recs.extend(frame(4001, 148, &[9, 10, 11, 12]));
    recs.extend(frame(9000, 148, &[13, 14, 15, 16]));
    let src = write_src(&d, "end.dem", &demo(&recs));
    let out = d.path().join("end-out.dem");
    let summary = trim_demo(
        request(&src, &out, 2000, Some(4000), TrimStyle::Simple),
        None,
        None,
    )
    .expect("trim");
    assert_eq!(summary.duration_ms, 2000);
    let (rows, duration) = records(&out);
    assert_eq!(duration, 2000);
    assert_eq!(
        rows.iter().map(|r| r.0).collect::<Vec<_>>(),
        vec![2000],
        "the record at end_ms is kept and the next one is not"
    );
}

#[test]
fn combined_start_end() {
    let d = dir();
    let mut recs = frame(1000, 148, &[1, 2, 3, 4]);
    recs.extend(frame(3000, 148, &[1, 2, 3, 4]));
    recs.extend(frame(5000, 148, &[1, 2, 3, 4]));
    recs.extend(frame(9000, 148, &[1, 2, 3, 4]));
    let src = write_src(&d, "both.dem", &demo(&recs));
    let out = d.path().join("both-out.dem");
    let summary = trim_demo(
        request(&src, &out, 2000, Some(6000), TrimStyle::Simple),
        None,
        None,
    )
    .expect("trim");
    let (rows, duration) = records(&out);
    assert_eq!(duration, 4000);
    assert_eq!(
        rows.iter().map(|r| r.0).collect::<Vec<_>>(),
        vec![1000, 3000]
    );
    assert_eq!(summary.records, 2);
}

#[cfg(windows)]
#[test]
fn same_file_with_other_case_is_rejected() {
    let d = dir();
    let src = write_src(&d, "clip.dem", &demo(&frame(1000, 148, &[1, 2, 3, 4])));
    let upper = d.path().join("CLIP.dem");
    assert!(matches!(
        trim_demo(
            request(&src, &upper, 2000, None, TrimStyle::Simple),
            None,
            None,
        ),
        Err(TrimError::SameFile)
    ));
    assert_eq!(records(&src).1, 10_000, "input untouched");
}

#[test]
fn rejects_invalid() {
    let d = dir();
    let src = write_src(&d, "bad-in.dem", &demo(&frame(1000, 148, &[1, 2, 3, 4])));
    let out = d.path().join("bad.dem");
    let trim = |start, end, output: &Path| {
        trim_demo(
            request(&src, output, start, end, TrimStyle::Simple),
            None,
            None,
        )
    };
    assert!(matches!(trim(0, None, &out), Err(TrimError::NoCut)));
    assert!(matches!(
        trim(9000, Some(9000), &out),
        Err(TrimError::StartBeforeEnd)
    ));
    assert!(matches!(
        trim(11000, None, &out),
        Err(TrimError::StartAfterRecording)
    ));
    assert!(matches!(
        trim(0, Some(11000), &out),
        Err(TrimError::EndExceedsDuration)
    ));
    assert!(matches!(trim(-1, None, &out), Err(TrimError::BadBounds)));
    assert!(matches!(trim(1000, None, &src), Err(TrimError::SameFile)));
}

#[test]
fn window_after_the_last_record_reports_baseline_counts() {
    let d = dir();
    let mut recs = frame(1000, 148, &[1, 2, 3, 4]);
    recs.extend(frame(9000, 148, &[1, 2, 3, 4]));
    let src = write_src(&d, "late.dem", &demo(&recs));
    let out = d.path().join("late-out.dem");
    let mut logs: Vec<String> = Vec::new();
    let mut log = |msg: &str| {
        logs.push(msg.to_owned());
    };
    let summary = trim_demo(
        request(&src, &out, 9500, None, TrimStyle::Synthetic),
        None,
        Some(&mut log),
    )
    .expect("trim");
    assert_eq!(summary.records, 0);
    let (rows, duration) = records(&out);
    assert!(rows.is_empty(), "the empty window has no records");
    assert_eq!(
        duration, 500,
        "the window keeps the recording tail after start"
    );
    assert!(
        logs.iter()
            .any(|line| line == "baseline 0 convar dump(s), 0 burst packet(s), 0 bytes"),
        "baseline counts reported for a window with no kept record, got {logs:?}"
    );
}

#[test]
fn progress_and_log_called() {
    let d = dir();
    let mut recs = frame(1000, 148, &[1, 2, 3, 4]);
    recs.extend(frame(9000, 148, &[1, 2, 3, 4]));
    let src = write_src(&d, "cli.dem", &demo(&recs));
    let out = d.path().join("cli-out.dem");
    let mut seen = 0_u32;
    let mut logs: Vec<String> = Vec::new();
    let mut progress = |_: f64, _: u64, _: u64| {
        seen += 1;
    };
    let mut log = |msg: &str| {
        logs.push(msg.to_owned());
    };
    let summary = trim_demo(
        request(&src, &out, 1000, None, TrimStyle::Simple),
        Some(&mut progress),
        Some(&mut log),
    )
    .expect("trim");
    assert_eq!(summary.start_ms, 1000);
    assert_eq!(summary.records, 2);
    assert!(seen > 0);
    assert_eq!(logs.len(), 2, "baseline counts and the trim summary");
}

#[test]
fn summary_serializes_to_the_cli_shape() {
    let d = dir();
    let src = write_src(&d, "json.dem", &demo(&frame(1000, 148, &[1, 2, 3, 4])));
    let out = d.path().join("json-out.dem");
    let summary = trim_demo(
        request(&src, &out, 2000, None, TrimStyle::Simple),
        None,
        None,
    )
    .expect("trim");
    let value = serde_json::to_value(&summary).expect("serializes");
    let keys: std::collections::BTreeSet<&str> = value
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "durationMs",
            "endMs",
            "inputDurationMs",
            "output",
            "records",
            "sizeBytes",
            "startMs",
            "style"
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(value["style"], "simple");
}
