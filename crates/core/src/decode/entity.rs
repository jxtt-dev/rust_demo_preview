//! Entity message dispatch to component decoders.
//!
//! `decode_entities` routes each field number to its decoder and returns
//! `EntityParts`. Every component field is a singular sub-message: a repeated field
//! number or a field with the wrong wire type fails the decode. Unknown field
//! numbers with one of the four supported wire types are recorded in the
//! coverage report and skipped. The UID from field 1 is required.
//!
//! # Protobuf field numbers
//!
//! The Entity message comes from the game serializer. This repository has no
//! `.proto` file for it. The game build is not recorded in the repository; the
//! recorded inputs are the container version 3 (`demo/header.rs`), the prefab
//! catalog revision `carbon-aa4ff7e893e0-ec76023b1442`, and the item catalog
//! revision `carbon-items-ef6720ef` (`catalog.rs`).
//!
//! | Field | Component or output |
//! | --- | --- |
//! | 1 | `network` (`BaseNetworkable`: uid, group, prefab ID) |
//! | 2 | `transform`, `flags.entity`, `skin` (`BaseEntity`) |
//! | 3 | `player`, `affiliation`, `held_item`, `equipment`, `progression`, `misc`, `inventory`, `metabolism`, `model_state`, `flags.player` (`BasePlayer`) |
//! | 4 | `WorldItem` item projection; stat observations only |
//! | 5 | `resource` (`BaseResource`) |
//! | 6 | `building` (`BuildingBlock`) |
//! | 10 | `parent` (`ParentInfo`) |
//! | 11 | Key lock code; no contract field, skipped |
//! | 12 | `lock` (`CodeLock`) |
//! | 15 | `StorageBox` container projection; stat observations only |
//! | 16 | `held_entity` (`HeldEntity`) |
//! | 17 | `base_projectile` (`BaseProjectile`) |
//! | 22 | `LootableCorpse` container projection; stat observations only |
//! | 24 | `combat` (`BaseCombat`) |
//! | 27 | `dud_explosive` (`DudExplosive`) |
//! | 29 | `base_vehicle` (`BaseVehicle`) |
//! | 30 | `helicopter` |
//! | 44 | `motor_boat` |
//! | 45 | `io` (`IOEntity`) |
//! | 48 | `hot_air_balloon` |
//! | 49 | `sam_site` |
//! | 52 | `mini_copter` |
//! | 53 | `horse` |
//! | 61 | `modular_vehicle` |
//! | 62 | `modular_car` |
//! | 64 | `vehicle_lift` |
//! | 65 | `engine_storage` |
//! | 70 | `vehicle_module` |
//! | 84 | `train_engine` |
//! | 90 | `submarine` |
//! | 91 | `sleeping_bag_camper` |
//! | 92 | `camper_module` |
//! | 96 | `mlrs` |
//! | 99 | `snowmobile` |
//! | 102 | `cargo_plane` |
//! | 106 | `base_train` |
//! | 119 | `timed_explosive` |
//! | 122 | `attack_heli` |
//! | 123 | `attack_heli_turret` |
//! | 124 | `attack_heli_rockets` |
//! | 125 | `base_boat` |
//! | 127 | `diesel_engine` |
//! | 168 | `bike` |
//! | 169 | `diver_propulsion_vehicle` |
//! | 181 | `gun_weapon_mod` |
//! | 184 | `catapult` |
//! | 186 | `ballista` |
//! | 187 | `ballista_gun` |
//! | 188 | `battering_ram` |
//! | 194 | `ItemOwnershipAmount`; stat observations only |
//! | 207 | `base_melee` |
//! | 211 | `base_mountable` |
//! | 212 | `small_engine` |
//! | 213 | `player_boat` |
//! | 214 | `steering_wheel` |
//! | 220 | `mounted_weapon` |
//!
//! Field 3 can also supply `combat.health` through `BasePlayer.health`; see
//! [`apply_player_health`].
//!
//! The test `entity_field_numbers_fill_their_slots` sends one payload per row;
//! `entity_stat_only_fields_emit_stats` covers the four stat-only rows.
pub(super) mod base;
pub(super) mod combat;
pub(super) mod deployable;
pub(super) mod horse;
pub(super) mod io;
pub(super) mod item;
pub(super) mod player;
pub(super) mod siege;
pub(super) mod submessage;
pub(super) mod vehicle;
pub(super) mod weapon;

