use super::*;
use crate::terrain::test_helpers::*;
use crate::wire::encode_varint;

fn layers_of(pairs: &[(&'static str, Vec<u8>)]) -> Layers {
    let mut out = Layers::default();
    for (name, data) in pairs {
        assert!(out.insert(name, data.clone()), "{name} inserted once");
    }
    out
}

fn height_bytes(values: &[i16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn topology_bytes(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn water_bytes(values: &[i16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

#[test]
fn prepare_sets_origin_surface_and_png_signature() {
    let (_guard, path) = temp_map(&map_bytes(&world(1000), false));
    let prepared = prepare(&test_header(Some(1000)), &path).expect("bake");
    assert_eq!(
        prepared.terrain.metadata.origin,
        [
            F64InF32Range::new(-500.0).expect("float literal is finite"),
            F64InF32Range::ZERO,
            F64InF32Range::new(-500.0).expect("float literal is finite")
        ]
    );
    assert_eq!(
        prepared.terrain.metadata.surface_width, 2000,
        "a 1000 m world needs 2000 texels at 0.5 m per texel"
    );
    assert_eq!(
        prepared.terrain.surface_size,
        (
            prepared.terrain.metadata.surface_width,
            prepared.terrain.metadata.surface_height
        ),
        "surface size matches the metadata"
    );
    assert_eq!(&prepared.terrain.surface[0..8], b"\x89PNG\r\n\x1a\n");
    assert!(prepared.decor.is_empty());
    assert_eq!(
        prepared.terrain.warnings,
        vec!["The demo has no map checksum, so the map file could not be verified.".to_owned()]
    );
}

#[test]
fn a_map_warns_only_without_a_matching_checksum() {
    let mut body = world(1000);
    body.extend(blob(3, &placed(84_019_840, [1.0, 2.0, 3.0])));
    let (_guard, path) = temp_map(&map_bytes(&body, true));
    let warnings = |checksum: String| {
        let mut header = test_header(Some(1000));
        header.checksum = Some(checksum);
        prepare(&header, &path)
            .expect("bake")
            .terrain
            .warnings
            .clone()
    };
    let right = read_map_identity(&path).expect("identity").checksum;
    assert_eq!(warnings(right).len(), 0);
    let wrong = warnings("0".repeat(32));
    assert_eq!(wrong.len(), 1);
    assert!(wrong[0].contains("does not match"), "{}", wrong[0]);
}

#[test]
fn mismatched_size_fails() {
    let (_guard, path) = temp_map(&map_bytes(&world(1000), false));
    let error = prepare(&test_header(Some(5000)), &path).expect_err("mismatch");
    assert!(
        matches!(
            error,
            MapError::SizeMismatch {
                map: 1000,
                demo: 5000
            }
        ),
        "{error}"
    );
}

fn placed(prefab_id: u32, position: [f32; 3]) -> Vec<u8> {
    fn vector(values: [f32; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        for (index, value) in values.iter().enumerate() {
            out.extend(encode_varint((index as u64 + 1) * 8 + 5));
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }
    let mut out = Vec::new();
    out.extend(blob(1, b"Decor"));
    out.extend(encode_varint(2 * 8));
    out.extend(encode_varint(u64::from(prefab_id)));
    out.extend(blob(3, &vector(position)));
    out.extend(blob(5, &vector([1.0, 1.0, 1.0])));
    out
}

#[test]
fn prepare_keeps_only_decor_placements() {
    let decor_id = 84_019_840;
    let mut body = world(1000);
    body.extend(blob(3, &placed(decor_id, [1.0, 2.0, 3.0])));
    body.extend(blob(3, &placed(12_345, [4.0, 5.0, 6.0])));
    let (_guard, path) = temp_map(&map_bytes(&body, false));
    let prepared = prepare(&test_header(Some(1000)), &path).expect("bake");
    assert_eq!(prepared.decor.len(), 1);
    assert_eq!(prepared.decor[0].prefab_id, decor_id);
}

#[test]
fn resolution_caps_and_density() {
    let layers = layers_of(&[
        ("height", height_bytes(&[0, 1, 2, 3])),
        ("topology", topology_bytes(&[0, 0, 0, 0])),
    ]);
    let terrain = bake_terrain(1000, layers).expect("bake");
    assert_eq!(terrain.metadata.surface_width, 2000);
    let layers = layers_of(&[
        ("height", height_bytes(&[0, 1, 2, 3])),
        ("alpha", vec![0_u8; 64 * 64]),
    ]);
    let terrain = bake_terrain(8, layers).expect("bake");
    assert_eq!(terrain.metadata.surface_width, 64);
}

#[test]
fn color_grid_uses_the_anchor_side() {
    // 80_000 bytes fits 2 channels at 200² and 8 channels at 100².
    let data = vec![0_u8; 2 * 200 * 200];
    assert_eq!(
        color_grid(&data, Some(200), SPLAT_COLORS.len(), "splat").expect("grid"),
        (200, 2)
    );
    assert_eq!(
        color_grid(&data, Some(100), SPLAT_COLORS.len(), "splat").expect("grid"),
        (100, 8)
    );
    // Without a fitting anchor the side nearest the anchor wins.
    let data = vec![0_u8; 8 * 100 * 100];
    assert_eq!(
        color_grid(&data, Some(64), 8, "splat").expect("grid"),
        (100, 8)
    );
    assert!(matches!(
        color_grid(&[0, 0, 0], Some(2), 8, "splat"),
        Err(MapError::Layer {
            layer: "splat",
            reason: "must have a channel-major grid interpretation"
        })
    ));
}

#[test]
fn color_grid_rejects_an_anchor_with_too_many_channels() {
    // 9 channels at 200² is 360_000 bytes. Without the anchor check, 360,000
    // bytes would read as 4 channels at 300² and paint the wrong colors.
    let data = vec![0_u8; 9 * 200 * 200];
    assert!(matches!(
        color_grid(&data, Some(200), SPLAT_COLORS.len(), "splat"),
        Err(MapError::Layer {
            layer: "splat",
            reason: "must have a palette-valid channel count at the anchor side"
        })
    ));
}

#[test]
fn alpha_side_wins_over_a_larger_topology_side() {
    // 8 channels at 512². A 1024 topology side would read 2 channels.
    let splat = vec![0_u8; 8 * 512 * 512];
    let (res, splat_native, biome_native) =
        bake_resolution(8, Some(1024), Some(512), Some(&splat), None).expect("resolution");
    assert_eq!(splat_native, Some((512, 8)));
    assert_eq!(biome_native, None);
    assert_eq!(res, 512);
}

#[test]
fn grid_bounds_fail() {
    for (name, data) in [
        ("height", Vec::new()),
        ("height", vec![0_u8; 3]),
        ("height", vec![0_u8; 6]),
    ] {
        let layers = layers_of(&[(name, data)]);
        assert!(
            matches!(
                bake_terrain(1000, layers),
                Err(MapError::Layer {
                    layer,
                    reason: "must be a bounded square grid of at least 2 by 2"
                }) if layer == name
            ),
            "{name} grid is rejected"
        );
    }
    let layers = layers_of(&[
        ("height", height_bytes(&[0, 1, 2, 3])),
        ("alpha", vec![0_u8; 6]),
    ]);
    assert!(
        matches!(
            bake_terrain(1000, layers),
            Err(MapError::Layer {
                layer: "alpha",
                reason: "must be a bounded square grid of at least 2 by 2"
            })
        ),
        "an alpha grid that is not square is rejected"
    );
    // A height grid and an sRGB color plane at different sides both bake.
    let layers = layers_of(&[
        ("height", height_bytes(&[0, 1, 2, 3])),
        ("splat", vec![0_u8; 8 * 4 * 4]),
    ]);
    let terrain = bake_terrain(8, layers).expect("color plane at its own side");
    assert_eq!(terrain.metadata.surface_width, 16);
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the test mirrors the f32 height encoding"
)]
#[test]
fn parallel_bake_matches_a_single_threaded_bake_and_writes_valid_png() {
    let layers = || {
        layers_of(&[
            ("height", height_bytes(&[0, 1000, 2000, 3000])),
            ("water", water_bytes(&[0, 1, 0, 1])),
            ("topology", topology_bytes(&[1 << 7, 1 << 4, 1 << 11, 0])),
            ("splat", vec![255_u8, 0, 0, 0, 0, 255, 0, 0]),
            ("biome", vec![128_u8, 0, 0, 0]),
        ])
    };
    let parallel = bake_terrain(8, layers()).expect("parallel bake");
    let single = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .expect("pool")
        .install(|| bake_terrain(8, layers()).expect("single-thread bake"));
    assert_eq!(parallel.surface, single.surface, "same surface bytes");
    assert_eq!(parallel.heights, single.heights, "same height bytes");

    let (width, height, pixels) = crate::terrain::png::decode_rgb(&parallel.surface);
    assert_eq!((width, height), (16, 16));
    assert_eq!(pixels.len(), 16 * 16 * 3);

    let scale = HEIGHT_SCALE as f32;
    let offset = HEIGHT_OFFSET as f32;
    let expected: Vec<f32> = [0_i16, 1000, 2000, 3000]
        .iter()
        .map(|value| f32::from(*value) * scale + offset)
        .collect();
    let heights: Vec<f32> = parallel
        .heights
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect();
    assert_eq!(heights, expected);
}

#[test]
fn bake_side_caps_large_worlds() {
    let layers = layers_of(&[
        ("height", height_bytes(&[0, 1, 2, 3])),
        ("topology", topology_bytes(&[0, 0, 0, 0])),
    ]);
    let terrain = bake_terrain(5000, layers).expect("bake");
    assert_eq!(
        usize::try_from(terrain.metadata.surface_width).expect("width"),
        MAX_BAKE_SIDE
    );
    assert_eq!(
        usize::try_from(terrain.metadata.surface_height).expect("height"),
        MAX_BAKE_SIDE
    );
}

#[test]
fn world_size_bounds_fail() {
    for size in [0, MAX_WORLD_SIZE + 1] {
        let layers = layers_of(&[("height", height_bytes(&[0, 1, 2, 3]))]);
        assert!(
            matches!(
                bake_terrain(size, layers),
                Err(MapError::WorldSize {
                    max: MAX_WORLD_SIZE,
                    ..
                })
            ),
            "size {size}"
        );
    }
}
