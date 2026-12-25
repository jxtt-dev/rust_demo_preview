//! Monuments whose exact place follows from map markers.
//!
//! The server sends the map marker of every vending machine on the map at the
//! start of a recording. The machines of the Outpost and the fishing villages
//! belong to the monument, so their markers sit at fixed offsets from its
//! origin. The offsets below were read from six maps with recordings. Located
//! from the markers alone, all 24 monuments of these maps are within 1 mm of
//! the map file.
//!
//! A monument counts only when every one of its markers is there. Vending
//! machines of players then do not pass for a monument: in the same recordings
//! without the real markers, no pattern fits.

use super::samples::{Ground, Source};
use crate::contract::{DecorPlacement, F32};

/// Map marker of a vending machine.
pub(super) const MARKER: &str = "assets/prefabs/deployable/vendingmachine/vending_mapmarker.prefab";
/// Largest distance in metres between a marker and its place in the pattern.
const TOLERANCE: f64 = 0.02;
/// Largest height above or below the sea of a monument at the shore.
const SEA_LEVEL_TOLERANCE: f64 = 0.5;
/// Distance in metres between two different places of a pattern.
const SAME_PLACE: f64 = 1.0;
/// Most markers that are searched. The recordings have up to 700.
const MAX_MARKERS: usize = 5_000;
/// Distance between the ground points of a level place in metres.
const LEVEL_STEP: u16 = 5;

/// A monument and the markers of its vending machines.
struct Pattern {
    /// Name for the warning text.
    name: &'static str,
    /// Prefab that the map file places.
    prefab_id: u32,
    /// True when the origin always lies at sea level.
    at_sea_level: bool,
    /// Radius in metres of the level ground at the height of the origin; 0
    /// when the ground is not level.
    level_radius: u16,
    /// Marker offsets from the origin without rotation. The first and the last
    /// one are far apart, which makes the angle exact.
    markers: &'static [[f64; 3]],
}

const PATTERNS: [Pattern; 4] = [
    // assets/bundled/prefabs/autospawn/monument/medium/compound.prefab
    Pattern {
        name: "Outpost",
        prefab_id: 1_879_405_026,
        at_sea_level: false,
        level_radius: 85,
        markers: &[
            [19.206, 0.443, 37.952],
            [21.294, 0.443, 37.952],
            [26.553, 0.369, 35.026],
            [26.553, 0.369, 33.065],
            [26.553, 0.369, 17.094],
            [26.553, 0.369, 15.131],
            [-25.138, 0.322, -12.701],
            [-25.121, 0.343, -14.702],
            [3.960, 1.749, -18.262],
            [3.960, 1.749, -22.894],
            [5.806, 1.749, -28.828],
            [31.951, 1.530, -16.843],
            [-2.777, 0.324, -37.550],
            [31.951, 1.530, -20.918],
            [-1.401, 0.306, -47.025],
            [5.080, 0.157, -47.025],
        ],
    },
    // assets/bundled/prefabs/autospawn/monument/fishing_village/fishing_village_a.prefab
    Pattern {
        name: "fishing village A",
        prefab_id: 1_873_767_918,
        at_sea_level: true,
        level_radius: 0,
        markers: &[
            [-3.259, 1.988, 4.498],
            [-0.379, 1.967, 5.415],
            [17.658, 1.883, -0.834],
        ],
    },
    // assets/bundled/prefabs/autospawn/monument/fishing_village/fishing_village_b.prefab
    Pattern {
        name: "fishing village B",
        prefab_id: 3_605_784_707,
        at_sea_level: true,
        level_radius: 0,
        markers: &[
            [-10.097, 1.999, 22.563],
            [-5.221, 1.883, 11.571],
            [5.080, 1.981, -4.896],
        ],
    },
    // assets/bundled/prefabs/autospawn/monument/fishing_village/fishing_village_c.prefab
    Pattern {
        name: "fishing village C",
        prefab_id: 179_019_713,
        at_sea_level: true,
        level_radius: 0,
        markers: &[
            [2.578, 2.073, -4.063],
            [-8.642, 2.008, 8.819],
            [3.870, 1.883, 11.430],
        ],
    },
];