use self::base::{
    MISSING_UID, decode_base_entity, decode_network, decode_ownership, decode_parent_info,
};
use self::combat::decode_base_combat;
use self::deployable::{
    decode_building, decode_code_lock, decode_lootable_corpse, decode_resource, decode_storage_box,
    decode_world_item,
};
use self::horse::decode_horse;
use self::io::decode_io;
use self::player::decode_base_player;
use self::siege::{
    decode_ballista, decode_ballista_gun, decode_battering_ram, decode_catapult, decode_mlrs,
    decode_sam_site,
};
use self::vehicle::{
    decode_attack_heli, decode_attack_heli_rockets, decode_attack_heli_turret, decode_base_boat,
    decode_base_mountable, decode_base_train, decode_base_vehicle, decode_bike,
    decode_camper_module, decode_cargo_plane, decode_diesel_engine,
    decode_diver_propulsion_vehicle, decode_engine_storage, decode_helicopter,
    decode_hot_air_balloon, decode_mini_copter, decode_modular_car, decode_modular_vehicle,
    decode_motor_boat, decode_player_boat, decode_sleeping_bag_camper, decode_small_engine,
    decode_snowmobile, decode_steering_wheel, decode_submarine, decode_train_engine,
    decode_vehicle_lift, decode_vehicle_module,
};
use self::weapon::{
    decode_base_melee, decode_base_projectile, decode_dud_explosive, decode_gun_weapon_mod,
    decode_held_entity, decode_mounted_weapon, decode_timed_explosive,
};
use super::diagnostics::{DecoderSession, GapKind};
use super::fields::{SeenFields, Supplied};
use super::observation::StatPayload;
use super::partial::{PartialCombat, PartialComponents};
use crate::contract::{ComponentName, F32};
use crate::wire::{WireError, WireReader, WireType};
use std::num::NonZeroU64;

/// Decoded parts of one Entity message.
pub(super) struct EntityParts {
    pub(super) uid: NonZeroU64,
    pub(super) components: PartialComponents,
    pub(super) stats: Vec<StatPayload>,
}

/// Component sources across the packet types that write entity state.
///
/// | Packet | Components it writes |
/// | --- | --- |
/// | Entity `145` | every component in the registry; the packet is a full snapshot |
/// | Position `150` | `transform` (position and rotation), `parent` when present |
/// | Tick `155` | `transform` (position), `modelState`, `parent` |
/// | RPC `149` (`UpdateItemContainer`) | `inventory` (the supplied containers) |
/// | Flags `163` | a `flags.event`, not a component |
/// | Sync `168` | a `sync.event`, not a component |
///
/// An entity packet is authoritative for presence: a component it omits is
/// cleared. `transform` is the one exception. Movement packets (`150`, `155`)
/// own the current position and can update it between entity packets, so an
/// entity packet that omits `transform` leaves the known transform alone.
/// `parent`, `modelState`, and `inventory` are also updated by other packet
/// types, but their entity packet carries the presence bit: a parent is
/// cleared only by absence, and the player sub-messages are full values.
pub(super) fn entity_clear_list(components: &PartialComponents) -> Vec<ComponentName> {
    components
        .absent_components()
        .into_iter()
        .filter(|name| *name != ComponentName::Network && *name != ComponentName::Transform)
        .collect()
}

