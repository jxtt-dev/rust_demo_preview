//! Ground points of a recording: plants, ores, resting objects, foundations,
//! and the feet of players.

use std::sync::LazyLock;

use rustc_hash::FxHashMap;
use serde::Deserialize;

use super::feet::{Feet, PLAYER_PREFAB};
use super::landmarks::MARKER;
use crate::catalog::PREFABS_JSON;
use crate::terrain::map_file::MapError;
use crate::wire::{WireError, WireReader, WireType};

/// Packet types that carry ground points.
const ENTITIES: u8 = 145;
const RPC: u8 = 149;
const POSITION: u8 = 150;
const TICK: u8 = 155;
/// Method ID of the RPC that lists every tree and bush of the map.
const TREE_LIST_METHOD: u32 = 2_644_606_552;
/// Method ID of the RPC with a new model state of one player. Its arguments are
/// the fields of `ModelState`.
const MODEL_STATE_METHOD: u32 = 1_779_218_792;
/// RPC prefix: `u64` target and `u32` method.
const RPC_PREFIX: usize = 12;
/// Entity prefix word.
const ENTITY_PREFIX: usize = 4;
/// Prefab folders whose objects the game places exactly on the ground.
const GROUND_FOLDERS: [&str; 2] = [
    "assets/bundled/prefabs/autospawn/resource/",
    "assets/bundled/prefabs/autospawn/collectable/",
];
/// Objects that players or the game put on the ground, with the height of their
/// origin above it in metres. Learned from the maps of the local recordings:
/// at least 94% of them lie within 0.15 m of this height, except for the last
/// five kinds, which people also place inside buildings.
const RESTING: [(&str, f32); 14] = [
    ("assets/prefabs/misc/junkpile/", 0.0),
    ("assets/content/props/roadsigns/", 0.0),
    ("assets/prefabs/plants/", 0.0),
    (
        "assets/prefabs/io/electric/generators/powergrid_powerline_io.static.prefab",
        0.0,
    ),
    (
        "assets/prefabs/deployable/small stash/small_stash_deployed.prefab",
        0.0,
    ),
    (
        "assets/prefabs/deployable/barricades/barricade.concrete.prefab",
        0.0,
    ),
    (
        "assets/prefabs/deployable/barricades/barricade.stone.prefab",
        0.0,
    ),
    (
        "assets/prefabs/deployable/barricades/barricade.cover.wood_double.prefab",
        -0.08,
    ),
    (
        "assets/prefabs/building/legacy.shelter.wood/legacy.shelter.wood.deployed.prefab",
        -0.2,
    ),
    (
        "assets/prefabs/deployable/sleeping bag/sleepingbag_leather_deployed.prefab",
        0.0,
    ),
    (
        "assets/prefabs/misc/summer_dlc/beach_towel/beachtowel.deployed.prefab",
        0.0,
    ),
    (
        "assets/prefabs/deployable/oil refinery/refinery_small_deployed.prefab",
        0.0,
    ),
    ("assets/prefabs/deployable/landmine/landmine.prefab", 0.0),
    (
        "assets/prefabs/misc/item drop/item_drop_backpack.prefab",
        0.0,
    ),
];
const FOUNDATIONS: [&str; 2] = [
    "assets/prefabs/building core/foundation/foundation.prefab",
    "assets/prefabs/building core/foundation.triangle/foundation.triangle.prefab",
];
/// Typical height of a foundation top above the ground in metres; the median
/// of 4,318 foundations on a known map.
const FOUNDATION_HEIGHT: f32 = 1.15;
/// Largest ground height in metres that the map format can store.
const MAX_HEIGHT: f32 = 500.0;
/// Most ground points that one recording can add.
const MAX_POINTS: usize = 2_000_000;

/// Climate zone, numbered like the map's biome channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Biome {
    Arid = 0,
    Temperate = 1,
    Tundra = 2,
    Arctic = 3,
    Jungle = 4,
}

/// One point on the ground in native metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Ground {
    pub(super) x: f32,
    pub(super) z: f32,
    pub(super) height: f32,
    /// Climate zone, when the object names one.
    pub(super) biome: Option<Biome>,
    /// True for a plant that grows in a forest.
    pub(super) forest: bool,
    pub(super) source: Source,
}

