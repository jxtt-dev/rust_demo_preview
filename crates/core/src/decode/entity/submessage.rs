//! Sub-messages shared by entity components: magazines, mount points, and modifiers.
//!
//! Each decoder rejects a repeated singular field, and an unknown field number is
//! recorded in the coverage report and skipped.

use super::super::diagnostics::DecoderSession;
use super::super::fields::{SeenFields, read_f32r, read_f64r, read_int32_field, read_singular};
use crate::contract::{F32, F64InF32Range, Magazine, Modifier, MountPoint, Req, U64Str};
use crate::wire::{WireError, WireReader, WireType};

pub(super) fn decode_magazine(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<Magazine, WireError> {
    let mut capacity: Option<i32> = None;
    let mut contents: Option<i32> = None;
    let mut ammo_type: Option<i32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => read_int32_field(reader, field, wire, &mut seen, &mut capacity)?,
            2 => read_int32_field(reader, field, wire, &mut seen, &mut contents)?,
            3 => read_int32_field(reader, field, wire, &mut seen, &mut ammo_type)?,
            _ => session.skip_unsupported_field(reader, "Magazine", field, wire)?,
        }
    }
    Ok(Magazine {
        capacity: Req(capacity),
        contents: Req(contents),
        ammo_type: Req(ammo_type),
    })
}

pub(super) fn decode_mount_point(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<MountPoint, WireError> {
    let mut index: Option<i32> = None;
    let mut mountable_id: Option<u64> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 | 2 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                if field == 1 {
                    // A negative index is a contract error; the decoder keeps the raw value.
                    index = Some(reader.read_int32()?);
                } else {
                    mountable_id = Some(reader.read_uint64()?);
                }
            }
            _ => session.skip_unsupported_field(reader, "BaseVehicle.MountPoint", field, wire)?,
        }
    }
    Ok(MountPoint {
        index: Req(index),
        mountable_id: Req(mountable_id.map(U64Str)),
        mountable_entity: Req::null(),
    })
}

pub(super) fn decode_modifier(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<Modifier, WireError> {
    let mut modifier_type: Option<i32> = None;
    let mut source: Option<i32> = None;
    let mut value: Option<F32> = None;
    let mut time_remaining: Option<F64InF32Range> = None;
    let mut duration: Option<F32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => read_int32_field(reader, field, wire, &mut seen, &mut modifier_type)?,
            2 => read_int32_field(reader, field, wire, &mut seen, &mut source)?,
            3 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut value,
                |reader| read_f32r(reader, "Modifier.value"),
            )?,
            4 => {
                reader.expect_wire(field, wire, WireType::Fixed64)?;
                seen.check(field, reader)?;
                time_remaining = Some(read_f64r(reader, "Modifier.timeRemaining")?);
            }
            5 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut duration,
                |reader| read_f32r(reader, "Modifier.duration"),
            )?,
            _ => {
                session.skip_unsupported_field(reader, "Modifier", field, wire)?;
            }
        }
    }
    Ok(Modifier {
        modifier_type: Req(modifier_type),
        source: Req(source),
        value: Req(value),
        time_remaining: Req(time_remaining),
        duration: Req(duration),
    })
}
