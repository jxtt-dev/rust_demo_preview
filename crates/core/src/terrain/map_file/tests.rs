use super::*;
use crate::terrain::test_helpers::*;
use crate::wire::encode_varint;

#[test]
fn decode_raw_and_compressed() {
    for compressed in [false, true] {
        let (_guard, path) = temp_map(&map_bytes(&world(1000), compressed));
        let data = decode_map(&path).expect("decode");
        assert_eq!(data.size, 1000);
        assert_eq!(data.layers.get("height").map(<[u8]>::len), Some(8));
        assert_eq!(data.placements.len(), 0);
    }
}

#[test]
fn layers_skip_unknown_names_and_accept_data_before_the_name() {
    let height: Vec<u8> = [0i16, 1, 2, 3]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let alpha = vec![7_u8; 4];
    let mut out = vec![0x08];
    out.extend(encode_varint(1000));
    out.extend(blob(2, &[blob(1, b"height"), blob(2, &height)].concat()));
    // An unknown layer with data is skipped.
    out.extend(blob(
        2,
        &[blob(1, b"mystery"), blob(2, &[9, 9, 9, 9])].concat(),
    ));
    // An unknown layer without data is also skipped.
    out.extend(blob(2, &blob(1, b"other")));
    // A known layer that writes data before its name is copied at the end.
    out.extend(blob(2, &[blob(2, &alpha), blob(1, b"alpha")].concat()));
    let (_guard, path) = temp_map(&map_bytes(&out, false));
    let data = decode_map(&path).expect("decode");
    assert_eq!(data.layers.get("height"), Some(height.as_slice()));
    assert_eq!(data.layers.get("alpha"), Some(alpha.as_slice()));
    assert!(data.layers.get("mystery").is_none());
}

/// Map file bytes with a valid header around a raw block body.
fn map_file_with_body(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&MAP_VERSION.to_le_bytes());
    out.extend_from_slice(&MAP_SEED.to_le_bytes());
    out.extend_from_slice(body);
    out
}

/// One block record: flags, original length, optional compressed length, payload.
fn lz4_block(flags: u64, original: u64, compressed: Option<u64>, payload: &[u8]) -> Vec<u8> {
    let mut out = encode_varint(flags);
    out.extend(encode_varint(original));
    if let Some(compressed) = compressed {
        out.extend(encode_varint(compressed));
    }
    out.extend_from_slice(payload);
    out
}

#[test]
fn lz4_blocks_reject_bad_sizes_and_payloads() {
    let reject = |body: Vec<u8>| {
        let (_guard, path) = temp_map(&map_file_with_body(&body));
        decode_map(&path).expect_err("bad block fails")
    };
    assert!(matches!(
        reject(lz4_block(0, 0, None, &[])),
        MapError::Format("empty LZ4 block")
    ));
    assert!(matches!(
        reject(lz4_block(1, 1, Some(0), &[])),
        MapError::Format("empty LZ4 block")
    ));
    let limit = MAX_MAP_BLOCK_BYTES as u64;
    assert!(matches!(
        reject(lz4_block(1, limit + 1, Some(1), &[0])),
        MapError::Limit {
            what: "LZ4 block size",
            value,
            limit: reported,
        } if value == limit + 1 && reported == limit
    ));
    assert!(matches!(
        reject(lz4_block(1, 1, Some(limit + 1), &[])),
        MapError::Limit {
            what: "LZ4 block size",
            ..
        }
    ));
    assert!(matches!(
        reject(lz4_block(1, 8, Some(3), &[0xff, 0xff, 0xff])),
        MapError::Lz4(_)
    ));
    let packed = lz4::block::compress(b"abcd", None, false).expect("compress");
    assert!(matches!(
        reject(lz4_block(1, 5, Some(packed.len() as u64), &packed)),
        MapError::Lz4(_)
    ));
}

#[test]
fn a_stored_block_with_the_unrecorded_flag_bit_decodes() {
    // Bit 1 has no recorded meaning; a block without bit 0 is stored bytes.
    let body = world(1000);
    let (_guard, path) = temp_map(&map_file_with_body(&lz4_block(
        2,
        body.len() as u64,
        None,
        &body,
    )));
    let data = decode_map(&path).expect("stored block decodes");
    assert_eq!(data.size, 1000);
}

#[test]
fn version_guard_and_truncated() {
    let mut bad = map_bytes(&world(1000), false);
    bad[0] = 99;
    let (_guard, path) = temp_map(&bad);
    assert!(matches!(
        decode_map(&path).expect_err("version 99 fails"),
        MapError::Version {
            found: 99,
            expected: MAP_VERSION
        }
    ));
    let (_guard2, path2) = temp_map(&[0u8; 4]);
    assert!(matches!(
        decode_map(&path2).expect_err("short file fails"),
        MapError::Format("map file is shorter than its header")
    ));
}