/// What a ground point comes from, which decides how far it is trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub(super) enum Source {
    /// Entry of the tree list. Its position is rounded to about a metre.
    Plant = 0,
    /// Plant, ore, or collectable near the recorder, with its exact position.
    Object = 1,
    /// Building foundation, whose ground height is an estimate.
    Foundation = 2,
    /// Object that rests on the ground, or on something else.
    Resting = 3,
    /// Feet of a standing player, on the ground or on something else.
    Feet = 4,
    /// Map marker of a vending machine. It says nothing about the ground, but
    /// a known pattern of them gives the place of a monument.
    Marker = 5,
}

impl Source {
    /// True when the point can also lie above the ground.
    pub(super) fn can_be_raised(self) -> bool {
        matches!(self, Self::Resting | Self::Feet)
    }
}

/// What a prefab says about the ground below it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Kind {
    biome: Option<Biome>,
    forest: bool,
    source: Source,
    /// Height of the object above the ground in metres.
    raised: f32,
}

#[derive(Deserialize)]
struct PrefabPaths {
    prefabs: FxHashMap<String, PrefabPath>,
}

#[derive(Deserialize)]
struct PrefabPath {
    #[serde(default)]
    path: String,
}

/// Classify one prefab path, or `None` when it says nothing about the ground.
fn classify(path: &str) -> Option<Kind> {
    if FOUNDATIONS.contains(&path) {
        return Some(Kind {
            biome: None,
            forest: false,
            source: Source::Foundation,
            raised: FOUNDATION_HEIGHT,
        });
    }
    if path == MARKER {
        return Some(Kind {
            biome: None,
            forest: false,
            source: Source::Marker,
            raised: 0.0,
        });
    }
    if let Some((_, raised)) = RESTING.iter().find(|(start, _)| path.starts_with(start)) {
        return Some(Kind {
            biome: None,
            forest: false,
            source: Source::Resting,
            raised: *raised,
        });
    }
    let name = GROUND_FOLDERS
        .iter()
        .find_map(|folder| path.strip_prefix(folder))?;
    let folder = name.split('/').next().unwrap_or(name);
    // Crystals and loot also lie in caves.
    if matches!(folder, "crystals" | "loot") {
        return None;
    }
    let has = |word: &str| folder.contains(word);
    let biome = if has("arctic") || has("_snow") {
        Some(Biome::Arctic)
    } else if has("tundra") {
        Some(Biome::Tundra)
    } else if has("arid") || has("_sand") {
        Some(Biome::Arid)
    } else if has("jungle") || has("tropical") || has("vine") {
        Some(Biome::Jungle)
    } else if has("temp") {
        Some(Biome::Temperate)
    } else {
        None
    };
    Some(Kind {
        biome,
        forest: has("_forest") && !has("forestside"),
        source: Source::Object,
        raised: 0.0,
    })
}

/// Kinds of all prefabs. Reading the catalog takes longer than a short
/// recording, so it happens once.
static KINDS: LazyLock<Result<FxHashMap<u32, Kind>, String>> = LazyLock::new(ground_kinds);

fn ground_kinds() -> Result<FxHashMap<u32, Kind>, String> {
    let file: PrefabPaths =
        serde_json::from_str(PREFABS_JSON).map_err(|error| format!("prefab catalog: {error}"))?;
    Ok(file
        .prefabs
        .iter()
        .filter_map(|(id, prefab)| Some((id.parse().ok()?, classify(&prefab.path)?)))
        .collect())
}

/// Value of an IEEE 754 half-precision number.
fn half_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = i32::from(bits >> 10 & 0x1f);
    let fraction = f32::from(bits & 0x3ff) / 1024.0;
    let magnitude = match exponent {
        0 => fraction * 2.0_f32.powi(-14),
        31 => f32::INFINITY,
        _ => (1.0 + fraction) * 2.0_f32.powi(exponent - 15),
    };
    sign * magnitude
}

/// One object as a packet describes it.
struct Placed {
    network_id: u64,
    prefab_id: u32,
    position: [f32; 3],
}

/// True for a point on the map with a height that the map format can store.
pub(super) fn inside(half: f32, point: &Ground) -> bool {
    point.x.abs() < half && point.z.abs() < half && point.height.abs() < MAX_HEIGHT
}

