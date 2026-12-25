//! Approximate terrain rebuilt from the recording itself.
//!
//! A demo does not contain its map. It does contain the position of every tree
//! and bush of the whole map, because the server sends that list to each
//! client. Near the recorder it also has ores, collectables, buildings, objects
//! that lie on the ground, and the feet of players. This module fits a height
//! grid through these points and paints it by the biome of the plants.
//!
//! [`GroundSurvey`] holds the points. Recordings of the same map can add to one
//! survey, because plants grow at other places after a server restart.
//!
//! The result is a stand-in for a map that cannot be found, and it is always
//! marked as approximate. Nothing is made up: it has no roads, rivers, or decor,
//! and only the monuments whose exact place the recording gives ([`landmarks`]).

#![expect(
    clippy::cast_precision_loss,
    reason = "grid sides, cell indexes, and world sizes are far below 2^23"
)]

mod feet;
mod fit;
mod landmarks;
mod samples;
mod store;

use std::path::Path;
use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::demo::{DemoError, DemoReader, Header, RecordSlice, read_header, scan_demo_bytes};
use crate::limits::MAX_WORLD_SIZE;

use self::fit::{Coverage, Point};
use self::landmarks::Landmark;
use self::samples::{Biome, Collector, Ground, Source};
use super::bake::bake_terrain;
use super::map_file::{Layers, MapError};
use super::{HEIGHT_OFFSET, HEIGHT_SCALE, PreparedMap, map_key};

/// Start of the bake warning that marks an approximate terrain.
///
/// The viewer looks for this text in the manifest warnings to label the map.
pub const APPROXIMATE_TERRAIN_MARK: &str = "Approximate terrain:";

/// Fewest entries of the tree list that show the whole map. With fewer, only
/// the ground near the recorded players is known.
const MIN_PLANTS: usize = 500;
/// Fewest points of any kind that are worth a surface.
const MIN_GROUND_POINTS: usize = 200;
/// Side of the squares in metres that keep one point per source.
const SQUARE: f32 = 0.5;
/// Most points of one survey.
const MAX_SURVEY_POINTS: usize = 2_000_000;

/// Weight of a foundation, whose height above the ground varies by a metre.
const FOUNDATION_WEIGHT: f32 = 0.05;
/// A player or a resting object counts as ground when it is at most this far
/// above the surface, in metres. Higher ones stand on something. Lower ones
/// always count, because nothing stands below the ground.
const STEP_UP: f32 = 1.0;
/// Selection rounds. Each one follows paths that lead away from known ground.
const SELECTIONS: usize = 2;
/// Distance to a foundation in metres where feet can stand on its floor.
const FLOOR_REACH: f32 = 3.0;
/// Fit tension without a tree list. It keeps unknown land from overshooting.
const SPARSE_TENSION: f32 = 0.3;

/// Largest grid side. Equal to the mesh side that the bake keeps.
const MAX_SIDE: usize = 1025;
/// Smallest grid side.
const MIN_SIDE: usize = 129;
/// Smallest useful distance between grid points in metres.
const MIN_STEP_METRES: f64 = 2.0;

/// Distance without any plant, in metres, that counts as open sea when it
/// reaches the map border.
const SEA_GAP_METRES: f32 = 120.0;
/// Distance from the last plant where the sea floor starts to fall, its slope,
/// and its largest depth. Fitted to the maps that the accuracy check used.
const SHORE_METRES: f32 = 70.0;
const SEA_SLOPE: f32 = 0.15;
const SEA_DEPTH: f32 = 10.0;
/// Grid distance between the points that hold the sea floor down.
const SEA_POINT_STRIDE: usize = 8;

/// Ground below this height in metres is painted as beach.
const BEACH_HEIGHT: f32 = 1.5;
/// Distance to a forest plant, in metres, that is painted as forest floor.
const FOREST_REACH: f32 = 10.0;

