//! Baked color surface: channel grids and per-resolution bake inputs.

use rayon::prelude::*;

use super::map_file::MapError;
use super::palette::{
    BEACH, BIOME_TINTS, DEEP_WATER, DEFAULT_SPLAT, DIRT_LINE, FLAT_WATER, RAIL_LINE, SHALLOW_WATER,
    SPLAT_COLORS, SWAMP_WATER, topo_mask,
};
use super::{HEIGHT_OFFSET, HEIGHT_SCALE};

/// Water level above the terrain that counts as water.
///
/// Unit: metres, from the height encoding. The value is 0.15 raw height units,
/// about 0.0046 m at [`HEIGHT_SCALE`], so a cell is water when the water layer
/// sits more than that above the terrain. Whether 15 cm was intended is
/// undecided; see `docs/map-format.md`.
const WATER_DEPTH: f64 = 0.15 * HEIGHT_SCALE;
/// Soil weight where the soil shade starts to fade in, and the weight span it fades over.
const SOIL_FADE_START: f32 = 0.2;
const SOIL_FADE_SPAN: f32 = 0.4;
/// Fraction of a cell's footprint that must match a topology name for the cell to count.
const BAND_THRESHOLD: f32 = 0.5;
/// Road cells need more matching footprint than other bands, because roads are narrow.
const ROAD_THRESHOLD: f32 = 0.65;
/// Water depth in metres at which the water tint is fully deep, and the span to fully shallow.
const WATER_TINT_DEEP_M: f64 = 0.9;
const WATER_TINT_SPAN_M: f64 = 1.4;
/// Surface rows painted per parallel band. Bounds the per-band working set.
const BAND_ROWS: usize = 64;
/// Splat channels that fade a road cell toward the dirt tone.
const DIRT_CHANNEL: usize = 0;
const SAND_CHANNEL: usize = 2;

/// One channel-major color layer backing the surface bake.
pub(super) struct ChannelGrid<'a> {
    raw: &'a [u8],
    native_side: usize,
    channels: usize,
}

impl<'a> ChannelGrid<'a> {
    /// Check that `raw` holds `channels` planes of `native_side` squared cells.
    pub(super) fn new(
        raw: &'a [u8],
        native_side: usize,
        channels: usize,
        palette: usize,
        layer: &'static str,
    ) -> Result<Self, MapError> {
        let expected = native_side
            .checked_mul(native_side)
            .and_then(|plane| plane.checked_mul(channels));
        if channels == 0 || channels > palette || expected != Some(raw.len()) {
            return Err(MapError::Layer {
                layer,
                reason: "must have a channel-major grid interpretation",
            });
        }
        Ok(Self {
            raw,
            native_side,
            channels,
        })
    }
}

/// Shared surface bake inputs for one resolution.
pub(super) struct SurfaceBake<'a> {
    pub(super) res: usize,
    pub(super) height_side: usize,
    pub(super) heights: &'a [i16],
    pub(super) topo: Option<(&'a [u32], usize)>,
    pub(super) water: Option<(&'a [i16], usize)>,
    pub(super) splat: Option<ChannelGrid<'a>>,
    pub(super) biome: Option<ChannelGrid<'a>>,
}

/// Bilinear taps for rows `[start, end)` of a square grid resampled onto `res`.
pub(super) struct Taps {
    pub(super) columns: Vec<(usize, f32)>,
    pub(super) rows: Vec<(usize, f32)>,
}

impl Taps {
    #[expect(
        clippy::cast_precision_loss,
        reason = "grid indexes stay below MAX_LAYER_SIDE, exactly representable in f64"
    )]
    fn new(native: usize, res: usize, start: usize, end: usize) -> Self {
        Self::build(native, res, start, end, |index| {
            (index as f64 + 0.5) / res as f64
        })
    }

    /// Endpoint-aligned taps: cell `0` maps to sample `0` and the last cell to
    /// the last sample, so the resampled grid covers the full source extent.
    #[expect(
        clippy::cast_precision_loss,
        reason = "grid indexes stay below MAX_MESH_RES, exactly representable in f64"
    )]
    pub(super) fn aligned(native: usize, res: usize, start: usize, end: usize) -> Self {
        let last = res.saturating_sub(1).max(1);
        Self::build(native, res, start, end, |index| index as f64 / last as f64)
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "floor runs before each index cast, and the unit fraction narrows to f32"
    )]
    #[expect(
        clippy::cast_precision_loss,
        reason = "grid indexes stay below MAX_LAYER_SIDE, exactly representable in f64"
    )]
    fn build(
        native: usize,
        res: usize,
        start: usize,
        end: usize,
        position: impl Fn(usize) -> f64,
    ) -> Self {
        if native == 0 || res == 0 || end <= start {
            return Self {
                columns: Vec::new(),
                rows: Vec::new(),
            };
        }
        let last = native.saturating_sub(2).cast_signed();
        let axis = |index: usize| {
            let t = position(index) * (native as f64 - 1.0);
            let floor = (t.floor() as isize).clamp(0, last);
            (
                usize::try_from(floor).expect("clamped index is non-negative"),
                (t - floor as f64) as f32,
            )
        };
        Self {
            columns: (0..res).map(axis).collect(),
            rows: (start..end).map(axis).collect(),
        }
    }
}

