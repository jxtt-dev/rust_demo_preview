//! Land vehicle decoders: modular vehicle, modular car, snowmobile, and bike.
//!
//! The car, snowmobile, and bike drive inputs share one field layout; see
//! [`DriveInputs::read`]. `ModularCar.whitelistUsers` (field 9) repeats by design.

use super::super::super::diagnostics::DecoderSession;
use super::super::super::fields::{SeenFields, check_collection_len, read_f32r, read_text};
use crate::contract::{
    BikeComponent, F32, ModularCarComponent, ModularVehicleComponent, Req, SnowmobileComponent,
    U64Str,
};
use crate::wire::{WireError, WireReader, WireType};

pub(in crate::decode::entity) fn decode_modular_vehicle(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<ModularVehicleComponent, WireError> {
    let mut editable: Option<bool> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        if field == 1 {
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            editable = Some(reader.read_bool()?);
        } else {
            diagnostics.skip_unsupported_field(reader, "ModularVehicle", field, wire)?;
        }
    }
    Ok(ModularVehicleComponent {
        editable: Req(editable),
    })
}

pub(in crate::decode::entity) fn decode_modular_car(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<ModularCarComponent, WireError> {
    let mut drive_inputs = DriveInputs::default();
    let mut fuel_storage_id: Option<u64> = None;
    let mut has_lock: Option<bool> = None;
    let mut lock_code: Option<String> = None;
    let mut whitelist_users = Vec::new();
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 | 2 | 3 | 4 | 6 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                drive_inputs.read(reader, field, "ModularCar")?;
            }
            5 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                fuel_storage_id = Some(reader.read_uint64()?);
            }
            7 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                has_lock = Some(reader.read_bool()?);
            }
            8 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                lock_code = Some(read_text(reader, "ModularCar.lockCode")?);
            }
            9 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                check_collection_len(reader, whitelist_users.len(), "ModularCar.whitelistUsers")?;
                whitelist_users.push(U64Str(reader.read_uint64()?));
            }
            _ => diagnostics.skip_unsupported_field(reader, "ModularCar", field, wire)?,
        }
    }
    Ok(ModularCarComponent {
        steer_angle: Req(drive_inputs.steer_angle),
        drive_wheel_vel: Req(drive_inputs.drive_wheel_vel),
        throttle_input: Req(drive_inputs.throttle_input),
        brake_input: Req(drive_inputs.brake_input),
        fuel_storage_id: Req(fuel_storage_id.map(U64Str)),
        fuel_storage_entity: Req::null(),
        fuel_fraction: Req(drive_inputs.fuel_fraction),
        has_lock: Req(has_lock),
        lock_code: Req(lock_code),
        whitelist_users,
    })
}

pub(in crate::decode::entity) fn decode_snowmobile(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<SnowmobileComponent, WireError> {
    let mut drive_inputs = DriveInputs::default();
    let mut storage_id: Option<u64> = None;
    let mut fuel_storage_id: Option<u64> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 | 2 | 3 | 4 | 9 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                drive_inputs.read(reader, field, "Snowmobile")?;
            }
            7 | 8 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                if field == 7 {
                    storage_id = Some(reader.read_uint64()?);
                } else {
                    fuel_storage_id = Some(reader.read_uint64()?);
                }
            }
            _ => diagnostics.skip_unsupported_field(reader, "Snowmobile", field, wire)?,
        }
    }
    Ok(SnowmobileComponent {
        steer_input: Req(drive_inputs.steer_angle),
        drive_wheel_vel: Req(drive_inputs.drive_wheel_vel),
        throttle_input: Req(drive_inputs.throttle_input),
        brake_input: Req(drive_inputs.brake_input),
        storage_id: Req(storage_id.map(U64Str)),
        storage_entity: Req::null(),
        fuel_storage_id: Req(fuel_storage_id.map(U64Str)),
        fuel_storage_entity: Req::null(),
        fuel_fraction: Req(drive_inputs.fuel_fraction),
    })
}

pub(in crate::decode::entity) fn decode_bike(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<BikeComponent, WireError> {
    let mut drive_inputs = DriveInputs::default();
    let mut storage_id: Option<u64> = None;
    let mut fuel_storage_id: Option<u64> = None;
    let mut sidecar_angle: Option<F32> = None;
    let mut time: Option<F32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 | 2 | 3 | 4 | 9 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                drive_inputs.read(reader, field, "Bike")?;
            }
            7 | 8 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                if field == 7 {
                    storage_id = Some(reader.read_uint64()?);
                } else {
                    fuel_storage_id = Some(reader.read_uint64()?);
                }
            }
            10 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                sidecar_angle = Some(read_f32r(reader, "Bike.sidecarAngle")?);
            }
            11 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                time = Some(read_f32r(reader, "Bike.time")?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "Bike", field, wire)?,
        }
    }
    Ok(BikeComponent {
        steer_input: Req(drive_inputs.steer_angle),
        drive_wheel_vel: Req(drive_inputs.drive_wheel_vel),
        throttle_input: Req(drive_inputs.throttle_input),
        brake_input: Req(drive_inputs.brake_input),
        storage_id: Req(storage_id.map(U64Str)),
        storage_entity: Req::null(),
        fuel_storage_id: Req(fuel_storage_id.map(U64Str)),
        fuel_storage_entity: Req::null(),
        fuel_fraction: Req(drive_inputs.fuel_fraction),
        sidecar_angle: Req(sidecar_angle),
        time: Req(time),
    })
}

/// The drive-input float fields that land vehicles share.
#[derive(Default)]
struct DriveInputs {
    steer_angle: Option<F32>,
    drive_wheel_vel: Option<F32>,
    throttle_input: Option<F32>,
    brake_input: Option<F32>,
    fuel_fraction: Option<F32>,
}

impl DriveInputs {
    /// Read one fixed32 drive field. The caller selects fields 1 to 4 and the fuel
    /// fraction, which is field 6 on `ModularCar` and field 9 on the other vehicles.
    fn read(
        &mut self,
        reader: &mut WireReader<'_>,
        field: u32,
        label: &str,
    ) -> Result<(), WireError> {
        let (name, slot) = match field {
            1 => ("steerAngle", &mut self.steer_angle),
            2 => ("driveWheelVel", &mut self.drive_wheel_vel),
            3 => ("throttleInput", &mut self.throttle_input),
            4 => ("brakeInput", &mut self.brake_input),
            6 | 9 => ("fuelFraction", &mut self.fuel_fraction),
            _ => {
                return Err(reader.fail(format!("{label}: unexpected drive field {field}")));
            }
        };
        *slot = Some(read_f32r(reader, &format!("{label}.{name}"))?);
        Ok(())
    }
}