/// Splat channels: snow, sand, grass, and forest floor.
const SNOW: usize = 1;
const SAND: usize = 2;
const GRASS: usize = 4;
const FOREST: usize = 5;
const SPLAT_CHANNELS: usize = 8;
const BIOME_CHANNELS: usize = 5;

/// Ground points of one map from any number of its recordings.
#[derive(Debug, Clone)]
pub struct GroundSurvey {
    /// [`map_key`] of the map, so points of another map cannot mix in.
    key: String,
    world: u32,
    /// Lowest point per source and square.
    points: FxHashMap<(Source, i32, i32), Ground>,
}

impl GroundSurvey {
    /// Empty survey of the map that a demo header names.
    ///
    /// # Errors
    ///
    /// Returns [`MapError`] when the header has no usable map size.
    pub fn new(header: &Header) -> Result<Self, MapError> {
        Ok(Self {
            key: map_key(header),
            world: world_size(header)?,
            points: FxHashMap::default(),
        })
    }

    /// Add the ground points of a recording, up to `until_ms` when it is set.
    ///
    /// The tree list is in the first records, so the start of a recording is
    /// enough for a picture of the whole map.
    ///
    /// # Errors
    ///
    /// Returns [`MapError`] when the demo cannot be read or is on another map.
    pub fn add_recording(&mut self, demo: &Path, until_ms: Option<u64>) -> Result<(), MapError> {
        let mut reader = DemoReader::open(demo).map_err(recording_error)?;
        self.check(reader.header())?;
        let mut collector = Collector::new(self.world)?;
        let mut buffer = Vec::new();
        while let Some(record) = reader
            .next_record_into(&mut buffer)
            .map_err(recording_error)?
        {
            if until_ms.is_some_and(|until| record.t_ms > until) {
                break;
            }
            collector.packet(record.raw_type, record.body);
        }
        self.add(collector.finish());
        Ok(())
    }

    /// Add the ground points of a whole recording that is already in memory.
    ///
    /// # Errors
    ///
    /// Fails for the same reasons as [`GroundSurvey::add_recording`].
    pub fn add_bytes(&mut self, demo: &[u8]) -> Result<(), MapError> {
        let (header, records) = scan_demo_bytes(demo).map_err(recording_error)?;
        self.check(&header)?;
        self.add_records(demo, &records)
    }

    fn add_records(&mut self, demo: &[u8], records: &[RecordSlice]) -> Result<(), MapError> {
        let mut collector = Collector::new(self.world)?;
        for record in records {
            collector.packet(record.raw_type, &demo[record.body_start..record.body_end]);
        }
        self.add(collector.finish());
        Ok(())
    }

    fn check(&self, header: &Header) -> Result<(), MapError> {
        if map_key(header) == self.key {
            Ok(())
        } else {
            Err(MapError::Terrain("the recording is on another map"))
        }
    }

    /// Keep the lowest point per source and square, so the order of the
    /// recordings does not matter.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a map position in half metres is far inside the i32 range"
    )]
    fn add(&mut self, ground: Vec<Ground>) {
        for point in ground {
            let square = |at: f32| (at / SQUARE).floor() as i32;
            let key = (point.source, square(point.x), square(point.z));
            let order = |point: &Ground| [point.height, point.x, point.z];
            if let Some(known) = self.points.get_mut(&key) {
                if order(&point) < order(known) {
                    *known = point;
                }
            } else if self.points.len() < MAX_SURVEY_POINTS {
                self.points.insert(key, point);
            }
        }
    }

    /// Points in a fixed order, which keeps the output identical between runs.
    fn ground(&self) -> Vec<Ground> {
        let mut points: Vec<_> = self.points.iter().collect();
        points.sort_unstable_by_key(|(key, _)| **key);
        points.into_iter().map(|(_, point)| *point).collect()
    }

    /// Build the approximate map.
    ///
    /// # Errors
    ///
    /// Returns [`MapError`] when the survey holds too few ground points.
    pub fn build(&self) -> Result<PreparedMap, MapError> {
        build(self.world, &self.ground())
    }
}

