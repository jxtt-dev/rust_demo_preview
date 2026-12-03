//! Compressed archive entries for the player catalog and the terrain blobs.

use zip::CompressionMethod;

use super::super::super::error::{ArchiveError, PipelineError, ReplayError};
use crate::contract::{PLAYER_CATALOG_PREFIX, PLAYER_CATALOG_SUFFIX, PlayerCatalogEntry};
use crate::limits::MAX_PLAYER_CATALOG_BYTES;
use crate::replay::paths;
use crate::replay::zip::{FAST_DEFLATE_LEVEL, PreparedEntry, compress_entry};

/// Serialized terrain blobs staged for archive entries.
pub(crate) struct TerrainBlobs {
    /// Encoded `terrain/metadata.json` bytes.
    pub(crate) metadata: Vec<u8>,
    /// Raw `terrain/heights.bin` bytes.
    pub(crate) heights: Vec<u8>,
    /// Encoded `terrain/surface.png` bytes.
    pub(crate) surface: Vec<u8>,
    /// Bake warnings copied into manifest coverage.
    pub(crate) warnings: Vec<String>,
}

impl TerrainBlobs {
    /// Serialize terrain metadata and copy the height and surface buffers.
    pub(crate) fn from_terrain(terrain: &crate::terrain::Terrain) -> Result<Self, ReplayError> {
        Ok(Self {
            metadata: serde_json::to_vec(&terrain.metadata).map_err(|source| {
                PipelineError::Encode {
                    what: "terrain metadata",
                    source,
                }
            })?,
            heights: terrain.heights.clone(),
            surface: terrain.surface.clone(),
            warnings: terrain.warnings.clone(),
        })
    }
}

/// Encode the player catalog in a single pass with byte-cap checks.
pub(crate) fn players_entry(players: &[PlayerCatalogEntry]) -> Result<PreparedEntry, ReplayError> {
    let mut out = Vec::from(PLAYER_CATALOG_PREFIX);
    let mut first = true;
    for entry in players {
        if !first {
            out.push(b',');
        }
        first = false;
        serde_json::to_writer(&mut out, entry).map_err(|source| PipelineError::Encode {
            what: "player catalog",
            source,
        })?;
        if out.len() + PLAYER_CATALOG_SUFFIX.len() > MAX_PLAYER_CATALOG_BYTES {
            return Err(
                ArchiveError::new("player catalog", "exceeds the byte limit")
                    .at(paths::PLAYERS)
                    .value(format!("{} bytes", out.len() + PLAYER_CATALOG_SUFFIX.len()))
                    .max(MAX_PLAYER_CATALOG_BYTES as u64)
                    .into(),
            );
        }
    }
    out.extend_from_slice(PLAYER_CATALOG_SUFFIX);
    if out.len() > MAX_PLAYER_CATALOG_BYTES {
        return Err(
            ArchiveError::new("player catalog", "exceeds the byte limit")
                .at(paths::PLAYERS)
                .value(format!("{} bytes", out.len()))
                .max(MAX_PLAYER_CATALOG_BYTES as u64)
                .into(),
        );
    }
    compress_entry(
        paths::PLAYERS.to_owned(),
        &out,
        CompressionMethod::Deflated,
        FAST_DEFLATE_LEVEL,
    )
}

/// Compressed terrain entries, one named field per index entry.
pub(crate) struct TerrainEntries {
    /// `terrain/metadata.json`.
    pub(crate) metadata: PreparedEntry,
    /// `terrain/heights.bin`.
    pub(crate) heights: PreparedEntry,
    /// `terrain/surface.png`, stored because the PNG is already compressed.
    pub(crate) surface: PreparedEntry,
}

/// Compress serialized terrain blobs into archive entries.
pub(crate) fn terrain_entries(blobs: &TerrainBlobs) -> Result<TerrainEntries, ReplayError> {
    fn deflated(path: &str, bytes: &[u8]) -> Result<PreparedEntry, ReplayError> {
        compress_entry(
            path.to_owned(),
            bytes,
            CompressionMethod::Deflated,
            FAST_DEFLATE_LEVEL,
        )
    }
    // The surface PNG is stored, because deflating it again gains nothing.
    let (metadata, (heights, surface)) = rayon::join(
        || deflated(paths::TERRAIN_METADATA, &blobs.metadata),
        || {
            rayon::join(
                || deflated(paths::TERRAIN_HEIGHTS, &blobs.heights),
                || {
                    compress_entry(
                        paths::TERRAIN_SURFACE.to_owned(),
                        &blobs.surface,
                        CompressionMethod::Stored,
                        0,
                    )
                },
            )
        },
    );
    Ok(TerrainEntries {
        metadata: metadata?,
        heights: heights?,
        surface: surface?,
    })
}
