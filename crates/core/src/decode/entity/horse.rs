//! Horse component decoder.
//!
//! Fields 7, 8, and 11 are containers and modifiers. Horse containers are outside
//! the player duplicate-UID rule: item UIDs only need to be unique inside one
//! player inventory or inventory RPC.

use super::super::diagnostics::DecoderSession;
use super::super::fields::{SeenFields, check_collection_len, read_f32r};
use super::super::observation::StatPayload;
use super::item::{ItemScope, decode_item_container};
use super::submessage::decode_modifier;
use crate::contract::{Container, F32, HorseComponent, Modifier, Req, U64Str};
use crate::wire::{WireError, WireReader, WireType};

pub(super) fn decode_horse(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
    stats: &mut Vec<StatPayload>,
) -> Result<HorseComponent, WireError> {
    let mut scalars = HorseScalars::default();
    let mut equipment_container: Option<Container> = None;
    let mut storage_container: Option<Container> = None;
    let mut modifiers = Vec::new();
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 | 2 | 3 | 4 | 5 | 6 | 9 | 10 => {
                scalars.read(reader, field, wire, &mut seen)?;
            }
            7 | 8 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                let mut child = reader.submessage(false)?;
                let context = if field == 7 {
                    "Horse.equipmentContainer"
                } else {
                    "Horse.storageContainer"
                };
                let container =
                    decode_horse_container(diagnostics, &mut child, t_ms, stats, context)?;
                if field == 7 {
                    equipment_container = Some(container);
                } else {
                    storage_container = Some(container);
                }
            }
            11 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                let mut child = reader.submessage(false)?;
                decode_horse_modifiers(diagnostics, &mut child, &mut modifiers)?;
            }
            _ => diagnostics.skip_unsupported_field(reader, "Horse", field, wire)?,
        }
    }
    Ok(HorseComponent {
        stamina: Req(scalars.stamina),
        max_stamina: Req(scalars.max_stamina),
        gait: Req(scalars.gait),
        equipment_speed_mod: Req(scalars.equipment_speed_mod),
        breed_index: Req(scalars.breed_index),
        tow_entity_id: Req(scalars.tow_entity_id.map(U64Str)),
        tow_entity: Req::null(),
        equipment_container: Req(equipment_container),
        storage_container: Req(storage_container),
        num_storage_slots: Req(scalars.num_storage_slots),
        player_leading_id: Req(scalars.player_leading_id.map(U64Str)),
        player_leading_entity: Req::null(),
        modifiers,
    })
}

/// The scalar `Horse` fields, in field order.
#[derive(Default)]
struct HorseScalars {
    stamina: Option<F32>,
    max_stamina: Option<F32>,
    gait: Option<i32>,
    equipment_speed_mod: Option<F32>,
    breed_index: Option<i32>,
    tow_entity_id: Option<u64>,
    num_storage_slots: Option<i32>,
    player_leading_id: Option<u64>,
}

impl HorseScalars {
    fn read(
        &mut self,
        reader: &mut WireReader<'_>,
        field: u32,
        wire: WireType,
        seen: &mut SeenFields,
    ) -> Result<(), WireError> {
        match field {
            1 => {
                check_scalar(reader, field, wire, WireType::Fixed32, seen)?;
                self.stamina = Some(read_f32r(reader, "Horse.stamina")?);
            }
            2 => {
                check_scalar(reader, field, wire, WireType::Fixed32, seen)?;
                self.max_stamina = Some(read_f32r(reader, "Horse.maxStamina")?);
            }
            3 => {
                check_scalar(reader, field, wire, WireType::Varint, seen)?;
                self.gait = Some(reader.read_int32()?);
            }
            4 => {
                check_scalar(reader, field, wire, WireType::Fixed32, seen)?;
                self.equipment_speed_mod = Some(read_f32r(reader, "Horse.equipmentSpeedMod")?);
            }
            5 => {
                check_scalar(reader, field, wire, WireType::Varint, seen)?;
                self.breed_index = Some(reader.read_int32()?);
            }
            6 => {
                check_scalar(reader, field, wire, WireType::Varint, seen)?;
                self.tow_entity_id = Some(reader.read_uint64()?);
            }
            9 => {
                check_scalar(reader, field, wire, WireType::Varint, seen)?;
                self.num_storage_slots = Some(reader.read_int32()?);
            }
            10 => {
                check_scalar(reader, field, wire, WireType::Varint, seen)?;
                self.player_leading_id = Some(reader.read_uint64()?);
            }
            _ => {
                return Err(reader.fail(format!("unexpected Horse scalar field {field}")));
            }
        }
        Ok(())
    }
}

/// Check the wire type and the repeat rule of one scalar field.
fn check_scalar(
    reader: &WireReader<'_>,
    field: u32,
    wire: WireType,
    expected: WireType,
    seen: &mut SeenFields,
) -> Result<(), WireError> {
    reader.expect_wire(field, wire, expected)?;
    seen.check(field, reader)
}

fn decode_horse_container(
    diagnostics: &mut DecoderSession,
    child: &mut WireReader<'_>,
    t_ms: u64,
    stats: &mut Vec<StatPayload>,
    context: &'static str,
) -> Result<Container, WireError> {
    decode_item_container(
        diagnostics,
        child,
        t_ms,
        stats,
        ItemScope {
            seen_uids: None,
            context,
            include_metadata: true,
        },
    )
}

fn decode_horse_modifiers(
    diagnostics: &mut DecoderSession,
    child: &mut WireReader<'_>,
    modifiers: &mut Vec<Modifier>,
) -> Result<(), WireError> {
    while let Some((field, wire)) = child.read_key()? {
        if field == 1 {
            child.expect_wire(field, wire, WireType::LengthDelimited)?;
            check_collection_len(child, modifiers.len(), "Horse.modifiers")?;
            let mut grand = child.submessage(false)?;
            modifiers.push(decode_modifier(diagnostics, &mut grand)?);
        } else {
            diagnostics.skip_unsupported_field(child, "HorseModifiers", field, wire)?;
        }
    }
    Ok(())
}