/// Build an approximate map from one recording.
///
/// The whole demo is read once, because objects and players that the recorder
/// meets later improve the ground around them.
///
/// # Errors
///
/// Returns [`MapError`] when the demo cannot be read, its header has no map
/// size, or it holds too few ground points.
pub fn approximate_map(demo: &Path) -> Result<PreparedMap, MapError> {
    let header = read_header(demo).map_err(recording_error)?;
    let mut survey = GroundSurvey::new(&header)?;
    survey.add_recording(demo, None)?;
    survey.build()
}

/// [`approximate_map`] for a recording that is already in memory.
///
/// # Errors
///
/// Fails for the same reasons as [`approximate_map`].
pub fn approximate_map_from_bytes(demo: &[u8]) -> Result<PreparedMap, MapError> {
    let (header, records) = scan_demo_bytes(demo).map_err(recording_error)?;
    let mut survey = GroundSurvey::new(&header)?;
    survey.add_records(demo, &records)?;
    survey.build()
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "map_err passes the error by value"
)]
fn recording_error(error: DemoError) -> MapError {
    MapError::Recording(error.to_string())
}

/// World size that the header names.
fn world_size(header: &Header) -> Result<u32, MapError> {
    match header.level_size {
        None => Err(MapError::Terrain("demo header has no level size")),
        Some(size) if size == 0 || size > MAX_WORLD_SIZE => Err(MapError::WorldSize {
            size,
            max: MAX_WORLD_SIZE,
        }),
        Some(size) => Ok(size),
    }
}

/// Grid side for a world size: a power of two plus one.
fn grid_side(world: u32) -> usize {
    let mut side = MAX_SIDE;
    while side > MIN_SIDE && f64::from(world) / ((side - 1) as f64) < MIN_STEP_METRES {
        side = side.div_ceil(2);
    }
    side
}

fn build(world: u32, points: &[Ground]) -> Result<PreparedMap, MapError> {
    let landmarks = landmarks::locate(points);
    let ground: Vec<Ground> = points
        .iter()
        .filter(|point| point.source != Source::Marker)
        .copied()
        .collect();
    if ground.len() < MIN_GROUND_POINTS {
        return Err(MapError::Terrain(
            "the recording holds too few trees, objects, and players to rebuild the ground",
        ));
    }
    let plants = ground
        .iter()
        .filter(|point| point.source == Source::Plant)
        .count();
    let whole_map = plants >= MIN_PLANTS;
    let side = grid_side(world);
    let known = ground.len();
    let ground = [
        ground,
        landmarks.iter().flat_map(Landmark::ground).collect(),
    ]
    .concat();
    let heights = fit_heights(world, side, &ground, whole_map);
    let mut layers = Layers::default();
    let raw: Vec<u8> = heights
        .iter()
        .flat_map(|metres| raw_height(*metres).to_le_bytes())
        .collect();
    layers.insert("height", raw);
    let sea = raw_height(0.0).to_le_bytes();
    layers.insert("water", sea.repeat(side * side));
    // The alpha layer fixes the grid side of the paint layers.
    layers.insert("alpha", vec![u8::MAX; side * side]);
    let (splat, biome) = paint(world, side, &heights, &ground);
    layers.insert("splat", splat);
    layers.insert("biome", biome);
    let mut terrain = bake_terrain(world, layers)?;
    let reach = if whole_map {
        "Heights between plants are estimates."
    } else {
        "The recording has no tree list, so only the ground near the recorded players is known, and \
         the rest of the map is a guess."
    };
    let monuments = if landmarks.is_empty() {
        "monuments"
    } else {
        "most monuments"
    };
    terrain.warnings = vec![format!(
        "{APPROXIMATE_TERRAIN_MARK} the map file was not found, so the ground was rebuilt from {known} \
         trees, objects, and player positions in the recording. {reach} Roads, rivers, rocks, and \
         {monuments} are missing."
    )];
    if !landmarks.is_empty() {
        let names: Vec<&str> = landmarks.iter().map(|landmark| landmark.name).collect();
        terrain.warnings.push(format!(
            "The recording gives the exact place of these monuments through their vending machine \
             markers: {}. They show only when their models are installed.",
            names.join(", ")
        ));
    }
    Ok(PreparedMap {
        terrain: Arc::new(terrain),
        decor: landmarks.iter().map(Landmark::placement).collect(),
    })
}

