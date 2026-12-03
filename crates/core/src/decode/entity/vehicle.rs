//! Vehicle decoders: base body, mounts, lifts, modules, engines, and campers.
//!
//! The per-group decoders for airborne, land, rail, and water vehicles live in
//! `vehicle/`. A vehicle component is one sub-message with singular fields; a
//! repeated field number fails the decode, except `BaseVehicle` mount points
//! (field 1), which repeat by design.

mod air;
mod land;
mod rail;
mod water;

pub(super) use air::{
    decode_attack_heli, decode_attack_heli_rockets, decode_attack_heli_turret, decode_cargo_plane,
    decode_helicopter, decode_hot_air_balloon, decode_mini_copter,
};
pub(super) use land::{decode_bike, decode_modular_car, decode_modular_vehicle, decode_snowmobile};
pub(super) use rail::{decode_base_train, decode_train_engine};
pub(super) use water::{
    decode_base_boat, decode_diver_propulsion_vehicle, decode_motor_boat, decode_player_boat,
    decode_submarine,
};

use super::super::diagnostics::DecoderSession;
use super::super::fields::{
    SeenFields, check_collection_len, read_bool_field, read_f32r, read_int32_field,
    read_link_fields, read_singular, read_text,
};
use super::submessage::decode_mount_point;
use crate::contract::{BaseMountableComponent, F32, Req, U64Str};
use crate::contract::{
    BaseVehicleComponent, CamperModuleComponent, DieselEngineComponent, EngineStorageComponent,
    SleepingBagCamperComponent, SmallEngineComponent, SteeringWheelComponent, VehicleLiftComponent,
    VehicleModuleComponent,
};
use crate::wire::{WireError, WireReader, WireType};

pub(super) fn decode_base_vehicle(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<BaseVehicleComponent, WireError> {
    let mut mount_points = Vec::new();
    while let Some((field, wire)) = reader.read_key()? {
        if field == 1 {
            reader.expect_wire(field, wire, WireType::LengthDelimited)?;
            check_collection_len(reader, mount_points.len(), "BaseVehicle.mountPoints")?;
            let mut child = reader.submessage(false)?;
            mount_points.push(decode_mount_point(diagnostics, &mut child)?);
        } else {
            diagnostics.skip_unsupported_field(reader, "BaseVehicle", field, wire)?;
        }
    }
    Ok(BaseVehicleComponent { mount_points })
}

pub(super) fn decode_vehicle_lift(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<VehicleLiftComponent, WireError> {
    let mut platform_is_occupied: Option<bool> = None;
    let mut editable_occupant: Option<bool> = None;
    let mut driveable_occupant: Option<bool> = None;
    let mut occupant_lock_state: Option<i32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => read_bool_field(reader, field, wire, &mut seen, &mut platform_is_occupied)?,
            2 => read_bool_field(reader, field, wire, &mut seen, &mut editable_occupant)?,
            3 => read_bool_field(reader, field, wire, &mut seen, &mut driveable_occupant)?,
            4 => read_int32_field(reader, field, wire, &mut seen, &mut occupant_lock_state)?,
            _ => diagnostics.skip_unsupported_field(reader, "VehicleLift", field, wire)?,
        }
    }
    Ok(VehicleLiftComponent {
        platform_is_occupied: Req(platform_is_occupied),
        editable_occupant: Req(editable_occupant),
        driveable_occupant: Req(driveable_occupant),
        occupant_lock_state: Req(occupant_lock_state),
    })
}

pub(super) fn decode_vehicle_module(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<VehicleModuleComponent, WireError> {
    let mut socket_index: Option<i32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        if field == 1 {
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            socket_index = Some(reader.read_int32()?);
        } else {
            diagnostics.skip_unsupported_field(reader, "VehicleModule", field, wire)?;
        }
    }
    Ok(VehicleModuleComponent {
        socket_index: Req(socket_index),
    })
}

