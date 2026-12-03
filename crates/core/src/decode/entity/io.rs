//! IO slot decoders.
//!
//! Three fields repeat by design: `IOEntity.inputs` (field 1) and
//! `IOEntity.outputs` (field 2) each hold `IOConnection` slots, and
//! `IOConnection.points` (field 6) holds `LineVec` points. Every other field is
//! singular. The slot index is the position of the connection in its input or
//! output list.

use super::super::diagnostics::DecoderSession;
use super::super::fields::{
    SeenFields, check_collection_len, read_f32r, read_text, read_vector3, read_vector4,
};
use crate::contract::{F32, IoComponent, IoSlot, Req, U64Str};
use crate::wire::{WireError, WireReader, WireType};

pub(super) fn decode_io(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<IoComponent, WireError> {
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                check_collection_len(reader, inputs.len(), "IOEntity.inputs")?;
                let mut child = reader.submessage(false)?;
                let slot = inputs.len() as u64;
                inputs.push(decode_io_connection(diagnostics, &mut child, slot)?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                check_collection_len(reader, outputs.len(), "IOEntity.outputs")?;
                let mut child = reader.submessage(false)?;
                let slot = outputs.len() as u64;
                outputs.push(decode_io_connection(diagnostics, &mut child, slot)?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "IOEntity", field, wire)?,
        }
    }
    Ok(IoComponent { inputs, outputs })
}

fn decode_io_connection(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    slot: u64,
) -> Result<IoSlot, WireError> {
    let mut nice_name: Option<String> = None;
    let mut raw_type: Option<i32> = None;
    let mut connected_id: Option<u64> = None;
    let mut connected_to_slot: Option<i32> = None;
    let mut in_use: Option<bool> = None;
    let mut points: Vec<Option<[Option<F32>; 4]>> = Vec::new();
    let mut colour: Option<i32> = None;
    let mut thickness: Option<F32> = None;
    let mut origin: Option<[Option<F32>; 3]> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                nice_name = Some(read_text(reader, "IOConnection.niceName")?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                raw_type = Some(reader.read_int32()?);
            }
            3 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                connected_id = Some(reader.read_uint64()?);
            }
            4 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                connected_to_slot = Some(reader.read_int32()?);
            }
            5 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                in_use = Some(reader.read_bool()?);
            }
            6 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                check_collection_len(reader, points.len(), "IOConnection.points")?;
                points.push(decode_io_line_point(diagnostics, reader)?);
            }
            7 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                colour = Some(reader.read_int32()?);
            }
            9 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                thickness = Some(read_f32r(reader, "IOConnection.thickness")?);
            }
            11 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                origin = Some(read_vector3(diagnostics, reader, "IOConnection.origin")?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "IOConnection", field, wire)?,
        }
    }
    Ok(IoSlot {
        slot,
        nice_name: Req(nice_name),
        raw_type: Req(raw_type),
        connected_id: Req(connected_id.map(U64Str)),
        connected_entity: Req::null(),
        connected_to_slot: Req(connected_to_slot),
        in_use: Req(in_use),
        colour: Req(colour),
        thickness: Req(thickness),
        origin: Req(origin),
        points,
    })
}

/// One line point. `None` when the point message carried no vector.
fn decode_io_line_point(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<Option<[Option<F32>; 4]>, WireError> {
    let mut child = reader.submessage(false)?;
    let mut point = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = child.read_key()? {
        if field == 1 {
            child.expect_wire(field, wire, WireType::LengthDelimited)?;
            seen.check(field, &child)?;
            point = Some(read_vector4(diagnostics, &mut child, "IOConnection.point")?);
        } else {
            diagnostics.skip_unsupported_field(&mut child, "IOConnection.LineVec", field, wire)?;
        }
    }
    Ok(point)
}
