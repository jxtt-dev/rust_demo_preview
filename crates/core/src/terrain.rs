//! Terrain map decode and bake.
//!
//! A `.map` world decodes to layer bytes and prefab placements, and the bake
//! turns them into a color surface, a height mesh, and decor placements. See
//! `docs/map-format.md` for the accepted subset of the file format.

mod approx;
mod bake;
mod decor;
mod map_file;
mod map_identity;
mod map_key;
mod palette;
mod png;
mod surface;

pub use crate::contract::{DecorPlacement, TerrainMetadata};
pub use approx::{
    APPROXIMATE_TERRAIN_MARK, GroundSurvey, approximate_map, approximate_map_from_bytes,
};
pub use bake::prepare;
pub use decor::{decor_prefab_ids, is_decor_prefab};
pub use map_file::MapError;
pub use map_identity::{MapIdentity, read_map_identity};
pub use map_key::map_key;

use std::sync::Arc;

/// Map layer height to metres. Source not recorded; see `docs/map-format.md`.
pub(crate) const HEIGHT_SCALE: f64 = 1000.0 / 32766.0;
/// Height offset in metres added after scaling. Source not recorded.
pub(crate) const HEIGHT_OFFSET: f64 = -500.0;
/// Target metres per baked surface texel. A project choice; see `docs/map-format.md`.
pub(crate) const TEXEL_METRES: f64 = 0.5;

/// Baked terrain product.
#[derive(Debug, Clone)]
pub struct Terrain {
    /// Terrain metadata facts.
    pub metadata: TerrainMetadata,
    /// Little-endian `f32` heights in metres, row-z column-x.
    pub heights: Vec<u8>,
    /// 8-bit RGB PNG surface, row-z column-x.
    pub surface: Vec<u8>,
    /// Surface width and height in pixels.
    pub surface_size: (u32, u32),
    /// Bake warnings.
    pub warnings: Vec<String>,
}

/// Prepared terrain plus decor shared across export threads.
#[derive(Debug, Clone)]
pub struct PreparedMap {
    /// Baked terrain shared across export threads.
    pub terrain: Arc<Terrain>,
    /// Decor placements shared across export threads.
    pub decor: Arc<[DecorPlacement]>,
}

#[cfg(test)]
pub(crate) mod test_helpers {
    use std::io::Write as _;
    use std::path::PathBuf;

    use crate::demo::Header;
    use crate::terrain::map_file::MAP_VERSION;
    use crate::wire::encode_varint;

    /// World seed in the `.map` file header; the reader does not verify it.
    pub(crate) const MAP_SEED: u64 = 123;

    pub(crate) fn blob(field: u32, data: &[u8]) -> Vec<u8> {
        let mut out = encode_varint(u64::from(field) * 8 + 2);
        out.extend(encode_varint(data.len() as u64));
        out.extend_from_slice(data);
        out
    }

    /// One world body with a 2 by 2 height layer.
    pub(crate) fn world(size: u32) -> Vec<u8> {
        let mut out = vec![0x08];
        out.extend(encode_varint(u64::from(size)));
        let height = [0i16, 1, 2, 3]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<u8>>();
        out.extend(blob(2, &[blob(1, b"height"), blob(2, &height)].concat()));
        out
    }

    pub(crate) fn map_bytes(body: &[u8], compressed: bool) -> Vec<u8> {
        let block = if compressed {
            lz4::block::compress(body, None, false).expect("compress")
        } else {
            body.to_vec()
        };
        let mut out = Vec::new();
        out.extend_from_slice(&MAP_VERSION.to_le_bytes());
        out.extend_from_slice(&MAP_SEED.to_le_bytes());
        out.extend(encode_varint(u64::from(u8::from(compressed))));
        out.extend(encode_varint(body.len() as u64));
        if compressed {
            out.extend(encode_varint(block.len() as u64));
        }
        out.extend(block);
        out
    }

    pub(crate) fn temp_map(data: &[u8]) -> (tempfile::NamedTempFile, PathBuf) {
        let mut file = tempfile::NamedTempFile::new().expect("temp");
        file.write_all(data).expect("write");
        file.flush().expect("flush");
        let path = file.path().to_path_buf();
        (file, path)
    }

    pub(crate) fn test_header(size: Option<u32>) -> Header {
        Header {
            version: 3,
            duration_ms: 10,
            level: None,
            level_seed: None,
            level_size: size,
            checksum: None,
            local_client_id: None,
            level_url: Some("file:///must-not-read.map".to_owned()),
            recorded_time: None,
        }
    }
}