pub(super) fn decode_engine_storage(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<EngineStorageComponent, WireError> {
    let mut is_usable: Option<bool> = None;
    let mut acceleration_boost: Option<F32> = None;
    let mut top_speed_boost: Option<F32> = None;
    let mut fuel_economy_boost: Option<F32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                is_usable = Some(reader.read_bool()?);
            }
            2 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut acceleration_boost,
                |reader| read_f32r(reader, "EngineStorage.accelerationBoost"),
            )?,
            3 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut top_speed_boost,
                |reader| read_f32r(reader, "EngineStorage.topSpeedBoost"),
            )?,
            4 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut fuel_economy_boost,
                |reader| read_f32r(reader, "EngineStorage.fuelEconomyBoost"),
            )?,
            _ => diagnostics.skip_unsupported_field(reader, "EngineStorage", field, wire)?,
        }
    }
    Ok(EngineStorageComponent {
        is_usable: Req(is_usable),
        acceleration_boost: Req(acceleration_boost),
        top_speed_boost: Req(top_speed_boost),
        fuel_economy_boost: Req(fuel_economy_boost),
    })
}

pub(super) fn decode_diesel_engine(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<DieselEngineComponent, WireError> {
    let mut fuel_time: Option<F32> = None;
    let mut started_by_player_id: Option<u64> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                fuel_time = Some(read_f32r(reader, "DieselEngine.fuelTime")?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                started_by_player_id = Some(reader.read_uint64()?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "DieselEngine", field, wire)?,
        }
    }
    Ok(DieselEngineComponent {
        fuel_time: Req(fuel_time),
        started_by_player_id: Req(started_by_player_id.map(U64Str)),
    })
}

pub(super) fn decode_small_engine(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<SmallEngineComponent, WireError> {
    let fuel_storage_id = decode_single_link(diagnostics, reader, "SmallEngine")?;
    Ok(SmallEngineComponent {
        fuel_storage_id: Req(fuel_storage_id.map(U64Str)),
        fuel_storage_entity: Req::null(),
    })
}

pub(super) fn decode_steering_wheel(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<SteeringWheelComponent, WireError> {
    let mut has_lock: Option<bool> = None;
    let mut lock_code: Option<String> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                has_lock = Some(reader.read_bool()?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                lock_code = Some(read_text(reader, "SteeringWheel.lockCode")?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "SteeringWheel", field, wire)?,
        }
    }
    Ok(SteeringWheelComponent {
        has_lock: Req(has_lock),
        lock_code: Req(lock_code),
    })
}

pub(super) fn decode_sleeping_bag_camper(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<SleepingBagCamperComponent, WireError> {
    let seat_id = decode_single_link(diagnostics, reader, "SleepingBagCamper")?;
    Ok(SleepingBagCamperComponent {
        seat_id: Req(seat_id.map(U64Str)),
        seat_entity: Req::null(),
    })
}

pub(super) fn decode_camper_module(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<CamperModuleComponent, WireError> {
    let mut links = [None, None, None];
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        if (1..=3).contains(&field) {
            seen.check(field, reader)?;
            read_link_fields(reader, field, wire, &mut links)?;
        } else {
            diagnostics.skip_unsupported_field(reader, "CamperModule", field, wire)?;
        }
    }
    Ok(CamperModuleComponent {
        bbq_id: Req(links[0].map(U64Str)),
        bbq_entity: Req::null(),
        locker_id: Req(links[1].map(U64Str)),
        locker_entity: Req::null(),
        storage_id: Req(links[2].map(U64Str)),
        storage_entity: Req::null(),
    })
}

pub(super) fn decode_base_mountable(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<BaseMountableComponent, WireError> {
    let mounted_id = decode_single_link(diagnostics, reader, "BaseMountable")?;
    Ok(BaseMountableComponent {
        mounted_id: Req(mounted_id.map(U64Str)),
        mounted_entity: Req::null(),
    })
}

/// Read the single varint link of a component that carries no other field.
fn decode_single_link(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    label: &'static str,
) -> Result<Option<u64>, WireError> {
    let mut id = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        if field == 1 {
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            id = Some(reader.read_uint64()?);
        } else {
            diagnostics.skip_unsupported_field(reader, label, field, wire)?;
        }
    }
    Ok(id)
}
