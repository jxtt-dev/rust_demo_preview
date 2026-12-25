//! Terrain resampling and surface bake.
//!
//! `bake_terrain` resamples the height layer to the mesh grid and renders the
//! PNG surface.

use std::path::Path;
use std::sync::Arc;

use rayon::prelude::*;

use crate::contract::{F64InF32Range, GridOrder, HeightEncoding, TerrainMetadata};
use crate::demo::Header;
use crate::limits::{MAX_BAKE_SIDE, MAX_LAYER_SIDE, MAX_MESH_RES, MAX_SOURCE_RES, MAX_WORLD_SIZE};

use super::decor::select_decor;
use super::map_file::{Layers, MapError, decode_map};
use super::map_identity::read_map_identity;
use super::palette::{BIOME_TINTS, SPLAT_COLORS};
use super::png::png_rgb;
use super::surface::{ChannelGrid, SurfaceBake, Taps, bake_surface, mix};
use super::{HEIGHT_OFFSET, HEIGHT_SCALE, PreparedMap, TEXEL_METRES, Terrain};

fn grid_len_check(
    data: &[u8],
    itemsize: usize,
    maximum: usize,
    layer: &'static str,
) -> Result<usize, MapError> {
    if itemsize == 0 || !data.len().is_multiple_of(itemsize) {
        return Err(MapError::Layer {
            layer,
            reason: "must be a bounded square grid of at least 2 by 2",
        });
    }
    let count = data.len() / itemsize;
    let side = count.isqrt();
    if side * side != count || side < 2 || side > maximum {
        return Err(MapError::Layer {
            layer,
            reason: "must be a bounded square grid of at least 2 by 2",
        });
    }
    Ok(side)
}

fn grid_i16(
    data: &[u8],
    maximum: usize,
    layer: &'static str,
) -> Result<(usize, Vec<i16>), MapError> {
    let side = grid_len_check(data, 2, maximum, layer)?;
    let mut out = Vec::with_capacity(side * side);
    for chunk in data.as_chunks::<2>().0 {
        out.push(i16::from_le_bytes(*chunk));
    }
    Ok((side, out))
}

fn grid_u32(
    data: &[u8],
    maximum: usize,
    layer: &'static str,
) -> Result<(usize, Vec<u32>), MapError> {
    let side = grid_len_check(data, 4, maximum, layer)?;
    let mut out = Vec::with_capacity(side * side);
    for chunk in data.as_chunks::<4>().0 {
        out.push(u32::from_le_bytes(*chunk));
    }
    Ok((side, out))
}

/// Native side and channel count of one channel-major color layer.
///
/// `anchor` is the `alpha` side when an alpha layer exists, else the `topology`
/// side. The anchor is the preferred side of every layer. When it divides the
/// bytes, the channel count must fit the palette, and a layer that does not fit
/// is rejected instead of guessed at another side. Otherwise the side nearest
/// the anchor wins, and it can be larger or smaller than the anchor. When no
/// anchor exists, the side with the most channels wins. The byte count alone is
/// ambiguous: 80,000 bytes fits both 2 channels at 200² and 8 channels at 100².
fn color_grid(
    bytes: &[u8],
    anchor: Option<usize>,
    palette: usize,
    layer: &'static str,
) -> Result<(usize, usize), MapError> {
    if let Some(anchor) = anchor {
        let plane = anchor * anchor;
        if bytes.len().is_multiple_of(plane) {
            let channels = bytes.len() / plane;
            if (1..=palette).contains(&channels) {
                return Ok((anchor, channels));
            }
            return Err(MapError::Layer {
                layer,
                reason: "must have a palette-valid channel count at the anchor side",
            });
        }
    }
    let mut best: Option<(usize, usize)> = None;
    for side in 2..=MAX_LAYER_SIDE {
        let plane = side * side;
        if !bytes.len().is_multiple_of(plane) {
            continue;
        }
        let channels = bytes.len() / plane;
        if !(1..=palette).contains(&channels) {
            continue;
        }
        let nearer = match (best, anchor) {
            (None, _) => true,
            (Some((best_side, best_channels)), Some(anchor)) => {
                side.abs_diff(anchor) < best_side.abs_diff(anchor)
                    || (side.abs_diff(anchor) == best_side.abs_diff(anchor)
                        && channels > best_channels)
            }
            (Some((_, best_channels)), None) => channels > best_channels,
        };
        if nearer {
            best = Some((side, channels));
        }
    }
    best.ok_or(MapError::Layer {
        layer,
        reason: "must have a channel-major grid interpretation",
    })
}

