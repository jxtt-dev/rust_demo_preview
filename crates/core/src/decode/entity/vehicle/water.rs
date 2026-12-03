//! Watercraft decoders: motorboat, base boat, submarine, player boat, and diver
//! propulsion vehicle.
//!
//! `PlayerBoat.whitelistUsers` (field 4) repeats by design. Every other field is
//! singular.

use super::super::super::diagnostics::DecoderSession;
use super::super::super::fields::{
    SeenFields, check_collection_len, read_f32r, read_int32_field, read_link_fields, read_singular,
    read_text, read_uint64_field, read_vector3,
};
use crate::contract::{
    BaseBoatComponent, DiverPropulsionVehicleComponent, F32, MotorBoatComponent,
    PlayerBoatComponent, Req, SubmarineComponent, U64Str,
};
use crate::wire::{WireError, WireReader, WireType};

pub(in crate::decode::entity) fn decode_motor_boat(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<MotorBoatComponent, WireError> {
    let mut links = [None, None];
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 | 2 => {
                seen.check(field, reader)?;
                read_link_fields(reader, field, wire, &mut links)?;
            }
            _ => diagnostics.skip_unsupported_field(reader, "MotorBoat", field, wire)?,
        }
    }
    Ok(MotorBoatComponent {
        storage_id: Req(links[0].map(U64Str)),
        storage_entity: Req::null(),
        fuel_storage_id: Req(links[1].map(U64Str)),
        fuel_storage_entity: Req::null(),
    })
}

pub(in crate::decode::entity) fn decode_base_boat(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<BaseBoatComponent, WireError> {
    let mut shore_drift_timer_value: Option<F32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        if field == 1 {
            reader.expect_wire(field, wire, WireType::Fixed32)?;
            seen.check(field, reader)?;
            shore_drift_timer_value = Some(read_f32r(reader, "BaseBoat.shoreDriftTimerValue")?);
        } else {
            diagnostics.skip_unsupported_field(reader, "BaseBoat", field, wire)?;
        }
    }
    Ok(BaseBoatComponent {
        shore_drift_timer_value: Req(shore_drift_timer_value),
    })
}

pub(in crate::decode::entity) fn decode_submarine(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<SubmarineComponent, WireError> {
    let mut throttle: Option<F32> = None;
    let mut up_down: Option<F32> = None;
    let mut rudder: Option<F32> = None;
    let mut fuel_storage_id: Option<u64> = None;
    let mut fuel_amount: Option<F32> = None;
    let mut torpedo_storage_id: Option<u64> = None;
    let mut oxygen: Option<F32> = None;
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
                &mut throttle,
                |reader| read_f32r(reader, "Submarine.throttle"),
            )?,
            2 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut up_down,
                |reader| read_f32r(reader, "Submarine.upDown"),
            )?,
            3 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut rudder,
                |reader| read_f32r(reader, "Submarine.rudder"),
            )?,
            5 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut fuel_amount,
                |reader| read_f32r(reader, "Submarine.fuelAmount"),
            )?,
            7 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut oxygen,
                |reader| read_f32r(reader, "Submarine.oxygen"),
            )?,
            4 => read_uint64_field(reader, field, wire, &mut seen, &mut fuel_storage_id)?,
            6 => read_uint64_field(reader, field, wire, &mut seen, &mut torpedo_storage_id)?,
            8 => read_uint64_field(reader, field, wire, &mut seen, &mut item_storage_id)?,
            _ => diagnostics.skip_unsupported_field(reader, "Submarine", field, wire)?,
        }
    }
    Ok(SubmarineComponent {
        throttle: Req(throttle),
        up_down: Req(up_down),
        rudder: Req(rudder),
        fuel_storage_id: Req(fuel_storage_id.map(U64Str)),
        fuel_storage_entity: Req::null(),
        fuel_amount: Req(fuel_amount),
        torpedo_storage_id: Req(torpedo_storage_id.map(U64Str)),
        torpedo_storage_entity: Req::null(),
        oxygen: Req(oxygen),
        item_storage_id: Req(item_storage_id.map(U64Str)),
        item_storage_entity: Req::null(),
    })
}

pub(in crate::decode::entity) fn decode_player_boat(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<PlayerBoatComponent, WireError> {
    let mut size: Option<[Option<F32>; 3]> = None;
    let mut has_lock: Option<bool> = None;
    let mut lock_code: Option<String> = None;
    let mut whitelist_users = Vec::new();
    let mut last_edit_local_pos: Option<[Option<F32>; 3]> = None;
    let mut last_edit_local_rot: Option<[Option<F32>; 3]> = None;
    let mut time_since_last_used: Option<F32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => read_singular(
                reader,
                field,
                wire,
                WireType::LengthDelimited,
                &mut seen,
                &mut size,
                |reader| read_vector3(diagnostics, reader, "PlayerBoat.size"),
            )?,
            5 => read_singular(
                reader,
                field,
                wire,
                WireType::LengthDelimited,
                &mut seen,
                &mut last_edit_local_pos,
                |reader| read_vector3(diagnostics, reader, "PlayerBoat.lastEditLocalPos"),
            )?,
            6 => read_singular(
                reader,
                field,
                wire,
                WireType::LengthDelimited,
                &mut seen,
                &mut last_edit_local_rot,
                |reader| read_vector3(diagnostics, reader, "PlayerBoat.lastEditLocalRot"),
            )?,
            2 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                has_lock = Some(reader.read_bool()?);
            }
            3 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                lock_code = Some(read_text(reader, "PlayerBoat.lockCode")?);
            }
            4 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                check_collection_len(reader, whitelist_users.len(), "PlayerBoat.whitelistUsers")?;
                whitelist_users.push(U64Str(reader.read_uint64()?));
            }
            7 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                time_since_last_used = Some(read_f32r(reader, "PlayerBoat.timeSinceLastUsed")?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "PlayerBoat", field, wire)?,
        }
    }
    Ok(PlayerBoatComponent {
        size: Req(size),
        has_lock: Req(has_lock),
        lock_code: Req(lock_code),
        whitelist_users,
        last_edit_local_pos: Req(last_edit_local_pos),
        last_edit_local_rot: Req(last_edit_local_rot),
        time_since_last_used: Req(time_since_last_used),
    })
}

pub(in crate::decode::entity) fn decode_diver_propulsion_vehicle(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<DiverPropulsionVehicleComponent, WireError> {
    let mut fuel_storage_id: Option<u64> = None;
    let mut fuel_amount: Option<i32> = None;
    let mut fuel_ticks: Option<i32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            // Field 1 is not decoded: it carries no known contract field.
            2 => read_uint64_field(reader, field, wire, &mut seen, &mut fuel_storage_id)?,
            3 => read_int32_field(reader, field, wire, &mut seen, &mut fuel_amount)?,
            4 => read_int32_field(reader, field, wire, &mut seen, &mut fuel_ticks)?,
            _ => {
                diagnostics.skip_unsupported_field(
                    reader,
                    "DiverPropulsionVehicle",
                    field,
                    wire,
                )?;
            }
        }
    }
    Ok(DiverPropulsionVehicleComponent {
        fuel_storage_id: Req(fuel_storage_id.map(U64Str)),
        fuel_storage_entity: Req::null(),
        fuel_amount: Req(fuel_amount),
        fuel_ticks: Req(fuel_ticks),
    })
}