/// Bilinear mix of four taps.
pub(super) fn mix(
    top_left: f32,
    top_right: f32,
    bottom_left: f32,
    bottom_right: f32,
    fx: f32,
    fz: f32,
) -> f32 {
    top_left * (1.0 - fx) * (1.0 - fz)
        + top_right * fx * (1.0 - fz)
        + bottom_left * (1.0 - fx) * fz
        + bottom_right * fx * fz
}

/// Resample rows `[start, end)` of a square grid onto `res`.
///
/// `to_float` converts one source cell to its resampled float; the conversion
/// runs per sampled cell, so no full-grid float copy is materialized. `source`
/// must hold `native * native` cells.
fn sample_band<T: Copy>(
    source: &[T],
    native: usize,
    res: usize,
    start: usize,
    end: usize,
    to_float: impl Fn(T) -> f32,
) -> Vec<f32> {
    let taps = Taps::new(native, res, start, end);
    let rows = end.saturating_sub(start);
    let mut out = vec![0.0_f32; rows * res];
    if native < 2 || res == 0 || rows == 0 {
        return out;
    }
    let sample = |index: usize| to_float(*source.get(index).expect("taps stay inside the grid"));
    for (row_out, &(iz, fz)) in out.chunks_exact_mut(res).zip(&taps.rows) {
        let bottom = (iz + 1).min(native - 1);
        for (slot, &(ix, fx)) in row_out.iter_mut().zip(&taps.columns) {
            let right = (ix + 1).min(native - 1);
            *slot = mix(
                sample(iz * native + ix),
                sample(iz * native + right),
                sample(bottom * native + ix),
                sample(bottom * native + right),
                fx,
                fz,
            );
        }
    }
    out
}

/// Per-cell topology group weights for one band.
struct TopoWeights {
    water: Vec<f32>,
    beach: Vec<f32>,
    road: Vec<f32>,
    swamp: Vec<f32>,
}

const WATER_TOPO: u32 = match topo_mask(&["ocean", "river", "lake"]) {
    Some(mask) => mask,
    None => panic!("water topology names must exist"),
};
const BEACH_TOPO: u32 = match topo_mask(&["beach", "beachside"]) {
    Some(mask) => mask,
    None => panic!("beach topology names must exist"),
};
const ROAD_TOPO: u32 = match topo_mask(&["road"]) {
    Some(mask) => mask,
    None => panic!("road topology name must exist"),
};
const SWAMP_TOPO: u32 = match topo_mask(&["swamp"]) {
    Some(mask) => mask,
    None => panic!("swamp topology name must exist"),
};
const TOPO_MASKS: [u32; 4] = [WATER_TOPO, BEACH_TOPO, ROAD_TOPO, SWAMP_TOPO];