/// Bake side plus the native `(side, channels)` of the splat and biome layers.
type BakeResolution = (usize, Option<(usize, usize)>, Option<(usize, usize)>);

#[expect(
    clippy::cast_possible_truncation,
    reason = "the world size is bounded by MAX_WORLD_SIZE, so the density fits usize"
)]
#[expect(
    clippy::cast_sign_loss,
    reason = "the world size and texel target are positive, so the density is positive"
)]
fn bake_resolution(
    size: u32,
    topo_side: Option<usize>,
    alpha_side: Option<usize>,
    splat: Option<&[u8]>,
    biome: Option<&[u8]>,
) -> Result<BakeResolution, MapError> {
    let anchor = alpha_side.or(topo_side);
    let splat_native = splat
        .map(|bytes| color_grid(bytes, anchor, SPLAT_COLORS.len(), "splat"))
        .transpose()?;
    let biome_native = biome
        .map(|bytes| color_grid(bytes, anchor, BIOME_TINTS.len(), "biome"))
        .transpose()?;
    let native = anchor
        .unwrap_or(0)
        .max(splat_native.map_or(0, |(side, _)| side))
        .max(biome_native.map_or(0, |(side, _)| side));
    let density = (f64::from(size) / TEXEL_METRES).ceil() as usize;
    Ok((
        density.max(native).min(MAX_BAKE_SIDE),
        splat_native,
        biome_native,
    ))
}

/// Resample the height grid into a little-endian `f32` mesh.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the metre value narrows to the f32 file encoding"
)]
fn bake_mesh(height_grid: &[i16], height_side: usize) -> Vec<u8> {
    let width = height_side.min(MAX_MESH_RES);
    let taps = Taps::aligned(height_side, width, 0, width);
    let mut mesh: Vec<u8> = vec![0_u8; width * width * 4];
    mesh.par_chunks_mut(width * 4)
        .enumerate()
        .for_each(|(row, chunk)| {
            let Some(&(z, fz)) = taps.rows.get(row) else {
                return;
            };
            let bottom = (z + 1).min(height_side - 1);
            for (col, &(x, fx)) in taps.columns.iter().enumerate() {
                let right = (x + 1).min(height_side - 1);
                let mixed = mix(
                    f32::from(height_grid[z * height_side + x]),
                    f32::from(height_grid[z * height_side + right]),
                    f32::from(height_grid[bottom * height_side + x]),
                    f32::from(height_grid[bottom * height_side + right]),
                    fx,
                    fz,
                );
                let metres = (f64::from(mixed) * HEIGHT_SCALE + HEIGHT_OFFSET) as f32;
                let begin = col * 4;
                chunk[begin..begin + 4].copy_from_slice(&metres.to_le_bytes());
            }
        });
    mesh
}

/// Build terrain metadata for a mesh width and surface resolution.
#[expect(
    clippy::cast_precision_loss,
    reason = "mesh width stays below MAX_MESH_RES, exactly representable in f64"
)]
fn terrain_metadata(size: u32, width: usize, res: usize) -> TerrainMetadata {
    let half = f64::from(size) / 2.0;
    let step = f64::from(size) / (width.saturating_sub(1).max(1) as f64);
    let width_u32 = u32::try_from(width).expect("mesh width is capped at MAX_MESH_RES");
    let res_u32 = u32::try_from(res).expect("surface resolution is capped at MAX_BAKE_SIDE");
    let origin = F64InF32Range::new(-half).expect("half the world size is finite");
    let step_x = F64InF32Range::new(step).expect("the terrain step is finite");
    TerrainMetadata {
        version: 1,
        width: width_u32,
        height: width_u32,
        origin: [origin, F64InF32Range::ZERO, origin],
        step_x: [step_x, F64InF32Range::ZERO, F64InF32Range::ZERO],
        step_z: [F64InF32Range::ZERO, F64InF32Range::ZERO, step_x],
        height_encoding: HeightEncoding::Float32LeMetres,
        height_order: GridOrder::RowZColumnX,
        surface_width: res_u32,
        surface_height: res_u32,
        surface_order: GridOrder::RowZColumnX,
    }
}