/// Collects one point per network ID, and the feet of players.
pub(super) struct Collector {
    half: f32,
    kinds: &'static FxHashMap<u32, Kind>,
    points: FxHashMap<u64, Ground>,
    feet: Feet,
}

impl Collector {
    /// Empty collector for a map of `world` metres.
    pub(super) fn new(world: u32) -> Result<Self, MapError> {
        Ok(Self {
            half: world as f32 / 2.0,
            kinds: KINDS
                .as_ref()
                .map_err(|error| MapError::Recording(error.clone()))?,
            points: FxHashMap::default(),
            feet: Feet::default(),
        })
    }

    /// Read one packet. A packet that does not decode is left out; the export
    /// reports it.
    pub(super) fn packet(&mut self, raw_type: u8, body: &[u8]) {
        let _ = match raw_type {
            POSITION => {
                self.feet.position(body);
                Ok(())
            }
            TICK => self.feet.tick(body),
            RPC => match body.split_at_checked(RPC_PREFIX) {
                Some((prefix, body)) if prefix[8..] == TREE_LIST_METHOD.to_le_bytes() => {
                    self.tree_list(body)
                }
                Some((prefix, body)) if prefix[8..] == MODEL_STATE_METHOD.to_le_bytes() => {
                    let player = u64::from_le_bytes(*prefix.first_chunk().expect("12 bytes"));
                    self.feet.model_state(player, body)
                }
                _ => Ok(()),
            },
            ENTITIES => match body.get(ENTITY_PREFIX..) {
                Some(body) => self.entity(body),
                None => Ok(()),
            },
            _ => Ok(()),
        };
    }

    /// All ground points. The fixed order keeps the output identical between
    /// runs.
    pub(super) fn finish(self) -> Vec<Ground> {
        let mut points: Vec<(u64, Ground)> = self.points.into_iter().collect();
        points.sort_unstable_by_key(|(network_id, _)| *network_id);
        let mut points: Vec<Ground> = points.into_iter().map(|(_, point)| point).collect();
        points.extend(
            self.feet
                .finish()
                .into_iter()
                .filter(|point| inside(self.half, point)),
        );
        points
    }

    fn add(&mut self, placed: &Placed, kind: Kind, exact: bool) {
        let [x, height, z] = placed.position;
        let point = Ground {
            x,
            z,
            height: height - kind.raised,
            biome: kind.biome,
            forest: kind.forest,
            source: kind.source,
        };
        // The list also names plants on islands outside the map.
        if !inside(self.half, &point) || self.points.len() >= MAX_POINTS {
            return;
        }
        if exact {
            self.points.insert(placed.network_id, point);
        } else {
            self.points.entry(placed.network_id).or_insert(point);
        }
    }

    /// Add one entry of the tree list. An unknown plant is still ground.
    fn add_tree(&mut self, tree: &Placed) {
        let known = self.kinds.get(&tree.prefab_id);
        let kind = Kind {
            biome: known.and_then(|kind| kind.biome),
            forest: known.is_some_and(|kind| kind.forest),
            source: Source::Plant,
            raised: 0.0,
        };
        self.add(tree, kind, false);
    }

