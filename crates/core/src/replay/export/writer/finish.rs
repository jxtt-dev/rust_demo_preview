//! Finish step: seals the last shards, builds the manifest, and writes the archive.

use zip::CompressionMethod;

use super::super::manifest::build_manifest;
use super::{ArchiveWriter, FinishRequest, TerrainBlobs, players_entry, terrain_entries};
use crate::contract::{self, DecorPlacement, Manifest};
use crate::limits::MAX_MANIFEST_BYTES;
use crate::replay::paths;
use crate::replay::zip::{FAST_DEFLATE_LEVEL, compress_entry};
use crate::replay::{ArchiveError, PipelineError, ReplayError};

impl ArchiveWriter {
    /// Seal remaining shards, build the manifest, and write the archive.
    pub(super) fn finish(&mut self, request: FinishRequest) -> Result<Manifest, ReplayError> {
        for entry in [
            self.timeline.seal()?,
            self.chat.seal()?,
            self.stats.seal()?,
            self.activity.seal()?,
        ]
        .into_iter()
        .flatten()
        {
            self.stage(entry)?;
        }
        self.flush_compressed()?;
        // The cache is only needed between checkpoints.
        self.checkpoint_cache = super::CheckpointCache::default();
        let mut manifest = build_manifest(
            &request.header,
            request.input_bytes,
            request.coverage,
            request.recorder,
        );
        manifest.decor = request.decor;
        manifest.events = std::mem::take(&mut self.timeline.index);
        manifest.checkpoints = std::mem::take(&mut self.checkpoints);
        manifest.aux.chat = std::mem::take(&mut self.chat.index);
        manifest.aux.stats = std::mem::take(&mut self.stats.index);
        manifest.aux.activity = std::mem::take(&mut self.activity.index);
        let prepared = players_entry(&request.players)?;
        manifest.aux.players = contract::ArchiveEntry {
            path: paths::PLAYERS.to_owned(),
            bytes: prepared.uncompressed_len,
            records: request.players.len() as u64,
        };
        self.push_staged(prepared)?;
        if let Some(blobs) = request.terrain {
            let lengths = self.stage_terrain(&blobs)?;
            manifest.terrain = contract::Req(Some(terrain_index(lengths)));
            for warning in &blobs.warnings {
                manifest.coverage.warnings.push(warning.clone());
            }
        } else {
            manifest.decor.clear();
            manifest.coverage.warnings.push(
                "Terrain is absent, so the archive has no terrain data and no decor.".to_owned(),
            );
        }
        let (assets, asset_warning) = request.assets.into_manifest();
        manifest.required_assets = assets;
        if let Some(warning) = asset_warning {
            manifest.coverage.warnings.push(warning);
        }
        let bytes = fit_manifest(&mut manifest)?;
        contract::validate_manifest(&manifest, bytes.len() as u64)
            .map_err(ReplayError::Contract)?;
        let prepared = compress_entry(
            paths::MANIFEST.to_owned(),
            &bytes,
            CompressionMethod::Deflated,
            FAST_DEFLATE_LEVEL,
        )?;
        self.push_staged(prepared)?;
        self.write_archive(&request.output)?;
        Ok(manifest)
    }

    /// Compress the terrain blobs and return their uncompressed lengths.
    fn stage_terrain(&mut self, blobs: &TerrainBlobs) -> Result<TerrainLengths, ReplayError> {
        let entries = terrain_entries(blobs)?;
        let lengths = TerrainLengths {
            metadata: entries.metadata.uncompressed_len,
            heights: entries.heights.uncompressed_len,
            surface: entries.surface.uncompressed_len,
        };
        for entry in [entries.metadata, entries.heights, entries.surface] {
            self.push_staged(entry)?;
        }
        Ok(lengths)
    }
}

