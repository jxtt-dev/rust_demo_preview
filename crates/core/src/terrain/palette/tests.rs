use super::*;

#[test]
fn topo_mask_sets_known_bits_and_rejects_unknown() {
    assert_eq!(topo_mask(&[]), Some(0));
    assert_eq!(topo_mask(&["ocean"]), Some(1 << 7));
    assert_eq!(
        topo_mask(&["ocean", "river", "lake"]),
        Some((1 << 7) | (1 << 14) | (1 << 16))
    );
    assert_eq!(
        topo_mask(&["ocean", "not-a-topology-name"]),
        None,
        "an unknown name is reported instead of silently dropping its bit"
    );
}

#[test]
fn every_topology_name_keeps_its_bit() {
    let expected = [
        ("cliff", 1_u32),
        ("summit", 2),
        ("beachside", 3),
        ("beach", 4),
        ("ocean", 7),
        ("monument", 10),
        ("road", 11),
        ("swamp", 13),
        ("river", 14),
        ("lake", 16),
        ("runway", 20),
        ("building", 21),
        ("cliffside", 22),
        ("mountain", 23),
    ];
    assert_eq!(TOPO_BITS, expected);
    for (name, bit) in expected {
        assert_eq!(topo_mask(&[name]), Some(1 << bit), "{name}");
    }
    assert_eq!(
        topo_mask(&["beach", "beachside"]),
        Some((1 << 4) | (1 << 3)),
        "the beach group covers both names"
    );
    assert_eq!(topo_mask(&["road"]), Some(1 << 11));
    assert_eq!(topo_mask(&["swamp"]), Some(1 << 13));
}

#[test]
fn palettes_keep_their_pinned_values() {
    assert_eq!(
        SPLAT_COLORS,
        [
            [110.0, 88.0, 62.0],
            [235.0, 238.0, 240.0],
            [203.0, 186.0, 143.0],
            [128.0, 128.0, 132.0],
            [110.0, 138.0, 76.0],
            [66.0, 96.0, 52.0],
            [160.0, 155.0, 145.0],
            [128.0, 120.0, 108.0],
        ]
    );
    assert_eq!(DEFAULT_SPLAT, SPLAT_COLORS[4]);
    assert_eq!(
        BIOME_TINTS,
        [
            [1.18, 1.02, 0.72],
            [0.92, 1.02, 0.82],
            [0.98, 1.00, 1.05],
            [1.25, 1.28, 1.32],
            [0.68, 0.95, 0.62],
        ]
    );
    assert_eq!(BEACH, [210.0, 196.0, 152.0]);
    assert_eq!(SHALLOW_WATER, [88.0, 132.0, 162.0]);
    assert_eq!(DEEP_WATER, [58.0, 100.0, 134.0]);
    assert_eq!(FLAT_WATER, [62.0, 104.0, 138.0]);
    assert_eq!(SWAMP_WATER, [72.0, 92.0, 74.0]);
    assert_eq!(RAIL_LINE, [86.0, 86.0, 90.0]);
    assert_eq!(DIRT_LINE, [139.0, 114.0, 84.0]);
}
