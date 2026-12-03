//! Map color tables: splat, biome, topology, and water.
//!
//! Source not recorded for the palettes and topology bits. `docs/map-format.md`
//! ("Color tables") lists the values, and the tests pin each one.

/// Splat palette: one RGB color per channel, in channel order.
pub(super) const SPLAT_COLORS: [[f32; 3]; 8] = [
    [110.0, 88.0, 62.0],
    [235.0, 238.0, 240.0],
    [203.0, 186.0, 143.0],
    [128.0, 128.0, 132.0],
    [110.0, 138.0, 76.0],
    [66.0, 96.0, 52.0],
    [160.0, 155.0, 145.0],
    [128.0, 120.0, 108.0],
];
/// Grass tone, used when a pixel has no splat weight.
pub(super) const DEFAULT_SPLAT: [f32; 3] = SPLAT_COLORS[4];
/// Biome tints: one RGB tint per biome, in biome order.
pub(super) const BIOME_TINTS: [[f32; 3]; 5] = [
    [1.18, 1.02, 0.72],
    [0.92, 1.02, 0.82],
    [0.98, 1.00, 1.05],
    [1.25, 1.28, 1.32],
    [0.68, 0.95, 0.62],
];
/// Topology bit index by name. Source not recorded; see `docs/map-format.md`.
const TOPO_BITS: [(&str, u32); 14] = [
    ("cliff", 1),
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
/// Rail/paved line color.
pub(super) const RAIL_LINE: [f32; 3] = [86.0, 86.0, 90.0];
/// Dirt path line color.
pub(super) const DIRT_LINE: [f32; 3] = [139.0, 114.0, 84.0];
/// Beach sand color.
pub(super) const BEACH: [f32; 3] = [210.0, 196.0, 152.0];
/// Shallow water color.
pub(super) const SHALLOW_WATER: [f32; 3] = [88.0, 132.0, 162.0];
/// Deep water color.
pub(super) const DEEP_WATER: [f32; 3] = [58.0, 100.0, 134.0];
/// Flat water color when no water layer exists.
pub(super) const FLAT_WATER: [f32; 3] = [62.0, 104.0, 138.0];
/// Swamp water color.
pub(super) const SWAMP_WATER: [f32; 3] = [72.0, 92.0, 74.0];

const fn topo_bit(name: &str) -> Option<u32> {
    let mut index = 0;
    while index < TOPO_BITS.len() {
        if str_eq(TOPO_BITS[index].0, name) {
            return Some(TOPO_BITS[index].1);
        }
        index += 1;
    }
    None
}

const fn str_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Bit mask for a list of topology names, or `None` when a name is unknown.
pub(super) const fn topo_mask(names: &[&str]) -> Option<u32> {
    let mut bits = 0_u32;
    let mut index = 0;
    while index < names.len() {
        match topo_bit(names[index]) {
            Some(bit) => bits |= 1_u32 << bit,
            None => return None,
        }
        index += 1;
    }
    Some(bits)
}

#[cfg(test)]
mod tests;
