//! Base player, metabolism, and model state decoders.
//!
//! `BasePlayer` is the only message that supplies the player identity and the player
//! flag mask. It carries at most one of each singular field: inventory, metabolism,
//! and model state are sub-messages. A present sub-message is stored even when all of
//! its fields are empty, and `decode_entities` reports which sub-messages arrived.

use super::super::diagnostics::{DecoderSession, GapKind};
use super::super::fields::{
    SeenFields, Supplied, read_f32r, read_health, read_int32_field, read_text, read_uint32_field,
    read_uint64_field, read_vector3,
};
use super::super::observation::StatPayload;
use super::super::partial::{PartialFlags, PartialInventory, PartialMetabolism};
use super::item::decode_player_inventory;
use crate::contract::{
    AffiliationComponent, EquipmentComponent, F32, HeldItemComponent, I64Str, ItemUid,
    MiscComponent, ModelStateComponent, PlayerComponent, ProgressionComponent, Req, SteamId,
    U64Str,
};
use crate::wire::{WireError, WireReader, WireType};

pub(super) fn decode_metabolism(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
) -> Result<PartialMetabolism, WireError> {
    let mut metabolism = PartialMetabolism::default();
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => metabolism.health = Some(read_metabolism_value(reader, field, wire, &mut seen)?),
            2 => metabolism.calories = Some(read_metabolism_value(reader, field, wire, &mut seen)?),
            3 => {
                metabolism.hydration = Some(read_metabolism_value(reader, field, wire, &mut seen)?);
            }
            4 => {
                metabolism.heartrate = Some(read_metabolism_value(reader, field, wire, &mut seen)?);
            }
            5 => {
                metabolism.temperature =
                    Some(read_metabolism_value(reader, field, wire, &mut seen)?);
            }
            6 => metabolism.poison = Some(read_metabolism_value(reader, field, wire, &mut seen)?),
            7 => {
                metabolism.radiation_level =
                    Some(read_metabolism_value(reader, field, wire, &mut seen)?);
            }
            8 => metabolism.wetness = Some(read_metabolism_value(reader, field, wire, &mut seen)?),
            9 => {
                metabolism.dirtyness = Some(read_metabolism_value(reader, field, wire, &mut seen)?);
            }
            10 => metabolism.oxygen = Some(read_metabolism_value(reader, field, wire, &mut seen)?),
            11 => {
                metabolism.bleeding = Some(read_metabolism_value(reader, field, wire, &mut seen)?);
            }
            12 => {
                metabolism.radiation_poisoning =
                    Some(read_metabolism_value(reader, field, wire, &mut seen)?);
            }
            13 => metabolism.comfort = Some(read_metabolism_value(reader, field, wire, &mut seen)?),
            14 => {
                metabolism.pending_health =
                    Some(read_metabolism_value(reader, field, wire, &mut seen)?);
            }
            15 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                metabolism.changed_mask = Some(reader.read_uint32()?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "PlayerMetabolism", field, wire)?,
        }
    }
    diagnostics.gap(t_ms, GapKind::Metabolism);
    Ok(metabolism)
}

fn read_metabolism_value(
    reader: &mut WireReader<'_>,
    field: u32,
    wire: WireType,
    seen: &mut SeenFields,
) -> Result<F32, WireError> {
    reader.expect_wire(field, wire, WireType::Fixed32)?;
    seen.check(field, reader)?;
    let label = match field {
        1 => "PlayerMetabolism.health",
        2 => "PlayerMetabolism.calories",
        3 => "PlayerMetabolism.hydration",
        4 => "PlayerMetabolism.heartrate",
        5 => "PlayerMetabolism.temperature",
        6 => "PlayerMetabolism.poison",
        7 => "PlayerMetabolism.radiationLevel",
        8 => "PlayerMetabolism.wetness",
        9 => "PlayerMetabolism.dirtyness",
        10 => "PlayerMetabolism.oxygen",
        11 => "PlayerMetabolism.bleeding",
        12 => "PlayerMetabolism.radiationPoisoning",
        13 => "PlayerMetabolism.comfort",
        14 => "PlayerMetabolism.pendingHealth",
        _ => "PlayerMetabolism",
    };
    read_f32r(reader, label)
}

pub(super) struct BasePlayerOutput {
    pub(super) inventory: Option<Box<PartialInventory>>,
    pub(super) metabolism: Option<PartialMetabolism>,
    pub(super) model_state: Option<ModelStateComponent>,
    pub(super) player: PlayerComponent,
    pub(super) affiliation: AffiliationComponent,
    pub(super) held_item: HeldItemComponent,
    pub(super) equipment: EquipmentComponent,
    pub(super) progression: ProgressionComponent,
    pub(super) misc: MiscComponent,
    pub(super) flags: PartialFlags,
    /// Supplied health. `Null` is the positive-infinity sentinel (unknown).
    pub(super) health: Supplied<F32>,
}