/// One monument at its exact place.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Landmark {
    pub(super) name: &'static str,
    prefab_id: u32,
    origin: [f64; 3],
    /// Rotation around the vertical axis in radians.
    yaw: f64,
    level_radius: u16,
}

/// Turn an offset of the pattern into the map.
fn turned([x, height, z]: [f64; 3], yaw: f64) -> [f64; 3] {
    let (sin, cos) = yaw.sin_cos();
    [cos * x + sin * z, height, cos * z - sin * x]
}

fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn length([x, height, z]: [f64; 3]) -> f64 {
    x.hypot(height).hypot(z)
}

/// Angle of an offset around the vertical axis.
fn heading([x, _, z]: [f64; 3]) -> f64 {
    x.atan2(z)
}

impl Pattern {
    /// Every place where all markers of the pattern are present.
    fn locate(&self, markers: &[[f64; 3]]) -> Vec<Landmark> {
        let (Some(first), Some(last)) = (self.markers.first(), self.markers.last()) else {
            return Vec::new();
        };
        let span = minus(*last, *first);
        let mut found: Vec<Landmark> = Vec::new();
        for start in markers {
            for end in markers {
                let line = minus(*end, *start);
                if (line[1] - span[1]).abs() > 2.0 * TOLERANCE
                    || (length(line) - length(span)).abs() > 2.0 * TOLERANCE
                {
                    continue;
                }
                let yaw = (heading(line) - heading(span)).rem_euclid(std::f64::consts::TAU);
                let origin = minus(*start, turned(*first, yaw));
                let known = found
                    .iter()
                    .any(|other| length(minus(other.origin, origin)) < SAME_PLACE);
                let height_fits = !self.at_sea_level || origin[1].abs() < SEA_LEVEL_TOLERANCE;
                if height_fits && !known && self.fits(markers, origin, yaw) {
                    found.push(Landmark {
                        name: self.name,
                        prefab_id: self.prefab_id,
                        origin,
                        yaw,
                        level_radius: self.level_radius,
                    });
                }
            }
        }
        found
    }

    fn fits(&self, markers: &[[f64; 3]], origin: [f64; 3], yaw: f64) -> bool {
        self.markers.iter().all(|offset| {
            let place = turned(*offset, yaw);
            markers
                .iter()
                .any(|marker| length(minus(minus(*marker, origin), place)) < TOLERANCE)
        })
    }
}

/// Find the known monuments among the vending machine markers.
pub(super) fn locate(ground: &[Ground]) -> Vec<Landmark> {
    let markers: Vec<[f64; 3]> = ground
        .iter()
        .filter(|point| point.source == Source::Marker)
        .map(|point| [point.x, point.height, point.z].map(f64::from))
        .collect();
    if markers.len() > MAX_MARKERS {
        return Vec::new();
    }
    PATTERNS
        .iter()
        .flat_map(|pattern| pattern.locate(&markers))
        .collect()
}

impl Landmark {
    /// Placement as the map file writes it.
    pub(super) fn placement(&self) -> DecorPlacement {
        DecorPlacement {
            prefab_id: self.prefab_id,
            position: self.origin.map(finite),
            rotation: [F32::ZERO, finite(self.yaw.to_degrees()), F32::ZERO],
            scale: [finite(1.0); 3],
        }
    }

    /// Ground points of the level place below the monument.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a map position needs no more than f32 precision"
    )]
    pub(super) fn ground(&self) -> Vec<Ground> {
        let radius = i32::from(self.level_radius);
        let steps = || (-radius..=radius).step_by(usize::from(LEVEL_STEP));
        steps()
            .flat_map(|x| steps().map(move |z| (x, z)))
            .filter(|(x, z)| x * x + z * z <= radius * radius && radius > 0)
            .map(|(x, z)| Ground {
                x: (self.origin[0] + f64::from(x)) as f32,
                z: (self.origin[2] + f64::from(z)) as f32,
                height: self.origin[1] as f32,
                biome: None,
                forest: false,
                source: Source::Object,
            })
            .collect()
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "placements are stored as f32"
)]
fn finite(value: f64) -> F32 {
    F32::new(value as f32).unwrap_or(F32::ZERO)
}

#[cfg(test)]
mod tests;