#[expect(
    clippy::too_many_lines,
    reason = "flat Entity field-number dispatch table"
)]
pub(super) fn decode_entities(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
) -> Result<EntityParts, WireError> {
    reader.read_fixed32()?;
    session.note_prefix();
    let mut uid: Option<NonZeroU64> = None;
    let mut components = PartialComponents::default();
    let mut stats = Vec::new();
    let mut player_health = Supplied::Absent;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                let (id, network) = decode_network(session, &mut child)?;
                uid = Some(id);
                components.network = Some(network);
            }
            2 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                let output = decode_base_entity(session, &mut child)?;
                if let Some(existing) = components.flags.as_mut() {
                    existing.entity = output.flags.entity;
                } else {
                    components.flags = Some(output.flags);
                }
                components.transform = Some(output.transform);
                components.skin = output.skin;
            }
            3 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                let output = decode_base_player(session, &mut child, t_ms, &mut stats)?;
                player_health = output.health;
                if let Some(existing) = components.flags.as_mut() {
                    existing.player = output.flags.player;
                } else {
                    components.flags = Some(output.flags);
                }
                components.inventory = output.inventory;
                components.metabolism = output.metabolism;
                components.model_state = output.model_state;
                components.player = Some(Box::new(output.player));
                components.affiliation = Some(Box::new(output.affiliation));
                components.held_item = Some(output.held_item);
                components.equipment = Some(Box::new(output.equipment));
                components.progression = Some(Box::new(output.progression));
                components.misc = Some(output.misc);
            }
            4 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                decode_world_item(session, &mut child, t_ms, &mut stats)?;
            }
            5 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.resource = Some(decode_resource(session, &mut child)?);
            }
            6 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.building = Some(decode_building(session, &mut child)?);
            }
            10 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.parent = Some(decode_parent_info(session, &mut child)?);
                session.gap(t_ms, GapKind::ParentLocalSpace);
            }
            11 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                // The key lock code has no contract field and no verified hasCode mapping.
                session.note_unsupported("Entity.field11");
                reader.skip(wire)?;
            }
            12 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.lock = Some(decode_code_lock(session, &mut child)?);
            }
            15 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                decode_storage_box(session, &mut child, t_ms, &mut stats)?;
            }
            16 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.held_entity = Some(decode_held_entity(session, &mut child)?);
            }
            17 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.base_projectile =
                    Some(Box::new(decode_base_projectile(session, &mut child)?));
            }
            22 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                decode_lootable_corpse(session, &mut child, t_ms, &mut stats)?;
            }
            24 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.combat = Some(decode_base_combat(session, &mut child, t_ms)?);
            }
            27 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.dud_explosive = Some(decode_dud_explosive(session, &mut child)?);
            }
            29 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.base_vehicle = Some(Box::new(decode_base_vehicle(session, &mut child)?));
            }
            30 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.helicopter = Some(Box::new(decode_helicopter(session, &mut child)?));
            }
            44 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.motor_boat = Some(Box::new(decode_motor_boat(session, &mut child)?));
            }
            45 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.io = Some(Box::new(decode_io(session, &mut child)?));
            }
            48 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.hot_air_balloon =
                    Some(Box::new(decode_hot_air_balloon(session, &mut child)?));
            }
            49 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.sam_site = Some(Box::new(decode_sam_site(session, &mut child)?));
            }
            52 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.mini_copter = Some(Box::new(decode_mini_copter(session, &mut child)?));
            }
            53 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.horse = Some(Box::new(decode_horse(
                    session, &mut child, t_ms, &mut stats,
                )?));
            }
            61 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.modular_vehicle = Some(decode_modular_vehicle(session, &mut child)?);
            }
            62 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.modular_car = Some(Box::new(decode_modular_car(session, &mut child)?));
            }
            64 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.vehicle_lift = Some(decode_vehicle_lift(session, &mut child)?);
            }
            65 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.engine_storage =
                    Some(Box::new(decode_engine_storage(session, &mut child)?));
            }
            70 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.vehicle_module = Some(decode_vehicle_module(session, &mut child)?);
            }
            84 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.train_engine = Some(Box::new(decode_train_engine(session, &mut child)?));
            }
            90 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.submarine = Some(Box::new(decode_submarine(session, &mut child)?));
            }
            91 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.sleeping_bag_camper =
                    Some(Box::new(decode_sleeping_bag_camper(session, &mut child)?));
            }
            92 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.camper_module =
                    Some(Box::new(decode_camper_module(session, &mut child)?));
            }
            96 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.mlrs = Some(Box::new(decode_mlrs(session, &mut child)?));
            }
            99 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.snowmobile = Some(Box::new(decode_snowmobile(session, &mut child)?));
            }
            102 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.cargo_plane = Some(Box::new(decode_cargo_plane(session, &mut child)?));
            }
            106 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.base_train = Some(Box::new(decode_base_train(session, &mut child)?));
            }
            119 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.timed_explosive =
                    Some(Box::new(decode_timed_explosive(session, &mut child)?));
            }
            122 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.attack_heli = Some(Box::new(decode_attack_heli(session, &mut child)?));
            }
            123 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.attack_heli_turret =
                    Some(Box::new(decode_attack_heli_turret(session, &mut child)?));
            }
            124 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.attack_heli_rockets =
                    Some(Box::new(decode_attack_heli_rockets(session, &mut child)?));
            }
            125 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.base_boat = Some(decode_base_boat(session, &mut child)?);
            }
            127 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.diesel_engine =
                    Some(Box::new(decode_diesel_engine(session, &mut child)?));
            }
            168 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.bike = Some(Box::new(decode_bike(session, &mut child)?));
            }
            169 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.diver_propulsion_vehicle = Some(Box::new(
                    decode_diver_propulsion_vehicle(session, &mut child)?,
                ));
            }
            181 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.gun_weapon_mod = Some(decode_gun_weapon_mod(session, &mut child)?);
            }
            184 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.catapult = Some(Box::new(decode_catapult(session, &mut child)?));
            }
            186 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.ballista = Some(Box::new(decode_ballista(session, &mut child)?));
            }
            187 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.ballista_gun = Some(Box::new(decode_ballista_gun(session, &mut child)?));
            }
            188 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.battering_ram =
                    Some(Box::new(decode_battering_ram(session, &mut child)?));
            }
            194 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                decode_ownership(session, &mut child, t_ms, &mut stats)?;
            }
            207 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.base_melee = Some(decode_base_melee(session, &mut child)?);
            }
            211 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.base_mountable =
                    Some(Box::new(decode_base_mountable(session, &mut child)?));
            }
            212 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.small_engine = Some(Box::new(decode_small_engine(session, &mut child)?));
            }
            213 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.player_boat = Some(Box::new(decode_player_boat(session, &mut child)?));
            }
            214 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.steering_wheel =
                    Some(Box::new(decode_steering_wheel(session, &mut child)?));
            }
            220 => {
                let mut child = component_child(reader, &mut seen, field, wire)?;
                components.mounted_weapon = Some(decode_mounted_weapon(session, &mut child)?);
            }
            // Every field number from the module table has an arm above; an
            // unlisted number is recorded and skipped for the four supported
            // wire types.
            _ => session.skip_unsupported_field(reader, "Entity", field, wire)?,
        }
    }
    let Some(uid) = uid else {
        return Err(reader.fail(MISSING_UID));
    };
    let mut parts = EntityParts {
        uid,
        components,
        stats,
    };
    apply_player_health(&mut parts, player_health);
    Ok(parts)
}

/// Read a component sub-message of a known Entity field.
///
/// Every known field is one length-delimited sub-message and appears at most once.
fn component_child<'a>(
    reader: &mut WireReader<'a>,
    seen: &mut SeenFields,
    field: u32,
    wire: WireType,
) -> Result<WireReader<'a>, WireError> {
    reader.expect_wire(field, wire, WireType::LengthDelimited)?;
    seen.check(field, reader)?;
    reader.submessage(false)
}

/// Fill combat health from `BasePlayer.health` when `BaseCombat` omitted health.
///
/// A `BasePlayer` can carry health without a `BaseCombat` component. A supplied
/// `BaseCombat` health wins, and the positive-infinity sentinel keeps the field
/// unknown.
fn apply_player_health(parts: &mut EntityParts, health: Supplied<F32>) {
    if health.is_absent() {
        return;
    }
    match parts.components.combat.as_mut() {
        Some(combat) if combat.health.is_absent() => combat.health = health,
        Some(_) => {}
        None => {
            parts.components.combat = Some(PartialCombat {
                state: None,
                health,
                max_health: None,
                max_health_override: None,
            });
        }
    }
}

#[cfg(test)]
mod tests;