/// Serialize the manifest, dropping decor placements until it fits the limit.
///
/// The decor cap in `terrain/decor.rs` reserves 2 MiB for decor. When the
/// indexes and required assets also fill the 4 MiB manifest, this keeps the
/// largest prefix of the decor list that fits and records one warning with the
/// dropped count. If the manifest still does not fit without decor, the error
/// names the required-asset count, which is the dominant remaining array.
fn fit_manifest(manifest: &mut Manifest) -> Result<Vec<u8>, ReplayError> {
    let mut bytes = encode_manifest(manifest)?;
    if bytes.len() <= MAX_MANIFEST_BYTES {
        return Ok(bytes);
    }
    if manifest.decor.is_empty() {
        return Err(manifest_too_large(manifest));
    }
    let total = manifest.decor.len();
    let decor = std::mem::take(&mut manifest.decor);
    let mut kept = largest_fitting_decor_prefix(manifest, &decor, false)?;
    if kept < total {
        set_decor_warning(manifest, total - kept, kept);
        kept = largest_fitting_decor_prefix(manifest, &decor, true)?;
    }
    manifest.decor = decor[..kept].to_vec();
    if kept < total {
        set_decor_warning(manifest, total - kept, kept);
    }
    bytes = encode_manifest(manifest)?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(manifest_too_large(manifest));
    }
    Ok(bytes)
}

/// Largest decor prefix that keeps the serialized manifest inside the limit.
///
/// `with_warning` includes the drop warning in every trial serialization, so
/// the warning text counts against the budget too.
fn largest_fitting_decor_prefix(
    manifest: &mut Manifest,
    decor: &[DecorPlacement],
    with_warning: bool,
) -> Result<usize, ReplayError> {
    let (mut low, mut high) = (0_usize, decor.len());
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        manifest.decor = decor[..mid].to_vec();
        if with_warning {
            set_decor_warning(manifest, decor.len() - mid, mid);
        }
        if encode_manifest(manifest)?.len() <= MAX_MANIFEST_BYTES {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    Ok(low)
}

fn set_decor_warning(manifest: &mut Manifest, dropped: usize, kept: usize) {
    let warning = format!(
        "{dropped} decor placement(s) dropped to keep the manifest within its byte limit; {kept} kept."
    );
    if let Some(existing) = manifest
        .coverage
        .warnings
        .iter_mut()
        .find(|existing| existing.contains("decor placement(s) dropped to keep"))
    {
        *existing = warning;
    } else {
        manifest.coverage.warnings.push(warning);
    }
}

fn manifest_too_large(manifest: &Manifest) -> ReplayError {
    ArchiveError::new(
        "manifest",
        "exceeds the byte limit after dropping every decor placement",
    )
    .value(format!(
        "{} required assets",
        manifest.required_assets.len()
    ))
    .max(MAX_MANIFEST_BYTES as u64)
    .into()
}

fn encode_manifest(manifest: &Manifest) -> Result<Vec<u8>, ReplayError> {
    Ok(
        serde_json::to_vec(manifest).map_err(|source| PipelineError::Encode {
            what: "manifest",
            source,
        })?,
    )
}

/// Uncompressed lengths of the staged terrain entries.
#[derive(Clone, Copy)]
struct TerrainLengths {
    /// `terrain/metadata.json` bytes.
    metadata: u64,
    /// `terrain/heights.bin` bytes.
    heights: u64,
    /// `terrain/surface.png` bytes.
    surface: u64,
}

fn terrain_index(lengths: TerrainLengths) -> contract::TerrainIndex {
    contract::TerrainIndex {
        metadata: contract::ArchiveEntry {
            path: paths::TERRAIN_METADATA.to_owned(),
            bytes: lengths.metadata,
            records: 1,
        },
        heights: contract::ArchiveEntry {
            path: paths::TERRAIN_HEIGHTS.to_owned(),
            bytes: lengths.heights,
            records: 0,
        },
        surface: contract::ArchiveEntry {
            path: paths::TERRAIN_SURFACE.to_owned(),
            bytes: lengths.surface,
            records: 0,
        },
    }
}
