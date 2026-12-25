use super::*;
use crate::terrain::map_file::decode_map;
use crate::terrain::test_helpers::*;

/// One encoded placement at `x` with a rotation and unit scale.
fn placement(id: u32, x: f32) -> Vec<u8> {
    let axis = |field: u8, value: f32| {
        let mut out = vec![field * 8 + 5];
        out.extend(value.to_le_bytes());
        out
    };
    let mut id_field = vec![0x10];
    id_field.extend(encode_varint(u64::from(id)));
    blob(
        3,
        &[
            blob(1, b"Decor"),
            id_field,
            blob(3, &[axis(1, x), axis(3, -4.5)].concat()),
            blob(4, &axis(2, 90.0)),
            blob(5, &[axis(1, 1.0), axis(2, 1.0), axis(3, 1.0)].concat()),
        ]
        .concat(),
    )
}

fn identity(body: &[u8], compressed: bool) -> MapIdentity {
    let (_file, path) = temp_map(&map_bytes(body, compressed));
    read_map_identity(&path).expect("identity")
}

#[test]
fn checksum_covers_the_id_and_three_high_bytes_of_every_component() {
    let body = [world(1000), placement(7, 1.5)].concat();
    let mut expected = Md5::new();
    expected.update(&7_u32.to_le_bytes());
    for value in [1.5_f32, 0.0, -4.5, 0.0, 90.0, 0.0, 1.0, 1.0, 1.0] {
        expected.update(&value.to_le_bytes()[1..]);
    }
    let found = identity(&body, true);
    assert_eq!(found.world_size, 1000);
    assert_eq!(found.placements, 1);
    assert_eq!(found.checksum, expected.finish_hex());
    assert_eq!(found, identity(&body, false), "stored blocks read the same");
}

#[test]
fn checksum_ignores_the_low_float_byte_and_sees_real_changes() {
    let base = identity(&[world(1000), placement(7, 1.5)].concat(), true);
    let nudged = f32::from_bits(1.5_f32.to_bits() + 1);
    let same = identity(&[world(1000), placement(7, nudged)].concat(), true);
    assert_eq!(base.checksum, same.checksum);
    let moved = identity(&[world(1000), placement(7, 1.6)].concat(), true);
    assert_ne!(base.checksum, moved.checksum);
    let other = identity(&[world(1000), placement(8, 1.5)].concat(), true);
    assert_ne!(base.checksum, other.checksum);
}

#[test]
fn placements_that_cross_blocks_match_the_full_decoder() {
    let body: Vec<u8> = std::iter::once(world(1000))
        .chain((0..40_u8).map(|index| placement(u32::from(index) + 1, f32::from(index))))
        .flatten()
        .collect();
    let mut file = map_bytes(&body[..1], false);
    for (index, chunk) in body[1..].chunks(37).enumerate() {
        let block = map_bytes(chunk, index % 2 == 0);
        file.extend_from_slice(&block[FILE_HEADER_LEN..]);
    }
    let (_file, path) = temp_map(&file);
    let found = read_map_identity(&path).expect("identity");
    let mut expected = Md5::new();
    let decoded = decode_map(&path).expect("decode");
    for placement in &decoded.placements {
        add_placement(&mut expected, placement);
    }
    assert_eq!(found.placements, 40);
    assert_eq!(found.checksum, expected.finish_hex());
}

#[test]
fn a_map_without_objects_never_matches() {
    let found = identity(&world(1000), true);
    assert_eq!(found.placements, 0);
    assert!(!found.matches_checksum(&found.checksum.clone()));
    let found = identity(&[world(1000), placement(7, 1.5)].concat(), true);
    assert!(found.matches_checksum(&found.checksum.to_uppercase()));
    assert!(!found.matches_checksum(""));
}

#[test]
fn damaged_files_are_rejected() {
    let good = map_bytes(&[world(1000), placement(7, 1.5)].concat(), true);
    for (name, bytes) in [
        ("empty", Vec::new()),
        ("truncated", good[..good.len() - 3].to_vec()),
        ("version", [vec![9], good[1..].to_vec()].concat()),
        ("no size", map_bytes(&placement(7, 1.5), true)),
        ("open field", map_bytes(&[0x12, 0x7f], false)),
    ] {
        let (_file, path) = temp_map(&bytes);
        assert!(read_map_identity(&path).is_err(), "{name}");
    }
}
