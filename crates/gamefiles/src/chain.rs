//! Detail level chains (`FCAB` version 1, type 26): the meshes that the game
//! swaps in for one renderer as it gets smaller on the screen.
//!
//! A chain mixes the levels that artists made with levels that the game's build
//! derived from each of them, ordered by their error. The error is the distance
//! from the original surface in the units of the mesh.

use crate::bytes::{Section, array, f32_at, i64_at, index_at, u16_at};
use crate::graph::AssetRef;
use crate::store::Guid;

const LEVEL_BYTES: usize = 40;
const MATERIAL_BYTES: usize = 24;

/// One level of a chain.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Level {
    /// The mesh that holds the vertices.
    pub(crate) mesh: AssetRef,
    /// Which triangle list to use: 0 is the mesh's own one.
    pub(crate) reduction: u8,
    pub(crate) error: f64,
    pub(crate) triangles: usize,
    /// The material of each submesh. Meshes that artists made for a distance often
    /// have their submeshes in another order, or a single simpler material.
    pub(crate) materials: Vec<Option<Guid>>,
}

/// The levels of a chain from the original on, or `None` for damaged data.
pub(crate) fn parse(data: &[u8]) -> Option<Vec<Level>> {
    if data.get(..4)? != b"FCAB" || u16_at(data, 4)? != 1 {
        return None;
    }
    let table = Section::read(data, 0x38, LEVEL_BYTES)?;
    let materials = Section::read(data, 0x48, MATERIAL_BYTES)?;
    let material = |index: usize| -> Option<Option<Guid>> {
        let guid: Guid = array(data, materials.record(index, MATERIAL_BYTES)?)?;
        Some((guid != Guid::default()).then_some(guid))
    };
    // The mesh of each level that an artist made, by its number.
    let mut made: Vec<(u16, AssetRef)> = Vec::new();
    (0..table.count)
        .map(|index| {
            let at = table.record(index, LEVEL_BYTES)?;
            let first = usize::from(u16_at(data, at + 32)?);
            let slots = usize::from(u16_at(data, at + 34)?);
            let [source, reduction] = u16_at(data, at + 36)?.to_le_bytes().map(u16::from);
            let mesh = if reduction == 0 {
                let mesh = (array(data, at)?, i64_at(data, at + 16)?);
                made.push((source, mesh));
                mesh
            } else {
                made.iter().find(|(number, _)| *number == source)?.1
            };
            Some(Level {
                mesh,
                reduction: u8::try_from(reduction).ok()?,
                error: f64::from(f32_at(data, at + 24)?),
                triangles: index_at(data, at + 28)?,
                materials: (first..first + slots)
                    .map(material)
                    .collect::<Option<_>>()?,
            })
        })
        .collect()
}

/// The level with the fewest triangles whose error stays within `error`.
pub(crate) fn within(levels: &[Level], error: f64) -> Option<&Level> {
    levels
        .iter()
        .filter(|level| level.error <= error)
        .min_by_key(|level| level.triangles)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chain file with the given (mesh id, error, triangles, source, reduction).
    pub(crate) fn chain(levels: &[(i64, f32, u32, u16, u16)]) -> Vec<u8> {
        let mut data = vec![0_u8; 0x58];
        data[..4].copy_from_slice(b"FCAB");
        data[4] = 1;
        data[0x38] = 0x58;
        data[0x40] = u8::try_from(levels.len()).expect("few levels");
        for (id, error, triangles, source, reduction) in levels {
            data.extend([7; 16]);
            data.extend(id.to_le_bytes());
            data.extend(error.to_le_bytes());
            data.extend(triangles.to_le_bytes());
            data.extend((source * 2).to_le_bytes());
            data.extend(2_u16.to_le_bytes());
            data.extend((source | reduction << 8).to_le_bytes());
            data.extend([0; 2]);
        }
        // Two materials for each source: one more than its number, and none.
        let sources = levels.iter().map(|level| level.3 + 1).max().unwrap_or(0);
        let at = u32::try_from(data.len()).expect("small").to_le_bytes();
        data[0x48..0x4c].copy_from_slice(&at);
        data[0x50] = u8::try_from(sources * 2).expect("few materials");
        for source in 1..=u8::try_from(sources).expect("few sources") {
            data.extend([source; 24]);
            data.extend([0; 24]);
        }
        data
    }

    #[test]
    fn a_derived_level_names_the_mesh_it_was_derived_from() {
        let data = chain(&[
            (10, 0.0, 1000, 0, 0),
            (99, 0.5, 500, 0, 1),
            (20, 0.75, 400, 1, 0),
            (98, 1.0, 200, 1, 1),
        ]);
        let levels = parse(&data).expect("chain");
        let found: Vec<(i64, u8)> = levels.iter().map(|l| (l.mesh.1, l.reduction)).collect();
        assert_eq!(found, [(10, 0), (10, 1), (20, 0), (20, 1)]);
        assert_eq!(levels[1].materials, [Some([1; 16]), None]);
        assert_eq!(levels[2].materials, [Some([2; 16]), None]);
        assert_eq!(within(&levels, 0.8).map(|l| l.triangles), Some(400));
        assert_eq!(within(&levels, 0.0).map(|l| l.triangles), Some(1000));
    }

    #[test]
    fn a_damaged_chain_is_refused() {
        let mut data = chain(&[(10, 0.0, 1000, 0, 0), (99, 0.5, 500, 1, 1)]);
        assert!(parse(&data).is_none(), "level without its source");
        data = chain(&[(10, 0.0, 1000, 0, 0)]);
        assert!(parse(&data).is_some());
        data.truncate(data.len() - 1);
        assert!(parse(&data).is_none(), "material past the end");
        data.truncate(0x58 + 39);
        assert!(parse(&data).is_none(), "level past the end");
        assert!(parse(b"FRMS").is_none());
    }
}
