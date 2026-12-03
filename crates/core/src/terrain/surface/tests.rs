use super::*;

const _: () = assert!(WATER_DEPTH > 0.0 && WATER_DEPTH < HEIGHT_SCALE);

fn close(left: f32, right: f32) -> bool {
    (left - right).abs() < 1e-3
}

fn blank_bake(res: usize, height_side: usize, heights: &[i16]) -> SurfaceBake<'_> {
    SurfaceBake {
        res,
        height_side,
        heights,
        topo: None,
        water: None,
        splat: None,
        biome: None,
    }
}

fn pixel(surface: &[u8], res: usize, index: usize) -> [u8; 3] {
    let begin = index * 3;
    assert!(index < res * res);
    [surface[begin], surface[begin + 1], surface[begin + 2]]
}

#[test]
fn sample_band_keeps_a_constant_grid_flat() {
    let source = [7.0_f32; 4];
    let out = sample_band(&source, 2, 8, 0, 8, |value| value);
    assert_eq!(out.len(), 8 * 8);
    assert!(out.iter().all(|value| close(*value, 7.0)));
}

#[test]
fn sample_band_resamples_a_gradient() {
    // A 2 by 2 source [0, 1; 2, 3] at 4 by 4 uses half-texel taps.
    let source = [0.0_f32, 1.0, 2.0, 3.0];
    let out = sample_band(&source, 2, 4, 0, 4, |value| value);
    let at = |row: usize, column: usize| out[row * 4 + column];
    assert!(close(at(0, 0), 0.375), "top-left {}", at(0, 0));
    assert!(close(at(0, 3), 1.125), "top-right {}", at(0, 3));
    assert!(close(at(3, 0), 1.875), "bottom-left {}", at(3, 0));
    assert!(close(at(3, 3), 2.625), "bottom-right {}", at(3, 3));
    assert!(close(at(1, 1), 1.125), "center {}", at(1, 1));
    assert!(close(at(2, 2), 1.875), "center {}", at(2, 2));
}

#[test]
fn sample_band_returns_zeros_for_empty_input() {
    let out = sample_band(&[] as &[u8], 0, 4, 0, 4, f32::from);
    assert_eq!(out, vec![0.0_f32; 16]);
}

#[test]
fn channel_grid_checks_every_channel_plane() {
    let plane = vec![0_u8; 2 * 2 * 2];
    assert!(ChannelGrid::new(&plane, 2, 2, 8, "splat").is_ok());
    let short = [0_u8; 3];
    assert!(matches!(
        ChannelGrid::new(&short, 2, 2, 8, "splat"),
        Err(MapError::Layer {
            layer: "splat",
            reason: "must have a channel-major grid interpretation"
        })
    ));
    assert!(matches!(
        ChannelGrid::new(&plane, 2, 0, 8, "splat"),
        Err(MapError::Layer { .. })
    ));
    assert!(
        matches!(
            ChannelGrid::new(&plane, 2, 2, 1, "biome"),
            Err(MapError::Layer {
                layer: "biome",
                reason: "must have a channel-major grid interpretation"
            })
        ),
        "a channel count above the palette is rejected"
    );
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the test mirrors the f32 height encoding"
)]
#[test]
fn band_heights_apply_the_scale_and_offset() {
    let heights = [100_i16; 4];
    let bake = blank_bake(2, 2, &heights);
    let band = band_heights(0, 2, &bake);
    let expected = 100.0 * (HEIGHT_SCALE as f32) + (HEIGHT_OFFSET as f32);
    assert_eq!(band.len(), 4, "no halo rows");
    assert!(band.iter().all(|value| close(*value, expected)));
}

#[test]
fn bake_surface_paints_the_default_splat_color() {
    let heights = [0_i16; 4];
    let bake = blank_bake(4, 2, &heights);
    let surface = bake_surface(&bake);
    assert_eq!(surface.len(), 4 * 4 * 3);
    assert_eq!(surface.get(..3), Some([110_u8, 138, 76].as_slice()));
}

#[test]
fn splat_channels_set_the_base_color() {
    let heights = [0_i16; 4];
    let raw = [255_u8; 4];
    let bake = SurfaceBake {
        splat: Some(ChannelGrid::new(&raw, 2, 1, 8, "splat").expect("splat grid")),
        ..blank_bake(2, 2, &heights)
    };
    let surface = bake_surface(&bake);
    assert_eq!(pixel(&surface, 2, 0), [110, 88, 62], "channel 0 is dirt");
    let raw = [0_u8; 4];
    let bake = SurfaceBake {
        splat: Some(ChannelGrid::new(&raw, 2, 1, 8, "splat").expect("splat grid")),
        ..blank_bake(2, 2, &heights)
    };
    let surface = bake_surface(&bake);
    assert_eq!(
        pixel(&surface, 2, 0),
        [110, 138, 76],
        "an all-zero weight keeps the grass tone"
    );
}

#[test]
fn a_low_splat_weight_normalizes_to_the_full_color() {
    let heights = [0_i16; 4];
    // A half-covered pixel has weight 128 of 255. It must keep the full channel
    // color, not a dark version of it.
    let raw = [128_u8; 4];
    let bake = SurfaceBake {
        splat: Some(ChannelGrid::new(&raw, 2, 1, 8, "splat").expect("splat grid")),
        ..blank_bake(2, 2, &heights)
    };
    let surface = bake_surface(&bake);
    assert_eq!(pixel(&surface, 2, 0), [110, 88, 62]);
}