/// Bake local layer bytes into a color surface and a height mesh.
///
/// Every grid length is checked before the bake copies anything, and each raw
/// layer is freed as soon as its typed grid exists. The splat and biome bytes
/// stay borrowed until the surface is painted.
pub(crate) fn bake_terrain(size: u32, mut layers: Layers) -> Result<Terrain, MapError> {
    if size == 0 || size > MAX_WORLD_SIZE {
        return Err(MapError::WorldSize {
            size,
            max: MAX_WORLD_SIZE,
        });
    }
    let Some(raw) = layers.get("height") else {
        return Err(MapError::Terrain("height layer is missing"));
    };
    grid_len_check(raw, 2, MAX_SOURCE_RES, "height")?;
    if let Some(raw) = layers.get("water") {
        grid_len_check(raw, 2, MAX_SOURCE_RES, "water")?;
    }
    let topo_side = layers
        .get("topology")
        .map(|raw| grid_len_check(raw, 4, MAX_LAYER_SIDE, "topology"))
        .transpose()?;
    let alpha_side = layers
        .get("alpha")
        .map(|raw| grid_len_check(raw, 1, MAX_LAYER_SIDE, "alpha"))
        .transpose()?;
    let (res, splat_native, biome_native) = bake_resolution(
        size,
        topo_side,
        alpha_side,
        layers.get("splat"),
        layers.get("biome"),
    )?;

    let height_raw = layers.take("height").expect("height layer checked above");
    let (height_side, height_grid) = grid_i16(&height_raw, MAX_SOURCE_RES, "height")?;
    drop(height_raw);
    let water = layers
        .take("water")
        .map(|raw| grid_i16(&raw, MAX_SOURCE_RES, "water"))
        .transpose()?;
    // The alpha layer only sets the bake side; free its bytes before the paint.
    drop(layers.take("alpha"));
    let topo = layers
        .take("topology")
        .map(|raw| grid_u32(&raw, MAX_LAYER_SIDE, "topology"))
        .transpose()?;
    let splat = match (splat_native, layers.get("splat")) {
        (Some((plane_side, channels)), Some(raw)) => Some(ChannelGrid::new(
            raw,
            plane_side,
            channels,
            SPLAT_COLORS.len(),
            "splat",
        )?),
        _ => None,
    };
    let biome = match (biome_native, layers.get("biome")) {
        (Some((plane_side, channels)), Some(raw)) => Some(ChannelGrid::new(
            raw,
            plane_side,
            channels,
            BIOME_TINTS.len(),
            "biome",
        )?),
        _ => None,
    };

    let bake = SurfaceBake {
        res,
        height_side,
        heights: &height_grid,
        topo: topo.as_ref().map(|(side, grid)| (grid.as_slice(), *side)),
        water: water.as_ref().map(|(side, grid)| (grid.as_slice(), *side)),
        splat,
        biome,
    };
    let surface = png_rgb(&bake_surface(&bake), res, res)?;
    let mesh = bake_mesh(&height_grid, height_side);
    let metadata = terrain_metadata(size, height_side.min(MAX_MESH_RES), res);
    let surface_size = (metadata.surface_width, metadata.surface_height);
    Ok(Terrain {
        metadata,
        heights: mesh,
        surface,
        surface_size,
        warnings: Vec::new(),
    })
}

/// Check the decoded world size against the demo header.
fn check_world_size(size: u32, header: &Header) -> Result<(), MapError> {
    let Some(demo) = header.level_size else {
        return Err(MapError::Terrain("demo header has no level size"));
    };
    if demo != size {
        return Err(MapError::SizeMismatch { map: size, demo });
    }
    Ok(())
}

/// Warning when nothing proves that a file is the map of the demo.
fn identity_warning(header: &Header, map_path: &Path) -> Option<String> {
    let Some(checksum) = header.checksum.as_deref().filter(|text| !text.is_empty()) else {
        return Some(
            "The demo has no map checksum, so the map file could not be verified.".to_owned(),
        );
    };
    let proven = read_map_identity(map_path).is_ok_and(|map| map.matches_checksum(checksum));
    (!proven).then(|| {
        "The map file does not match the map checksum in the demo, so the terrain can be wrong."
            .to_owned()
    })
}

/// Decode one local map, then bake matching replay terrain and decor.
///
/// # Errors
///
/// Returns [`MapError`] on unreadable map bytes, size mismatch, or bake failure.
pub fn prepare(header: &Header, map_path: &Path) -> Result<PreparedMap, MapError> {
    let (data, warning) = rayon::join(
        || decode_map(map_path),
        || identity_warning(header, map_path),
    );
    let data = data?;
    check_world_size(data.size, header)?;
    let mut terrain = bake_terrain(data.size, data.layers)?;
    terrain.warnings.extend(warning);
    let decor = select_decor(&data.placements, &mut terrain.warnings);
    Ok(PreparedMap {
        terrain: Arc::new(terrain),
        decor: decor.into(),
    })
}

#[cfg(test)]
mod tests;
