//! Rail vehicle decoders: train engine and base train.
//!
//! Every field is singular; a repeated field number fails the decode.

use super::super::super::diagnostics::DecoderSession;
use super::super::super::fields::{
    SeenFields, read_bool_field, read_f32r, read_int32_field, read_singular, read_uint64_field,
};
use crate::contract::{BaseTrainComponent, F32, Req, TrainEngineComponent, U64Str};
use crate::wire::{WireError, WireReader, WireType};

pub(in crate::decode::entity) fn decode_train_engine(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<TrainEngineComponent, WireError> {
    let mut throttle_setting: Option<i32> = None;
    let mut fuel_storage_id: Option<u64> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                throttle_setting = Some(reader.read_int32()?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                fuel_storage_id = Some(reader.read_uint64()?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "TrainEngine", field, wire)?,
        }
    }
    Ok(TrainEngineComponent {
        throttle_setting: Req(throttle_setting),
        fuel_storage_id: Req(fuel_storage_id.map(U64Str)),
        fuel_storage_entity: Req::null(),
    })
}

pub(in crate::decode::entity) fn decode_base_train(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<BaseTrainComponent, WireError> {
    let mut time: Option<F32> = None;
    let mut front_bogie_y_rot: Option<F32> = None;
    let mut rear_bogie_y_rot: Option<F32> = None;
    let mut front_coupling_id: Option<u64> = None;
    let mut front_coupling_to_front: Option<bool> = None;
    let mut rear_coupling_id: Option<u64> = None;
    let mut rear_coupling_to_front: Option<bool> = None;
    let mut loot_type_index: Option<i32> = None;
    let mut loot_percent: Option<F32> = None;
    let mut item_storage_id: Option<u64> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut time,
                |reader| read_f32r(reader, "BaseTrain.time"),
            )?,
            2 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut front_bogie_y_rot,
                |reader| read_f32r(reader, "BaseTrain.frontBogieYRot"),
            )?,
            3 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut rear_bogie_y_rot,
                |reader| read_f32r(reader, "BaseTrain.rearBogieYRot"),
            )?,
            9 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut loot_percent,
                |reader| read_f32r(reader, "BaseTrain.lootPercent"),
            )?,
            4 => read_uint64_field(reader, field, wire, &mut seen, &mut front_coupling_id)?,
            5 => read_bool_field(reader, field, wire, &mut seen, &mut front_coupling_to_front)?,
            6 => read_uint64_field(reader, field, wire, &mut seen, &mut rear_coupling_id)?,
            7 => read_bool_field(reader, field, wire, &mut seen, &mut rear_coupling_to_front)?,
            8 => read_int32_field(reader, field, wire, &mut seen, &mut loot_type_index)?,
            10 => read_uint64_field(reader, field, wire, &mut seen, &mut item_storage_id)?,
            _ => diagnostics.skip_unsupported_field(reader, "BaseTrain", field, wire)?,
        }
    }
    Ok(BaseTrainComponent {
        time: Req(time),
        front_bogie_y_rot: Req(front_bogie_y_rot),
        rear_bogie_y_rot: Req(rear_bogie_y_rot),
        front_coupling_id: Req(front_coupling_id.map(U64Str)),
        front_coupling_entity: Req::null(),
        front_coupling_to_front: Req(front_coupling_to_front),
        rear_coupling_id: Req(rear_coupling_id.map(U64Str)),
        rear_coupling_entity: Req::null(),
        rear_coupling_to_front: Req(rear_coupling_to_front),
        loot_type_index: Req(loot_type_index),
        loot_percent: Req(loot_percent),
        item_storage_id: Req(item_storage_id.map(U64Str)),
        item_storage_entity: Req::null(),
    })
}