pub(crate) fn decode_model_state(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<ModelStateComponent, WireError> {
    let mut water_level: Option<F32> = None;
    let mut look_dir: Option<[Option<F32>; 3]> = None;
    let mut flags: Option<i32> = None;
    let mut pose_type: Option<i32> = None;
    let mut velocity: Option<[Option<F32>; 3]> = None;
    let mut ladder_type: Option<i32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            4 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                water_level = Some(read_f32r(reader, "ModelState.waterLevel")?);
            }
            10 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                look_dir = Some(read_vector3(diagnostics, reader, "ModelState.lookDir")?);
            }
            13 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                velocity = Some(read_vector3(diagnostics, reader, "ModelState.velocity")?);
            }
            11 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                flags = Some(reader.read_int32()?);
            }
            12 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                pose_type = Some(reader.read_int32()?);
            }
            14 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                ladder_type = Some(reader.read_int32()?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "ModelState", field, wire)?,
        }
    }
    Ok(ModelStateComponent {
        water_level: Req(water_level),
        look_dir: Req(look_dir),
        flags: Req(flags),
        pose_type: Req(pose_type),
        velocity: Req(velocity),
        ladder_type: Req(ladder_type),
    })
}

pub(super) fn decode_base_player(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
    stats: &mut Vec<StatPayload>,
) -> Result<BasePlayerOutput, WireError> {
    let mut fields = BasePlayerFields::default();
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                fields.name = Some(read_text(reader, "BasePlayer.name")?);
            }
            3 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                let mut child = reader.submessage(false)?;
                fields.inventory = Some(decode_player_inventory(
                    diagnostics,
                    &mut child,
                    t_ms,
                    stats,
                )?);
            }
            4 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                let mut child = reader.submessage(false)?;
                fields.metabolism = Some(decode_metabolism(diagnostics, &mut child, t_ms)?);
            }
            6 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                let mut child = reader.submessage(false)?;
                fields.model_state = Some(decode_model_state(diagnostics, &mut child)?);
            }
            29 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                fields.respawn = Some(read_text(reader, "BasePlayer.respawn")?);
            }
            9 | 40 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                if field == 9 {
                    fields.health =
                        match read_health(diagnostics, reader, t_ms, "BasePlayer.health")? {
                            Some(value) => Supplied::Value(value),
                            None => Supplied::Null,
                        };
                } else {
                    fields.mortar = Some(read_f32r(reader, "BasePlayer.mortarCooldown")?);
                }
            }
            2 => read_uint64_field(reader, field, wire, &mut seen, &mut fields.steam)?,
            7 => read_int32_field(reader, field, wire, &mut seen, &mut fields.flags)?,
            8 => read_uint64_field(reader, field, wire, &mut seen, &mut fields.held)?,
            22 => read_uint64_field(reader, field, wire, &mut seen, &mut fields.mounted)?,
            23 => read_uint64_field(reader, field, wire, &mut seen, &mut fields.team)?,
            24 => read_uint32_field(reader, field, wire, &mut seen, &mut fields.underwear)?,
            30 => read_int32_field(reader, field, wire, &mut seen, &mut fields.bags)?,
            31 => read_uint64_field(reader, field, wire, &mut seen, &mut fields.clan)?,
            33 => read_int32_field(reader, field, wire, &mut seen, &mut fields.shelter)?,
            36 => read_int32_field(reader, field, wire, &mut seen, &mut fields.bbs)?,
            _ => diagnostics.skip_unsupported_field(reader, "BasePlayer", field, wire)?,
        }
    }
    Ok(finish_base_player(fields))
}

#[derive(Default)]
struct BasePlayerFields {
    name: Option<String>,
    steam: Option<u64>,
    inventory: Option<PartialInventory>,
    metabolism: Option<PartialMetabolism>,
    model_state: Option<ModelStateComponent>,
    flags: Option<i32>,
    held: Option<u64>,
    health: Supplied<F32>,
    mounted: Option<u64>,
    team: Option<u64>,
    underwear: Option<u32>,
    respawn: Option<String>,
    bags: Option<i32>,
    clan: Option<u64>,
    shelter: Option<i32>,
    bbs: Option<i32>,
    mortar: Option<F32>,
}

fn finish_base_player(fields: BasePlayerFields) -> BasePlayerOutput {
    BasePlayerOutput {
        inventory: fields.inventory.map(Box::new),
        metabolism: fields.metabolism,
        model_state: fields.model_state,
        player: PlayerComponent {
            steam_id: Req(fields.steam.map(SteamId)),
            name: Req(fields.name),
        },
        affiliation: AffiliationComponent {
            clan_id: Req(fields.clan.map(|clan| I64Str(clan.cast_signed()))),
            team_id: Req(fields.team.map(U64Str)),
        },
        held_item: HeldItemComponent {
            item_uid: Req(fields.held.map(ItemUid)),
        },
        equipment: EquipmentComponent {
            mounted_id: Req(fields.mounted.map(U64Str)),
            mounted_entity: Req::null(),
            underwear: Req(fields.underwear),
            respawn_id: Req(fields.respawn),
        },
        progression: ProgressionComponent {
            bag_count: Req(fields.bags),
            shelter_count: Req(fields.shelter),
            bbs_count: Req(fields.bbs),
        },
        misc: MiscComponent {
            mortar_cooldown: Req(fields.mortar),
        },
        // `BasePlayer` carries only the player mask. `decode_entities` keeps an
        // entity mask that `BaseEntity` supplied.
        flags: PartialFlags {
            entity: None,
            player: fields.flags,
        },
        health: fields.health,
    }
}