#[test]
fn typed_causes_keep_sources() {
    use std::error::Error as _;
    let wire = WireError {
        reason: "reason".to_owned(),
        offset: 1,
        raw_type: None,
    };
    let error = MapError::from(wire);
    assert!(error.source().is_some());
    assert!(error.to_string().contains("cannot decode map"));
    let io = std::io::Error::other("boom");
    let error = MapError::from(io);
    assert!(error.source().is_some());
    assert_eq!(error.to_string(), "i/o error");
    let missing = std::path::Path::new("missing-map-file.map");
    let error = decode_map(missing).expect_err("missing map fails");
    assert!(matches!(error, MapError::Io(_)));
    assert!(error.source().is_some());
    assert!(
        error
            .source()
            .is_some_and(|source| source.to_string().contains("missing-map-file.map")),
        "the failing path is named once in the source: {error}"
    );
    let (_guard, path) = temp_map(&map_bytes(&[0x08, 0x01, 0x12, 0x7f], false));
    let error = decode_map(&path).expect_err("bad protobuf fails");
    assert!(matches!(error, MapError::Wire(_)));
    assert!(error.source().is_some());
    assert!(error.to_string().contains("cannot decode map"));
}

fn placement_entry(
    prefab_id: u32,
    position: &[(u32, f32)],
    rotation: Option<&[(u32, f32)]>,
    scale: &[(u32, f32)],
) -> Vec<u8> {
    fn vec3(fields: &[(u32, f32)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (field, value) in fields {
            out.extend(encode_varint(u64::from(*field) * 8 + 5));
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }
    let mut out = Vec::new();
    out.extend(blob(1, b"Decor"));
    out.extend(encode_varint(2 * 8));
    out.extend(encode_varint(u64::from(prefab_id)));
    out.extend(blob(3, &vec3(position)));
    if let Some(rotation) = rotation {
        out.extend(blob(4, &vec3(rotation)));
    }
    out.extend(blob(5, &vec3(scale)));
    out
}

fn world_with_placements(entries: &[Vec<u8>], size: u32) -> Vec<u8> {
    let height: Vec<u8> = [0i16, 1, 2, 3]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let mut out = vec![0x08];
    out.extend(encode_varint(u64::from(size)));
    out.extend(blob(2, &[blob(1, b"height"), blob(2, &height)].concat()));
    for entry in entries {
        out.extend(blob(3, entry));
    }
    out
}

#[test]
fn placements_full_partial_and_unrotated_decode() {
    let full = placement_entry(
        84_019_840,
        &[(1, 1.5), (2, 2.5), (3, 3.5)],
        Some(&[(1, 10.0), (2, 200.0), (3, 30.0)]),
        &[(1, 1.0), (2, 2.0), (3, 3.0)],
    );
    let bare = placement_entry(
        12345,
        &[(1, 0.0), (2, 0.0), (3, 0.0)],
        None,
        &[(1, 1.0), (2, 1.0), (3, 1.0)],
    );
    let partial = placement_entry(
        84_019_840,
        &[(1, 4.0), (3, 6.0)],
        None,
        &[(1, 1.0), (2, 1.0), (3, 1.0)],
    );
    let body = world_with_placements(&[full, bare, partial], 4500);
    let (_guard, path) = temp_map(&map_bytes(&body, false));
    let data = decode_map(&path).expect("decode");
    assert_eq!(data.size, 4500);
    assert_eq!(data.placements.len(), 3);
    assert_eq!(data.placements[0].prefab_id, 84_019_840);
    assert_eq!(data.placements[0].position.map(F32::get), [1.5, 2.5, 3.5]);
    assert_eq!(
        data.placements[0].rotation.map(F32::get),
        [10.0, 200.0, 30.0]
    );
    assert_eq!(data.placements[1].rotation.map(F32::get), [0.0, 0.0, 0.0]);
    assert_eq!(data.placements[2].position[0].get(), 4.0);
    assert_eq!(data.placements[2].position[1].get(), 0.0);
    assert_eq!(data.placements[2].position[2].get(), 6.0);
}

#[test]
fn a_missing_scale_axis_is_zero() {
    // Training and arena maps hold flat objects with a zero scale axis, and the
    // game's serializer leaves a zero axis out.
    let flat = placement_entry(84_019_840, &[(1, 1.0)], None, &[(1, 2.0), (3, 4.0)]);
    let body = world_with_placements(&[flat], 1000);
    let (_guard, path) = temp_map(&map_bytes(&body, false));
    let data = decode_map(&path).expect("a flat object decodes");
    assert_eq!(data.placements[0].scale.map(F32::get), [2.0, 0.0, 4.0]);
}

#[test]
fn version_9_has_no_creation_time() {
    let current = map_bytes(&world(1000), true);
    let mut old = MAP_VERSION_NO_TIME.to_le_bytes().to_vec();
    old.extend_from_slice(&current[FILE_HEADER_LEN..]);
    let (_guard, path) = temp_map(&old);
    let data = decode_map(&path).expect("version 9 decodes");
    assert_eq!(data.size, 1000);
    let identity = crate::terrain::read_map_identity(&path).expect("version 9 identity");
    assert_eq!(identity.world_size, 1000);
}

#[test]
fn placement_nonfinite_component_fails() {
    let mut bad = placement_entry(
        84_019_840,
        &[(1, 1.0), (2, 2.0), (3, 3.0)],
        None,
        &[(1, 1.0), (2, 1.0), (3, 1.0)],
    );
    let nan = f32::NAN.to_le_bytes();
    let len = bad.len();
    bad[len - 4..].copy_from_slice(&nan);
    let body = world_with_placements(&[bad], 4500);
    let (_guard, path) = temp_map(&map_bytes(&body, false));
    let error = decode_map(&path).expect_err("NaN component fails");
    assert!(
        matches!(&error, MapError::Wire(wire) if wire.reason == "non-finite floating-point value"),
        "{error}"
    );
}

#[test]
fn placement_duplicate_and_missing_fields_fail() {
    let mut duplicate = placement_entry(
        84_019_840,
        &[(1, 1.0), (2, 2.0), (3, 3.0)],
        None,
        &[(1, 1.0), (2, 1.0), (3, 1.0)],
    );
    duplicate.extend(encode_varint(2 * 8));
    duplicate.extend(encode_varint(84_019_840));
    let body = world_with_placements(&[duplicate], 4500);
    let (_guard, path) = temp_map(&map_bytes(&body, false));
    assert!(matches!(
        decode_map(&path).expect_err("duplicate id fails"),
        MapError::Format("duplicate or mistyped prefab field")
    ));
    let mut incomplete = Vec::new();
    incomplete.extend(blob(1, b"Decor"));
    incomplete.extend(encode_varint(2 * 8));
    incomplete.extend(encode_varint(84_019_840));
    let body = world_with_placements(&[incomplete], 4500);
    let (_guard, path) = temp_map(&map_bytes(&body, false));
    assert!(matches!(
        decode_map(&path).expect_err("missing fields fail"),
        MapError::Format("prefab entry needs a category, id, position, and scale")
    ));
}

#[test]
fn invalid_protobuf_and_duplicate_layers_fail() {
    let placement = placement_entry(
        84_019_840,
        &[(1, 1.0), (2, 2.0), (3, 3.0)],
        None,
        &[(1, 1.0), (2, 1.0), (3, 1.0)],
    );
    let reject_body = |body: &[u8]| {
        let (_guard, path) = temp_map(&map_bytes(body, false));
        decode_map(&path).expect_err("bad body fails")
    };
    assert!(matches!(
        reject_body(&[0x08, 0x01, 0x12, 0x7f]),
        MapError::Wire(_)
    ));
    assert!(matches!(
        reject_body(&[0x08, 0x01, 0x08, 0x01]),
        MapError::Format("duplicate world size field")
    ));
    assert!(matches!(
        reject_body(&blob(3, &placement)),
        MapError::Format("world size field is missing")
    ));
    assert!(matches!(
        reject_body(&[world(1000), world(1000)].concat()),
        MapError::Format("duplicate world size field")
    ));
    // A second height layer after a valid world message is a duplicate layer.
    let mut duplicate = world(1000);
    duplicate.extend(blob(
        2,
        &[blob(1, b"height"), blob(2, &[0, 0, 0, 0])].concat(),
    ));
    assert!(matches!(
        reject_body(&duplicate),
        MapError::Format("duplicate map layer")
    ));
}

#[test]
fn world_size_is_bounded() {
    let body = |size: u64| {
        let mut out = vec![0x08];
        out.extend(encode_varint(size));
        out
    };
    for size in [0_u64, u64::from(MAX_WORLD_SIZE) + 1] {
        let (_guard, path) = temp_map(&map_bytes(&body(size), false));
        assert!(
            matches!(
                decode_map(&path).expect_err("size out of range fails"),
                MapError::WorldSize {
                    max: MAX_WORLD_SIZE,
                    ..
                }
            ),
            "size {size}"
        );
    }
}

#[test]
fn truncated_and_overflowing_stream_fails() {
    use std::io::Write as _;
    let prefix = {
        let mut out = Vec::new();
        out.extend_from_slice(&MAP_VERSION.to_le_bytes());
        out.extend_from_slice(&MAP_SEED.to_le_bytes());
        out
    };
    // A varint that never ends, and a block that declares more bytes than remain.
    for rest in [vec![0x80; 6], b"\0\x20tiny".to_vec()] {
        let mut data = prefix.clone();
        data.extend(rest);
        let mut file = tempfile::NamedTempFile::new().expect("temp");
        file.write_all(&data).expect("write");
        file.flush().expect("flush");
        let error = decode_map(file.path()).expect_err("truncated stream fails");
        assert!(matches!(error, MapError::Wire(_)), "{error}");
    }
    let mut data = prefix;
    data.extend(b"\x04\x01x");
    let mut file = tempfile::NamedTempFile::new().expect("temp");
    file.write_all(&data).expect("write");
    file.flush().expect("flush");
    assert!(matches!(
        decode_map(file.path()).expect_err("unknown flags fail"),
        MapError::Format("unknown LZ4 block flags")
    ));
}