/// Stored map height for a height in metres.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the value is clamped to the i16 range before the cast"
)]
fn raw_height(metres: f32) -> i16 {
    ((f64::from(metres) - HEIGHT_OFFSET) / HEIGHT_SCALE)
        .round()
        .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
}

/// Distance between grid points in metres.
fn grid_step(world: u32, side: usize) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the grid step needs no more than f32 precision"
    )]
    let step = (f64::from(world) / ((side - 1) as f64)) as f32;
    step
}

/// Ground point in grid coordinates.
fn grid_point(world: u32, step: f32, ground: &Ground) -> Point {
    let half = world as f32 / 2.0;
    Point {
        column: (ground.x + half) / step,
        row: (ground.z + half) / step,
        height: ground.height,
        weight: if ground.source == Source::Foundation {
            FOUNDATION_WEIGHT
        } else {
            1.0
        },
    }
}

/// Points by square, to find out if one lies near a place.
struct Nearby {
    reach: f32,
    squares: FxHashMap<(i32, i32), Vec<(f32, f32)>>,
}

impl Nearby {
    fn new<'a>(reach: f32, points: impl Iterator<Item = &'a Ground>) -> Self {
        let mut nearby = Self {
            reach,
            squares: FxHashMap::default(),
        };
        for point in points {
            let square = nearby.square(point);
            let places = nearby.squares.entry(square).or_default();
            places.push((point.x, point.z));
        }
        nearby
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "a map position in metres is far inside the i32 range"
    )]
    fn square(&self, point: &Ground) -> (i32, i32) {
        let square = |at: f32| (at / self.reach).floor() as i32;
        (square(point.x), square(point.z))
    }

    /// True when a point lies within the reach.
    fn has(&self, place: &Ground) -> bool {
        let (column, row) = self.square(place);
        (column - 1..=column + 1)
            .flat_map(|column| (row - 1..=row + 1).map(move |row| (column, row)))
            .filter_map(|square| self.squares.get(&square))
            .flatten()
            .any(|(x, z)| (place.x - x).hypot(place.z - z) <= self.reach)
    }
}

/// Points that hold the open sea below zero.
fn sea_floor(side: usize, step: f32, known: &[Point]) -> Vec<Point> {
    let coverage = Coverage::new(side, step, known);
    let sea = coverage.border_region(SEA_GAP_METRES);
    let mut points = Vec::new();
    for row in (0..side).step_by(SEA_POINT_STRIDE) {
        for column in (0..side).step_by(SEA_POINT_STRIDE) {
            let cell = row * side + column;
            if sea[cell] {
                let fall = (coverage.distance[cell] - SHORE_METRES) * SEA_SLOPE;
                points.push(Point {
                    column: column as f32,
                    row: row as f32,
                    height: -fall.min(SEA_DEPTH),
                    weight: 1.0,
                });
            }
        }
    }
    points
}

