//! File form of a ground survey.
//!
//! ```text
//! magic    8 bytes   "RDPGRND1"
//! key      64 bytes  map key, hexadecimal
//! count    u32
//! points   count x 14 bytes: x, z, height as f32, source, plant
//! ```
//!
//! `plant` is 0 without a biome, else the biome number plus 1; bit 7 marks a
//! forest plant. All numbers are little-endian. The file is a cache: a reader
//! that does not know a value refuses the whole file.

use super::GroundSurvey;
use super::samples::{Biome, Ground, Source, inside};
use crate::terrain::map_file::MapError;

const MAGIC: &[u8; 8] = b"RDPGRND1";
const KEY_LEN: usize = 64;
const HEAD_LEN: usize = MAGIC.len() + KEY_LEN + 4;
const POINT_LEN: usize = 14;
const FOREST: u8 = 0x80;

fn plant_byte(point: &Ground) -> u8 {
    let biome = point.biome.map_or(0, |biome| biome as u8 + 1);
    biome | if point.forest { FOREST } else { 0 }
}

/// Biome and forest mark of a plant byte.
fn plant(byte: u8) -> Option<(Option<Biome>, bool)> {
    let biome = match byte & !FOREST {
        0 => None,
        1 => Some(Biome::Arid),
        2 => Some(Biome::Temperate),
        3 => Some(Biome::Tundra),
        4 => Some(Biome::Arctic),
        5 => Some(Biome::Jungle),
        _ => return None,
    };
    Some((biome, byte & FOREST != 0))
}

fn source(byte: u8) -> Option<Source> {
    Some(match byte {
        0 => Source::Plant,
        1 => Source::Object,
        2 => Source::Foundation,
        3 => Source::Resting,
        4 => Source::Feet,
        5 => Source::Marker,
        _ => return None,
    })
}

fn point(bytes: &[u8; POINT_LEN]) -> Option<Ground> {
    let axis =
        |at: usize| f32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let (biome, forest) = plant(bytes[13])?;
    Some(Ground {
        x: axis(0),
        z: axis(4),
        height: axis(8),
        source: source(bytes[12])?,
        biome,
        forest,
    })
}

impl GroundSurvey {
    /// Number of ground points.
    #[must_use]
    pub fn len(&self) -> usize {
        self.points.len()
    }

    /// True without any ground point.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Bytes for a cache file, to be read by [`GroundSurvey::add_saved`].
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let ground = self.ground();
        let count = u32::try_from(ground.len()).expect("the point count is capped");
        let mut out = Vec::with_capacity(HEAD_LEN + ground.len() * POINT_LEN);
        out.extend(MAGIC);
        out.extend(self.key.as_bytes());
        out.extend(count.to_le_bytes());
        for point in &ground {
            for axis in [point.x, point.z, point.height] {
                out.extend(axis.to_le_bytes());
            }
            out.extend([point.source as u8, plant_byte(point)]);
        }
        out
    }

    /// Add the points of an earlier survey of the same map.
    ///
    /// # Errors
    ///
    /// Returns [`MapError`] and changes nothing when the bytes are damaged or
    /// belong to another map.
    pub fn add_saved(&mut self, bytes: &[u8]) -> Result<(), MapError> {
        let damaged = MapError::Terrain("the saved ground points are damaged");
        let Some((head, body)) = bytes.split_at_checked(HEAD_LEN) else {
            return Err(damaged);
        };
        let (magic, rest) = head.split_at(MAGIC.len());
        let (key, count) = rest.split_at(KEY_LEN);
        let (points, tail) = body.as_chunks::<POINT_LEN>();
        if magic != MAGIC
            || !tail.is_empty()
            || u32::try_from(points.len())
                .map(u32::to_le_bytes)
                .ok()
                .as_ref()
                != count.first_chunk()
        {
            return Err(damaged);
        }
        if key != self.key.as_bytes() {
            return Err(MapError::Terrain(
                "the saved ground points are of another map",
            ));
        }
        let half = self.world as f32 / 2.0;
        let points: Option<Vec<Ground>> = points
            .iter()
            .map(|bytes| point(bytes).filter(|point| inside(half, point)))
            .collect();
        self.add(points.ok_or(damaged)?);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