/// Sample every topology group once for the band, sharing one grid pass.
fn topo_weights(
    topo: Option<(&[u32], usize)>,
    res: usize,
    start: usize,
    end: usize,
) -> Option<TopoWeights> {
    let (grid, native) = topo?;
    let masks = TOPO_MASKS;
    let taps = Taps::new(native, res, start, end);
    let rows = taps.rows.len();
    let count = rows * res;
    let mut out = TopoWeights {
        water: vec![0.0; count],
        beach: vec![0.0; count],
        road: vec![0.0; count],
        swamp: vec![0.0; count],
    };
    if rows == 0 || res == 0 {
        return Some(out);
    }
    // A topology layer at surface resolution keeps its exact per-cell bits.
    let exact = native == res;
    let present = |index: usize| {
        let value = grid[index];
        masks.map(|mask| f32::from(u8::from(value & mask != 0)))
    };
    for (row, &(iz, fz)) in taps.rows.iter().enumerate() {
        let bottom = (iz + 1).min(native - 1);
        for (col, &(ix, fx)) in taps.columns.iter().enumerate() {
            let right = (ix + 1).min(native - 1);
            let (top_left, top_right, bottom_left, bottom_right) = if exact {
                let exact = present((start + row) * native + col);
                (exact, exact, exact, exact)
            } else {
                (
                    present(iz * native + ix),
                    present(iz * native + right),
                    present(bottom * native + ix),
                    present(bottom * native + right),
                )
            };
            let index = row * res + col;
            out.water[index] = mix(
                top_left[0],
                top_right[0],
                bottom_left[0],
                bottom_right[0],
                fx,
                fz,
            );
            out.beach[index] = mix(
                top_left[1],
                top_right[1],
                bottom_left[1],
                bottom_right[1],
                fx,
                fz,
            );
            out.road[index] = mix(
                top_left[2],
                top_right[2],
                bottom_left[2],
                bottom_right[2],
                fx,
                fz,
            );
            out.swamp[index] = mix(
                top_left[3],
                top_right[3],
                bottom_left[3],
                bottom_right[3],
                fx,
                fz,
            );
        }
    }
    Some(out)
}

/// Resample the height rows `[start, end)` to metres.
#[expect(
    clippy::cast_possible_truncation,
    reason = "metre heights are far below the f32 range; the mesh encoding is f32"
)]
fn band_heights(start: usize, end: usize, bake: &SurfaceBake<'_>) -> Vec<f32> {
    sample_band(
        bake.heights,
        bake.height_side,
        bake.res,
        start,
        end,
        f32::from,
    )
    .into_iter()
    .map(|raw| raw * (HEIGHT_SCALE as f32) + (HEIGHT_OFFSET as f32))
    .collect()
}

/// Sample one channel-major layer into normalized per-pixel weights.
///
/// The result holds one `rows * res` plane per channel, channel-major.
fn sample_layer_weights(
    grid: &ChannelGrid<'_>,
    res: usize,
    rows: usize,
    start: usize,
    end: usize,
) -> Vec<f32> {
    let plane = grid.native_side * grid.native_side;
    let stride = rows * res;
    let mut weights: Vec<f32> = Vec::with_capacity(grid.channels * stride);
    for channel in 0..grid.channels {
        let begin = channel * plane;
        let cell = grid
            .raw
            .get(begin..begin + plane)
            .expect("a channel grid holds every channel plane");
        weights.extend(sample_band(
            cell,
            grid.native_side,
            res,
            start,
            end,
            f32::from,
        ));
    }
    let mut totals = vec![0.0_f32; stride];
    for plane_weights in weights.chunks_exact(stride) {
        for (total, weight) in totals.iter_mut().zip(plane_weights) {
            *total += weight;
        }
    }
    for plane_weights in weights.chunks_exact_mut(stride) {
        for (weight, total) in plane_weights.iter_mut().zip(&totals) {
            if *total > 0.0 {
                *weight /= *total;
            }
        }
    }
    weights
}