/// Fit the ground through the sure points, then add the feet and resting
/// objects that fit it.
fn fit_heights(world: u32, side: usize, ground: &[Ground], whole_map: bool) -> Vec<f32> {
    let step = grid_step(world, side);
    let place = |ground: &Ground| grid_point(world, step, ground);
    let is_floor = |point: &&Ground| point.source == Source::Foundation;
    let floors = Nearby::new(FLOOR_REACH, ground.iter().filter(is_floor));
    // Feet close to a foundation can stand on a floor.
    let raised: Vec<Point> = ground
        .iter()
        .filter(|point| match point.source {
            Source::Feet => !floors.has(point),
            source => source.can_be_raised(),
        })
        .map(place)
        .collect();
    let mut points: Vec<Point> = ground
        .iter()
        .filter(|point| !point.source.can_be_raised())
        .map(place)
        .collect();
    let tension = if whole_map { 0.0 } else { SPARSE_TENSION };
    if whole_map {
        points.extend(sea_floor(side, step, &points));
    } else if points.is_empty() {
        points.clone_from(&raised);
    }
    if raised.is_empty() {
        return fit::fit(side, &points, tension);
    }
    // The selection needs less detail than the result.
    let coarse = side.div_ceil(2);
    let fixed = points.len();
    for _ in 0..SELECTIONS {
        let halved: Vec<Point> = points.iter().map(|point| point.scaled(0.5)).collect();
        let surface = fit::fit(coarse, &halved, tension);
        points.truncate(fixed);
        points.extend(raised.iter().filter(|point| {
            let surface = fit::sample(coarse, &surface, point.scaled(0.5));
            point.height - surface < STEP_UP
        }));
    }
    fit::fit(side, &points, tension)
}

/// Splat and biome layers from the nearest plant that names a biome.
fn paint(world: u32, side: usize, heights: &[f32], ground: &[Ground]) -> (Vec<u8>, Vec<u8>) {
    let step = grid_step(world, side);
    let plants: Vec<(Biome, bool)> = ground
        .iter()
        .filter_map(|point| Some((point.biome?, point.forest)))
        .collect();
    let points: Vec<Point> = ground
        .iter()
        .filter(|point| point.biome.is_some())
        .map(|point| grid_point(world, step, point))
        .collect();
    let coverage = Coverage::new(side, step, &points);
    let cells = side * side;
    let mut splat = vec![vec![0.0_f32; cells]; SPLAT_CHANNELS];
    let mut biome = vec![vec![0.0_f32; cells]; BIOME_CHANNELS];
    for (cell, height) in heights.iter().enumerate() {
        // Without any known plant the whole map is painted as grass.
        let (kind, forest) = plants
            .get(coverage.nearest[cell] as usize)
            .copied()
            .unwrap_or((Biome::Temperate, false));
        biome[kind as usize][cell] = 1.0;
        let wooded = forest && coverage.distance[cell] <= FOREST_REACH;
        let shares: &[(usize, f32)] = match kind {
            Biome::Arctic if *height < BEACH_HEIGHT => &[(SNOW, 0.5), (SAND, 0.5)],
            Biome::Arctic => &[(SNOW, 1.0)],
            _ if *height < BEACH_HEIGHT => &[(SAND, 1.0)],
            _ if wooded => &[(FOREST, 1.0)],
            Biome::Arid => &[(SAND, 0.65), (GRASS, 0.35)],
            Biome::Temperate => &[(GRASS, 1.0)],
            Biome::Tundra => &[(GRASS, 0.85), (SNOW, 0.15)],
            Biome::Jungle => &[(FOREST, 0.7), (GRASS, 0.3)],
        };
        for (channel, share) in shares {
            splat[*channel][cell] = *share;
        }
    }
    (to_layer(side, splat, 1), to_layer(side, biome, 4))
}

/// Soften the plane edges and store the weights as bytes.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a weight is between 0 and 1, so the byte value is in range"
)]
fn to_layer(side: usize, planes: Vec<Vec<f32>>, passes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(planes.len() * side * side);
    for mut plane in planes {
        // An unused channel stays zero under a blur.
        if plane.iter().any(|weight| *weight > 0.0) {
            for _ in 0..passes {
                plane = fit::neighbour_mean(side, &fit::neighbour_mean(side, &plane));
            }
        }
        out.extend(plane.iter().map(|weight| (weight * 255.0).round() as u8));
    }
    out
}

#[cfg(test)]
mod tests;
