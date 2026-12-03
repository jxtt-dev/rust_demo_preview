//! Effect records: `EffectData` payloads that name a pooled effect and its placement.
//!
//! Source for every field number: not recorded.
//!
//! | Field | Wire type | Output |
//! | --- | --- | --- |
//! | 1 | varint | `effect_type` |
//! | 2 | varint | `pooled_string_id` (required) |
//! | 3 | varint | `number` |
//! | 4 | length-delimited | `origin` vector |
//! | 5 | length-delimited | `normal` vector |
//! | 6 | fixed32 | `scale` |
//! | 7 | varint | `target_id` |
//! | 8 | varint | `bone` |
//! | 9 | varint | `source_steam_id` |
//! | 10 | fixed32 | `distance_override` |
//! | 11 | varint | boolean with no contract field; recorded as unsupported |
//! | 12 | varint | `source_entity_id` |

use super::super::diagnostics::DecoderSession;
use super::super::fields::{SeenFields, read_f32r, read_vector3};
use super::super::observation::FxPayload;
use crate::catalog::pooled_string;
use crate::contract::F32;
use crate::wire::{WireError, WireReader, WireType};

#[derive(Debug, Default)]
struct EffectFields {
    pooled_string_id: Option<u32>,
    effect_type: Option<u32>,
    number: Option<u32>,
    origin: Option<[Option<F32>; 3]>,
    normal: Option<[Option<F32>; 3]>,
    scale: Option<F32>,
    target_id: Option<u64>,
    bone: Option<u32>,
    source_steam_id: Option<u64>,
    distance_override: Option<F32>,
    source_entity_id: Option<u64>,
}

pub(crate) fn decode_effect(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<FxPayload, WireError> {
    let mut parts = EffectFields::default();
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        apply_effect_field(session, reader, &mut parts, &mut seen, field, wire)?;
    }
    finish_effect(reader, &parts)
}

fn apply_effect_field(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    parts: &mut EffectFields,
    seen: &mut SeenFields,
    field: u32,
    wire: WireType,
) -> Result<(), WireError> {
    match field {
        1 => {
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            parts.effect_type = Some(reader.read_uint32()?);
        }
        2 => {
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            parts.pooled_string_id = Some(reader.read_uint32()?);
        }
        3 => {
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            parts.number = Some(reader.read_uint32()?);
        }
        4 => {
            reader.expect_wire(field, wire, WireType::LengthDelimited)?;
            seen.check(field, reader)?;
            parts.origin = Some(read_vector3(session, reader, "EffectData.origin")?);
        }
        5 => {
            reader.expect_wire(field, wire, WireType::LengthDelimited)?;
            seen.check(field, reader)?;
            parts.normal = Some(read_vector3(session, reader, "EffectData.normal")?);
        }
        6 => {
            reader.expect_wire(field, wire, WireType::Fixed32)?;
            seen.check(field, reader)?;
            parts.scale = Some(read_f32r(reader, "EffectData.scale")?);
        }
        7 => {
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            parts.target_id = Some(reader.read_uint64()?);
        }
        8 => {
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            parts.bone = Some(reader.read_uint32()?);
        }
        9 => {
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            parts.source_steam_id = Some(reader.read_uint64()?);
        }
        10 => {
            reader.expect_wire(field, wire, WireType::Fixed32)?;
            seen.check(field, reader)?;
            parts.distance_override = Some(read_f32r(reader, "EffectData.distanceOverride")?);
        }
        11 => {
            // The boolean has no contract field and no verified meaning.
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            reader.read_bool()?;
            session.note_unsupported_field("EffectData", field);
        }
        12 => {
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            parts.source_entity_id = Some(reader.read_uint64()?);
        }
        _ => session.skip_unsupported_field(reader, "EffectData", field, wire)?,
    }
    Ok(())
}

fn finish_effect(reader: &WireReader<'_>, parts: &EffectFields) -> Result<FxPayload, WireError> {
    let Some(pooled_string_id) = parts.pooled_string_id else {
        return Err(reader.fail("EffectData requires pooledStringId"));
    };
    Ok(FxPayload {
        pooled_string_id,
        pooled_string_name: pooled_string(pooled_string_id).map(str::to_owned),
        effect_type: parts.effect_type,
        number: parts.number,
        target_id: parts.target_id,
        origin: parts.origin,
        normal: parts.normal,
        scale: parts.scale,
        bone: parts.bone,
        source_steam_id: parts.source_steam_id,
        distance_override: parts.distance_override,
        source_entity_id: parts.source_entity_id,
    })
}
