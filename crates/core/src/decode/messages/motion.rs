//! Packet records for entity position, player tick, and entity removal.
//!
//! `EntityPosition` is a fixed layout, not a protobuf message:
//!
//! | Offset | Field | Type |
//! | --- | --- | --- |
//! | 0 | network id | `u64` |
//! | 8 | position | 3 × `f32` |
//! | 20 | rotation | 3 × `f32` |
//! | 32 | sample time | `f32` (not decoded) |
//! | 36 | parent network id | `u64`, optional |
//!
//! `PlayerTick` and the table below use protobuf fields. Source for every field
//! number: not recorded.
//!
//! | Field | Wire type | Output |
//! | --- | --- | --- |
//! | 2 | length-delimited | `position` (`EntityPosition`-style triple sub-message) |
//! | 4 | length-delimited | `model_state` (`ModelState`) |
//! | 7 | varint | `parent` network id |

use std::num::NonZeroU64;

use super::super::diagnostics::{DecoderSession, GapKind};
use super::super::entity::player::decode_model_state;
use super::super::fields::{SeenFields, read_f32r, read_vector3};
use super::super::observation::{PositionPayload, TickPayload};
use crate::contract::{F32, ModelStateComponent};
use crate::wire::{WireError, WireReader, WireType};

/// `EntityPosition` body length without a parent id.
const POSITION_BODY_LEN: usize = 36;

/// `EntityPosition` body length with a parent id.
const POSITION_BODY_LEN_WITH_PARENT: usize = 44;

fn read_raw_triple(reader: &mut WireReader<'_>, label: &str) -> Result<[F32; 3], WireError> {
    let mut out = [F32::ZERO; 3];
    for slot in &mut out {
        *slot = read_f32r(reader, label)?;
    }
    Ok(out)
}

pub(crate) fn decode_position(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
) -> Result<(NonZeroU64, PositionPayload), WireError> {
    if reader.remaining() != POSITION_BODY_LEN
        && reader.remaining() != POSITION_BODY_LEN_WITH_PARENT
    {
        return Err(reader.fail(format!(
            "EntityPosition body must have exactly {POSITION_BODY_LEN} or {POSITION_BODY_LEN_WITH_PARENT} bytes"
        )));
    }
    let uid_off = reader.offset();
    let uid = NonZeroU64::new(reader.read_fixed64()?)
        .ok_or_else(|| reader.fail_at("EntityPosition requires nonzero network ID", uid_off))?;
    let position = read_raw_triple(reader, "EntityPosition.position")?;
    let rotation = read_raw_triple(reader, "EntityPosition.rotation")?;
    // The recorded sample time is not part of the contract; read the word without
    // interpreting it, so a non-finite value does not fail the record.
    reader.read_fixed32()?;
    let mut parent_id = None;
    if reader.remaining() > 0 {
        let parent = reader.read_fixed64()?;
        // A zero parent is an explicit parent clear, so it has no parent space.
        if parent != 0 {
            session.gap(t_ms, GapKind::PositionWithParent);
        }
        parent_id = Some(parent);
    }
    Ok((
        uid,
        PositionPayload {
            position,
            rotation,
            parent_id,
        },
    ))
}

pub(crate) fn decode_tick(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
) -> Result<TickPayload, WireError> {
    let mut position: Option<[Option<F32>; 3]> = None;
    let mut parent: Option<u64> = None;
    let mut model_state: Option<ModelStateComponent> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            2 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                position = Some(read_vector3(session, reader, "PlayerTick.position")?);
            }
            4 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                let mut child = reader.submessage(false)?;
                model_state = Some(decode_model_state(session, &mut child)?);
            }
            7 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                parent = Some(reader.read_uint64()?);
            }
            _ => session.skip_unsupported_field(reader, "PlayerTick", field, wire)?,
        }
    }
    if session.header().local_client_id.is_none_or(|id| id == 0) {
        session.gap(t_ms, GapKind::TickParent);
    }
    Ok(TickPayload {
        position,
        model_state,
        parent,
    })
}

pub(crate) fn decode_remove(reader: &mut WireReader<'_>) -> Result<(NonZeroU64, u8), WireError> {
    if reader.remaining() != 9 {
        return Err(reader.fail("Entity removal body must have exactly 9 bytes"));
    }
    let start = reader.offset();
    let uid = NonZeroU64::new(reader.read_fixed64()?)
        .ok_or_else(|| reader.fail_at("Entity removal requires a nonzero network ID", start))?;
    Ok((uid, reader.read_u8()?))
}