#[test]
fn splat_resamples_a_gradient_at_a_larger_side() {
    let heights = [0_i16; 4];
    // Two planes: channel 0 fills the top-left cell, channel 1 the bottom-right.
    let raw = [255_u8, 0, 0, 0, 0, 0, 0, 255];
    let bake = SurfaceBake {
        splat: Some(ChannelGrid::new(&raw, 2, 2, 8, "splat").expect("splat grid")),
        ..blank_bake(4, 2, &heights)
    };
    let surface = bake_surface(&bake);
    assert!(
        pixel(&surface, 4, 0)[0] < 130,
        "the top-left pixel is near the channel 0 color"
    );
    assert!(
        pixel(&surface, 4, 15)[0] > 220,
        "the bottom-right pixel is near the channel 1 color"
    );
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "palette colours are clamped to the byte range by the bake"
)]
#[test]
fn biome_weights_tint_the_base_color() {
    let heights = [0_i16; 4];
    let raw = [255_u8; 4];
    let bake = SurfaceBake {
        biome: Some(ChannelGrid::new(&raw, 2, 1, BIOME_TINTS.len(), "biome").expect("biome grid")),
        ..blank_bake(2, 2, &heights)
    };
    let surface = bake_surface(&bake);
    let expected = [
        (DEFAULT_SPLAT[0] * BIOME_TINTS[0][0]) as u8,
        (DEFAULT_SPLAT[1] * BIOME_TINTS[0][1]) as u8,
        (DEFAULT_SPLAT[2] * BIOME_TINTS[0][2]) as u8,
    ];
    assert_eq!(pixel(&surface, 2, 0), expected);
    let raw = [0_u8; 4];
    let bake = SurfaceBake {
        biome: Some(ChannelGrid::new(&raw, 2, 1, BIOME_TINTS.len(), "biome").expect("biome grid")),
        ..blank_bake(2, 2, &heights)
    };
    let surface = bake_surface(&bake);
    assert_eq!(
        pixel(&surface, 2, 0),
        [110, 138, 76],
        "an all-zero weight keeps the untinted tone"
    );
}

#[test]
fn topology_bits_paint_beach_road_and_swamp() {
    let heights = [0_i16; 4];
    let ocean = topo_mask(&["ocean"]).expect("ocean");
    let beach = topo_mask(&["beach"]).expect("beach");
    let road = topo_mask(&["road"]).expect("road");
    let swamp = topo_mask(&["swamp"]).expect("swamp");
    let topo = [beach, road | ocean, swamp | ocean, 0];
    let bake = SurfaceBake {
        topo: Some((&topo, 2)),
        ..blank_bake(2, 2, &heights)
    };
    let surface = bake_surface(&bake);
    assert_eq!(pixel(&surface, 2, 0), [210, 196, 152], "beach");
    assert_eq!(
        pixel(&surface, 2, 1),
        [86, 86, 90],
        "a road without a splat layer keeps the rail tone"
    );
    assert_eq!(pixel(&surface, 2, 2), [72, 92, 74], "swamp water");
    assert_eq!(pixel(&surface, 2, 3), [110, 138, 76], "land");
}

#[test]
fn water_depth_boundary_is_between_the_first_two_raw_units() {
    let heights = [0_i16; 4];
    let land = [0_i16; 4];
    let bake = SurfaceBake {
        water: Some((&land, 2)),
        ..blank_bake(2, 2, &heights)
    };
    let surface = bake_surface(&bake);
    assert_eq!(
        pixel(&surface, 2, 0),
        [110, 138, 76],
        "level 0 raw units is land"
    );
    let water = [1_i16; 4];
    let bake = SurfaceBake {
        water: Some((&water, 2)),
        ..blank_bake(2, 2, &heights)
    };
    let surface = bake_surface(&bake);
    assert_ne!(
        pixel(&surface, 2, 0),
        [110, 138, 76],
        "level 1 raw unit is water"
    );
}

#[test]
fn flat_water_and_swamp_need_a_water_level() {
    let heights = [0_i16; 4];
    let ocean = topo_mask(&["ocean"]).expect("ocean");
    let topo = [ocean; 4];
    let bake = SurfaceBake {
        topo: Some((&topo, 2)),
        ..blank_bake(2, 2, &heights)
    };
    let surface = bake_surface(&bake);
    assert_eq!(pixel(&surface, 2, 0), [62, 104, 138], "flat water colour");
}

#[test]
fn bake_surface_keeps_band_boundaries_aligned() {
    let side = 130;
    let mut raw = vec![0_u8; side * side * 2];
    for row in 0..side {
        let first = if (64..128).contains(&row) { 0 } else { 255 };
        for column in 0..side {
            raw[row * side + column] = first;
            raw[side * side + row * side + column] = 255 - first;
        }
    }
    let heights = vec![0_i16; side * side];
    let bake = SurfaceBake {
        res: side,
        height_side: side,
        heights: &heights,
        topo: None,
        water: None,
        splat: Some(ChannelGrid::new(&raw, side, 2, 8, "splat").expect("splat grid")),
        biome: None,
    };
    let surface = bake_surface(&bake);
    let at = |row: usize| pixel(&surface, side, row * side + 5);
    let near = |actual: [u8; 3], expected: [u8; 3]| {
        actual
            .iter()
            .zip(expected)
            .all(|(left, right)| left.abs_diff(right) <= 4)
    };
    let first = [110, 88, 62];
    let second = [235, 238, 240];
    assert!(near(at(63), first), "row 63 is the last row of band 0");
    assert!(near(at(64), second), "row 64 is the first row of band 1");
    assert!(near(at(127), second), "row 127 is the last row of band 1");
    assert!(near(at(129), first), "row 129 is in band 2");
    assert!(
        (150..=220).contains(&at(128)[0]),
        "row 128 blends the two colors, not a black or repeated row: {:?}",
        at(128)
    );
}
