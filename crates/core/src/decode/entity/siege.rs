//! Siege weapon decoders: SAM site, MLRS, catapult, ballista, ballista gun, and
//! battering ram.
//!
//! Each component is one sub-message with singular fields; a repeated field number
//! fails the decode.

use super::super::diagnostics::DecoderSession;
use super::super::fields::{SeenFields, read_f32r, read_link_fields, read_singular, read_vector3};
use super::submessage::decode_magazine;
use crate::contract::{
    BallistaComponent, BallistaGunComponent, BatteringRamComponent, CatapultComponent, F32,
    Magazine, MlrsComponent, Req, SamSiteComponent, U64Str,
};
use crate::wire::{WireError, WireReader, WireType};

pub(super) fn decode_sam_site(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<SamSiteComponent, WireError> {
    let mut aim_dir: Option<[Option<F32>; 3]> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        if field == 1 {
            reader.expect_wire(field, wire, WireType::LengthDelimited)?;
            seen.check(field, reader)?;
            aim_dir = Some(read_vector3(diagnostics, reader, "SAMSite.aimDir")?);
        } else {
            diagnostics.skip_unsupported_field(reader, "SAMSite", field, wire)?;
        }
    }
    Ok(SamSiteComponent {
        aim_dir: Req(aim_dir),
    })
}

pub(super) fn decode_mlrs(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<MlrsComponent, WireError> {
    let mut target_pos: Option<[Option<F32>; 3]> = None;
    let mut cur_hit_pos: Option<[Option<F32>; 3]> = None;
    let mut rocket_storage_id: Option<u64> = None;
    let mut dashboard_storage_id: Option<u64> = None;
    let mut ammo_count: Option<u32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 | 2 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                let label = if field == 1 {
                    "MLRS.targetPos"
                } else {
                    "MLRS.curHitPos"
                };
                let position = Some(read_vector3(diagnostics, reader, label)?);
                if field == 1 {
                    target_pos = position;
                } else {
                    cur_hit_pos = position;
                }
            }
            4 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                rocket_storage_id = Some(reader.read_uint64()?);
            }
            5 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                dashboard_storage_id = Some(reader.read_uint64()?);
            }
            6 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                ammo_count = Some(reader.read_uint32()?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "MLRS", field, wire)?,
        }
    }
    Ok(MlrsComponent {
        target_pos: Req(target_pos),
        cur_hit_pos: Req(cur_hit_pos),
        rocket_storage_id: Req(rocket_storage_id.map(U64Str)),
        rocket_storage_entity: Req::null(),
        dashboard_storage_id: Req(dashboard_storage_id.map(U64Str)),
        dashboard_storage_entity: Req::null(),
        ammo_count: Req(ammo_count),
    })
}

pub(super) fn decode_catapult(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<CatapultComponent, WireError> {
    let mut ammo_storage_id: Option<u64> = None;
    let mut reload_progress: Option<F32> = None;
    let mut ammo_type: Option<i32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                ammo_storage_id = Some(reader.read_uint64()?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                reload_progress = Some(read_f32r(reader, "Catapult.reloadProgress")?);
            }
            3 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                ammo_type = Some(reader.read_int32()?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "Catapult", field, wire)?,
        }
    }
    Ok(CatapultComponent {
        ammo_storage_id: Req(ammo_storage_id.map(U64Str)),
        ammo_storage_entity: Req::null(),
        reload_progress: Req(reload_progress),
        ammo_type: Req(ammo_type),
    })
}

pub(super) fn decode_ballista(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<BallistaComponent, WireError> {
    let mut gun_id: Option<u64> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        if field == 1 {
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            gun_id = Some(reader.read_uint64()?);
        } else {
            diagnostics.skip_unsupported_field(reader, "Ballista", field, wire)?;
        }
    }
    Ok(BallistaComponent {
        gun_id: Req(gun_id.map(U64Str)),
        gun_entity: Req::null(),
    })
}

pub(super) fn decode_ballista_gun(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<BallistaGunComponent, WireError> {
    let mut magazine: Option<Magazine> = None;
    let mut reload_progress: Option<F32> = None;
    let mut aim_dir: Option<[Option<F32>; 3]> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                let mut child = reader.submessage(false)?;
                magazine = Some(decode_magazine(diagnostics, &mut child)?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                reload_progress = Some(read_f32r(reader, "BallistaGun.reloadProgress")?);
            }
            3 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                aim_dir = Some(read_vector3(diagnostics, reader, "BallistaGun.aimDir")?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "BallistaGun", field, wire)?,
        }
    }
    Ok(BallistaGunComponent {
        magazine: Req(magazine),
        reload_progress: Req(reload_progress),
        aim_dir: Req(aim_dir),
    })
}

pub(super) fn decode_battering_ram(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<BatteringRamComponent, WireError> {
    let mut steer_input: Option<F32> = None;
    let mut drive_wheel_vel: Option<F32> = None;
    let mut throttle_input: Option<F32> = None;
    let mut brake_input: Option<F32> = None;
    let mut fuel_fraction: Option<F32> = None;
    let mut door_angle: Option<F32> = None;
    let mut time: Option<F32> = None;
    let mut links = [None, None];
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 | 2 => {
                seen.check(field, reader)?;
                read_link_fields(reader, field, wire, &mut links)?;
            }
            3 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut steer_input,
                |reader| read_f32r(reader, "BatteringRam.steerInput"),
            )?,
            4 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut drive_wheel_vel,
                |reader| read_f32r(reader, "BatteringRam.driveWheelVel"),
            )?,
            5 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut throttle_input,
                |reader| read_f32r(reader, "BatteringRam.throttleInput"),
            )?,
            6 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut brake_input,
                |reader| read_f32r(reader, "BatteringRam.brakeInput"),
            )?,
            7 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut fuel_fraction,
                |reader| read_f32r(reader, "BatteringRam.fuelFraction"),
            )?,
            8 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut door_angle,
                |reader| read_f32r(reader, "BatteringRam.doorAngle"),
            )?,
            9 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut time,
                |reader| read_f32r(reader, "BatteringRam.time"),
            )?,
            _ => diagnostics.skip_unsupported_field(reader, "BatteringRam", field, wire)?,
        }
    }
    Ok(BatteringRamComponent {
        fuel_storage_id: Req(links[0].map(U64Str)),
        fuel_storage_entity: Req::null(),
        head_id: Req(links[1].map(U64Str)),
        head_entity: Req::null(),
        steer_input: Req(steer_input),
        drive_wheel_vel: Req(drive_wheel_vel),
        throttle_input: Req(throttle_input),
        brake_input: Req(brake_input),
        fuel_fraction: Req(fuel_fraction),
        door_angle: Req(door_angle),
        time: Req(time),
    })
}