    /// Read one tree-list message in either known form.
    ///
    /// Until late 2026 field 1 repeats one message per plant. Later builds
    /// write columns: prefab table, network ID steps, prefab indexes, packed
    /// half-precision positions, and scales.
    fn tree_list(&mut self, body: &[u8]) -> Result<(), WireError> {
        let mut message = WireReader::new(body);
        let mut table: Vec<u32> = Vec::new();
        let mut ids: Vec<u64> = Vec::new();
        let mut indexes: Vec<u32> = Vec::new();
        let mut packed: &[u8] = &[];
        while let Some((field, wire)) = message.read_key()? {
            match (field, wire) {
                (1, WireType::LengthDelimited) => {
                    let mut entry = message.submessage(false)?;
                    if let Some(tree) = tree_entry(&mut entry)? {
                        self.add_tree(&tree);
                    }
                }
                (1, WireType::Varint) => table.push(message.read_uint32()?),
                (2, WireType::Varint) => {
                    let step = message.read_uint64()?;
                    ids.push(ids.last().unwrap_or(&0).wrapping_add(step));
                }
                (3, WireType::Varint) => indexes.push(message.read_uint32()?),
                (4, WireType::LengthDelimited) => {
                    let length = message.read_uint32()?;
                    packed = message.read_slice(length as usize)?;
                }
                _ => message.skip(wire)?,
            }
        }
        for ((network_id, index), bytes) in ids.iter().zip(&indexes).zip(packed.as_chunks::<6>().0)
        {
            let Some(prefab_id) = table.get(*index as usize) else {
                continue;
            };
            let axis = |at: usize| half_to_f32(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
            self.add_tree(&Placed {
                network_id: *network_id,
                prefab_id: *prefab_id,
                position: [axis(0), axis(2), axis(4)],
            });
        }
        Ok(())
    }

    /// Read one entity packet, and keep it when its prefab stands on the ground.
    fn entity(&mut self, body: &[u8]) -> Result<(), WireError> {
        let mut message = WireReader::new(body).with_zero_terminated(true);
        let mut found: Option<(u64, u32, Kind)> = None;
        let mut position = None;
        while let Some((field, wire)) = message.read_key()? {
            match (field, wire) {
                (1, WireType::LengthDelimited) => {
                    let (network_id, prefab_id) = network_facts(&mut message.submessage(false)?)?;
                    if prefab_id == PLAYER_PREFAB {
                        return self.feet.entity(network_id, message);
                    }
                    let Some(kind) = self.kinds.get(&prefab_id) else {
                        return Ok(());
                    };
                    found = Some((network_id, prefab_id, *kind));
                }
                (2, WireType::LengthDelimited) => {
                    let mut base = message.submessage(false)?;
                    while let Some((field, wire)) = base.read_key()? {
                        if (field, wire) == (1, WireType::LengthDelimited) {
                            position = Some(vector(&mut base.submessage(false)?)?);
                        } else {
                            base.skip(wire)?;
                        }
                    }
                }
                // A parented object has a local position.
                (10, WireType::LengthDelimited) => return Ok(()),
                _ => message.skip(wire)?,
            }
        }
        if let (Some((network_id, prefab_id, kind)), Some(position)) = (found, position) {
            self.add(
                &Placed {
                    network_id,
                    prefab_id,
                    position,
                },
                kind,
                true,
            );
        }
        Ok(())
    }
}

fn network_facts(message: &mut WireReader<'_>) -> Result<(u64, u32), WireError> {
    let (mut network_id, mut prefab_id) = (0, 0);
    while let Some((field, wire)) = message.read_key()? {
        match (field, wire) {
            (1, WireType::Varint) => network_id = message.read_uint64()?,
            (3, WireType::Varint) => prefab_id = message.read_uint32()?,
            _ => message.skip(wire)?,
        }
    }
    Ok((network_id, prefab_id))
}

pub(super) fn vector(message: &mut WireReader<'_>) -> Result<[f32; 3], WireError> {
    let mut out = [0.0; 3];
    while let Some((field, wire)) = message.read_key()? {
        match (field, wire) {
            (1..=3, WireType::Fixed32) => out[field as usize - 1] = message.read_float32()?,
            _ => message.skip(wire)?,
        }
    }
    Ok(out)
}

/// One plant of the older list form.
fn tree_entry(entry: &mut WireReader<'_>) -> Result<Option<Placed>, WireError> {
    let (mut network_id, mut prefab_id) = (0, 0);
    let mut position = None;
    while let Some((field, wire)) = entry.read_key()? {
        match (field, wire) {
            (1, WireType::Varint) => network_id = entry.read_uint64()?,
            (2, WireType::Varint) => prefab_id = entry.read_uint32()?,
            (3, WireType::LengthDelimited) => {
                let mut axes = entry.submessage(false)?;
                let mut out = [0.0; 3];
                while let Some((field, wire)) = axes.read_key()? {
                    match (field, wire) {
                        (1..=3, WireType::Varint) => {
                            let Ok(bits) = u16::try_from(axes.read_uint32()?) else {
                                return Ok(None);
                            };
                            out[field as usize - 1] = half_to_f32(bits);
                        }
                        _ => axes.skip(wire)?,
                    }
                }
                position = Some(out);
            }
            _ => entry.skip(wire)?,
        }
    }
    Ok(position.map(|position| Placed {
        network_id,
        prefab_id,
        position,
    }))
}

#[cfg(test)]
mod tests;