/// Paint the splat base color and record soil for dirt paths.
fn apply_splat(
    band_rgb: &mut [[f32; 3]],
    dirt: &mut [f32],
    weights: &[f32],
    channels: usize,
    stride: usize,
) {
    let weight = |channel: usize, index: usize| {
        *weights
            .get(channel * stride + index)
            .expect("weights hold one plane per channel")
    };
    for (index, (slot, entry)) in band_rgb.iter_mut().zip(dirt.iter_mut()).enumerate() {
        let mut blended = [0.0_f32; 3];
        let mut total = 0.0_f32;
        for channel in 0..channels {
            let color = SPLAT_COLORS
                .get(channel)
                .expect("splat channels are validated against the palette");
            let channel_weight = weight(channel, index);
            total += channel_weight;
            blended[0] += channel_weight * color[0];
            blended[1] += channel_weight * color[1];
            blended[2] += channel_weight * color[2];
        }
        // All-zero weights keep the default grass tone instead of painting black.
        if total > 0.0 {
            *slot = blended;
        }
        let mut soil = weight(DIRT_CHANNEL, index);
        if channels > SAND_CHANNEL {
            soil += weight(SAND_CHANNEL, index);
        }
        *entry = ((soil - SOIL_FADE_START) / SOIL_FADE_SPAN).clamp(0.0, 1.0);
    }
}

/// Multiply the band color by the biome tint.
fn apply_biome(band_rgb: &mut [[f32; 3]], weights: &[f32], channels: usize, stride: usize) {
    for (index, slot) in band_rgb.iter_mut().enumerate() {
        let mut blended = [0.0_f32; 3];
        let mut total = 0.0_f32;
        for channel in 0..channels {
            let color = BIOME_TINTS
                .get(channel)
                .expect("biome channels are validated against the palette");
            let channel_weight = *weights
                .get(channel * stride + index)
                .expect("weights hold one plane per channel");
            total += channel_weight;
            blended[0] += channel_weight * color[0];
            blended[1] += channel_weight * color[1];
            blended[2] += channel_weight * color[2];
        }
        // All-zero weights keep the untinted color instead of painting black.
        if total > 0.0 {
            slot[0] *= blended[0];
            slot[1] *= blended[1];
            slot[2] *= blended[2];
        }
    }
}

/// Blend splat and biome layers into base colors plus soil.
fn band_base_colors(start: usize, end: usize, bake: &SurfaceBake<'_>) -> (Vec<[f32; 3]>, Vec<f32>) {
    let res = bake.res;
    let rows = end.saturating_sub(start);
    let stride = rows * res;
    let mut band_rgb = vec![DEFAULT_SPLAT; stride];
    let mut dirt = vec![0.0_f32; stride];
    if let Some(grid) = bake.splat.as_ref() {
        let weights = sample_layer_weights(grid, res, rows, start, end);
        apply_splat(&mut band_rgb, &mut dirt, &weights, grid.channels, stride);
    }
    if let Some(grid) = bake.biome.as_ref() {
        let weights = sample_layer_weights(grid, res, rows, start, end);
        apply_biome(&mut band_rgb, &weights, grid.channels, stride);
    }
    (band_rgb, dirt)
}

/// Paint water from topology weights and the water level grid.
#[expect(
    clippy::cast_possible_truncation,
    reason = "level is clamped to [0, 1]; narrowing is defined rounding"
)]
fn paint_water(
    colors: &mut [[f32; 3]],
    heights: &[f32],
    topo: Option<&TopoWeights>,
    start: usize,
    end: usize,
    bake: &SurfaceBake<'_>,
) -> Vec<bool> {
    let res = bake.res;
    let rows = end.saturating_sub(start);
    let mut water_mask = topo.map_or_else(
        || vec![false; rows * res],
        |topo| {
            topo.water
                .iter()
                .map(|weight| *weight > BAND_THRESHOLD)
                .collect()
        },
    );
    if let Some((grid, native_side)) = bake.water {
        let wband = sample_band(grid, native_side, res, start, end, f32::from);
        for (index, sample) in wband.iter().enumerate() {
            let middle = heights[index];
            let level_depth = f64::from(*sample) * HEIGHT_SCALE + HEIGHT_OFFSET - f64::from(middle);
            if level_depth > WATER_DEPTH {
                water_mask[index] = true;
            }
            if water_mask[index] {
                let level =
                    ((WATER_TINT_DEEP_M - level_depth) / WATER_TINT_SPAN_M).clamp(0.0, 1.0) as f32;
                let slot = &mut colors[index];
                slot[0] = DEEP_WATER[0] + (SHALLOW_WATER[0] - DEEP_WATER[0]) * level;
                slot[1] = DEEP_WATER[1] + (SHALLOW_WATER[1] - DEEP_WATER[1]) * level;
                slot[2] = DEEP_WATER[2] + (SHALLOW_WATER[2] - DEEP_WATER[2]) * level;
            }
        }
    } else {
        for (slot, is_water) in colors.iter_mut().zip(&water_mask) {
            if *is_water {
                *slot = FLAT_WATER;
            }
        }
    }
    water_mask
}

/// Threshold one topology group into a per-pixel mask.
fn threshold(
    weights: Option<&TopoWeights>,
    group: fn(&TopoWeights) -> &Vec<f32>,
    value: f32,
) -> Vec<bool> {
    weights.map_or_else(Vec::new, |weights| {
        group(weights)
            .iter()
            .map(|weight| *weight > value)
            .collect()
    })
}

/// Tint beach pixels.
fn tint_beach(colors: &mut [[f32; 3]], beach: &[bool]) {
    for (slot, is_beach) in colors.iter_mut().zip(beach) {
        if *is_beach {
            *slot = BEACH;
        }
    }
}

/// Blend road pixels between rail and dirt tones.
fn tint_road(colors: &mut [[f32; 3]], road: &[bool], dirt: &[f32]) {
    for ((slot, is_road), amount) in colors.iter_mut().zip(road).zip(dirt) {
        if *is_road {
            slot[0] = RAIL_LINE[0] + (DIRT_LINE[0] - RAIL_LINE[0]) * amount;
            slot[1] = RAIL_LINE[1] + (DIRT_LINE[1] - RAIL_LINE[1]) * amount;
            slot[2] = RAIL_LINE[2] + (DIRT_LINE[2] - RAIL_LINE[2]) * amount;
        }
    }
}

/// Tint swamp water pixels.
fn tint_swamp(colors: &mut [[f32; 3]], swamp: &[bool], water_mask: &[bool]) {
    for ((slot, is_swamp), is_water) in colors.iter_mut().zip(swamp).zip(water_mask) {
        if *is_swamp && *is_water {
            *slot = SWAMP_WATER;
        }
    }
}

/// Shade surface rows `[start, end)` into the band chunk.
#[expect(
    clippy::cast_possible_truncation,
    reason = "channels are clamped to the byte range; fractional truncation is the defined quantization"
)]
#[expect(
    clippy::cast_sign_loss,
    reason = "channels are clamped to the byte range"
)]
fn shade_band(chunk: &mut [u8], start: usize, end: usize, bake: &SurfaceBake<'_>) {
    let rows = end.saturating_sub(start);
    let topo = topo_weights(bake.topo, bake.res, start, end);
    let heights = if bake.water.is_some() {
        band_heights(start, end, bake)
    } else {
        Vec::new()
    };
    let (mut colors, dirt) = band_base_colors(start, end, bake);
    let water_mask = paint_water(&mut colors, &heights, topo.as_ref(), start, end, bake);
    let beach = threshold(topo.as_ref(), |topo| &topo.beach, BAND_THRESHOLD);
    tint_beach(&mut colors, &beach);
    let road = threshold(topo.as_ref(), |topo| &topo.road, ROAD_THRESHOLD);
    tint_road(&mut colors, &road, &dirt);
    let swamp = threshold(topo.as_ref(), |topo| &topo.swamp, BAND_THRESHOLD);
    tint_swamp(&mut colors, &swamp, &water_mask);
    debug_assert_eq!(colors.len(), rows * bake.res);
    for (out, pixel) in chunk.as_chunks_mut::<3>().0.iter_mut().zip(&colors) {
        for (byte, value) in out.iter_mut().zip(pixel) {
            *byte = value.clamp(0.0, 255.0) as u8;
        }
    }
}

/// Bake the resampled color surface as raw RGB rows.
pub(super) fn bake_surface(bake: &SurfaceBake<'_>) -> Vec<u8> {
    let res = bake.res;
    let mut surface = vec![0_u8; res * res * 3];
    let band_bytes = res * 3 * BAND_ROWS;
    surface
        .par_chunks_mut(band_bytes)
        .enumerate()
        .for_each(|(band, chunk)| {
            let start = band * BAND_ROWS;
            shade_band(chunk, start, (start + BAND_ROWS).min(res), bake);
        });
    surface
}

#[cfg(test)]
mod tests;
