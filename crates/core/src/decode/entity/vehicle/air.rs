//! Airborne vehicle decoders: helicopter, minicopter, hot air balloon, cargo plane,
//! attack helicopter, its turret, and its rockets.
//!
//! `Helicopter.weakSpotHealths` (field 5) repeats by design. Every other field is
//! singular.

use super::super::super::diagnostics::DecoderSession;
use super::super::super::fields::{
    SeenFields, check_collection_len, read_bool_field, read_f32r, read_int32_field,
    read_link_fields, read_singular, read_uint64_field, read_vector3,
};
use crate::contract::{
    AttackHeliComponent, AttackHeliRocketsComponent, AttackHeliTurretComponent,
    CargoPlaneComponent, F32, HelicopterComponent, HotAirBalloonComponent, MiniCopterComponent,
    Req, U64Str,
};
use crate::wire::{WireError, WireReader, WireType};

pub(in crate::decode::entity) fn decode_helicopter(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<HelicopterComponent, WireError> {
    let mut tilt_rot: Option<[Option<F32>; 3]> = None;
    let mut left_gun_rot: Option<[Option<F32>; 3]> = None;
    let mut right_gun_rot: Option<[Option<F32>; 3]> = None;
    let mut spotlight_dir: Option<[Option<F32>; 3]> = None;
    let mut weak_spot_healths = Vec::new();
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => read_singular(
                reader,
                field,
                wire,
                WireType::LengthDelimited,
                &mut seen,
                &mut tilt_rot,
                |reader| read_vector3(diagnostics, reader, "Helicopter.tiltRot"),
            )?,
            2 => read_singular(
                reader,
                field,
                wire,
                WireType::LengthDelimited,
                &mut seen,
                &mut left_gun_rot,
                |reader| read_vector3(diagnostics, reader, "Helicopter.leftGunRot"),
            )?,
            3 => read_singular(
                reader,
                field,
                wire,
                WireType::LengthDelimited,
                &mut seen,
                &mut right_gun_rot,
                |reader| read_vector3(diagnostics, reader, "Helicopter.rightGunRot"),
            )?,
            4 => read_singular(
                reader,
                field,
                wire,
                WireType::LengthDelimited,
                &mut seen,
                &mut spotlight_dir,
                |reader| read_vector3(diagnostics, reader, "Helicopter.spotlightDir"),
            )?,
            5 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                check_collection_len(
                    reader,
                    weak_spot_healths.len(),
                    "Helicopter.weakSpotHealths",
                )?;
                weak_spot_healths.push(read_f32r(reader, "Helicopter.weakSpotHealths")?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "Helicopter", field, wire)?,
        }
    }
    Ok(HelicopterComponent {
        tilt_rot: Req(tilt_rot),
        left_gun_rot: Req(left_gun_rot),
        right_gun_rot: Req(right_gun_rot),
        spotlight_dir: Req(spotlight_dir),
        weak_spot_healths,
    })
}

pub(in crate::decode::entity) fn decode_mini_copter(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<MiniCopterComponent, WireError> {
    let mut fuel_storage_id: Option<u64> = None;
    let mut fuel_fraction: Option<F32> = None;
    let mut pitch: Option<F32> = None;
    let mut roll: Option<F32> = None;
    let mut yaw: Option<F32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                fuel_storage_id = Some(reader.read_uint64()?);
            }
            2 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut fuel_fraction,
                |reader| read_f32r(reader, "Minicopter.fuelFraction"),
            )?,
            3 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut pitch,
                |reader| read_f32r(reader, "Minicopter.pitch"),
            )?,
            4 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut roll,
                |reader| read_f32r(reader, "Minicopter.roll"),
            )?,
            5 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut yaw,
                |reader| read_f32r(reader, "Minicopter.yaw"),
            )?,
            _ => diagnostics.skip_unsupported_field(reader, "Minicopter", field, wire)?,
        }
    }
    Ok(MiniCopterComponent {
        fuel_storage_id: Req(fuel_storage_id.map(U64Str)),
        fuel_storage_entity: Req::null(),
        fuel_fraction: Req(fuel_fraction),
        pitch: Req(pitch),
        roll: Req(roll),
        yaw: Req(yaw),
    })
}

pub(in crate::decode::entity) fn decode_hot_air_balloon(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<HotAirBalloonComponent, WireError> {
    let mut inflation_amount: Option<F32> = None;
    let mut velocity: Option<[Option<F32>; 3]> = None;
    let mut since_last_blast: Option<F32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                inflation_amount = Some(read_f32r(reader, "HotAirBalloon.inflationAmount")?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                velocity = Some(read_vector3(diagnostics, reader, "HotAirBalloon.velocity")?);
            }
            3 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                since_last_blast = Some(read_f32r(reader, "HotAirBalloon.sinceLastBlast")?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "HotAirBalloon", field, wire)?,
        }
    }
    Ok(HotAirBalloonComponent {
        inflation_amount: Req(inflation_amount),
        velocity: Req(velocity),
        since_last_blast: Req(since_last_blast),
    })
}

pub(in crate::decode::entity) fn decode_cargo_plane(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<CargoPlaneComponent, WireError> {
    let mut start_pos: Option<[Option<F32>; 3]> = None;
    let mut end_pos: Option<[Option<F32>; 3]> = None;
    let mut seconds_to_take: Option<F32> = None;
    let mut seconds_taken: Option<F32> = None;
    let mut dropped: Option<bool> = None;
    let mut drop_position: Option<[Option<F32>; 3]> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => read_singular(
                reader,
                field,
                wire,
                WireType::LengthDelimited,
                &mut seen,
                &mut start_pos,
                |reader| read_vector3(diagnostics, reader, "CargoPlane.startPos"),
            )?,
            2 => read_singular(
                reader,
                field,
                wire,
                WireType::LengthDelimited,
                &mut seen,
                &mut end_pos,
                |reader| read_vector3(diagnostics, reader, "CargoPlane.endPos"),
            )?,
            6 => read_singular(
                reader,
                field,
                wire,
                WireType::LengthDelimited,
                &mut seen,
                &mut drop_position,
                |reader| read_vector3(diagnostics, reader, "CargoPlane.dropPosition"),
            )?,
            3 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut seconds_to_take,
                |reader| read_f32r(reader, "CargoPlane.secondsToTake"),
            )?,
            4 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut seconds_taken,
                |reader| read_f32r(reader, "CargoPlane.secondsTaken"),
            )?,
            5 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                dropped = Some(reader.read_bool()?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "CargoPlane", field, wire)?,
        }
    }
    Ok(CargoPlaneComponent {
        start_pos: Req(start_pos),
        end_pos: Req(end_pos),
        seconds_to_take: Req(seconds_to_take),
        seconds_taken: Req(seconds_taken),
        dropped: Req(dropped),
        drop_position: Req(drop_position),
    })
}

pub(in crate::decode::entity) fn decode_attack_heli(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<AttackHeliComponent, WireError> {
    let mut links = [None, None];
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 | 2 => {
                seen.check(field, reader)?;
                read_link_fields(reader, field, wire, &mut links)?;
            }
            _ => diagnostics.skip_unsupported_field(reader, "AttackHeli", field, wire)?,
        }
    }
    Ok(AttackHeliComponent {
        turret_id: Req(links[0].map(U64Str)),
        turret_entity: Req::null(),
        rockets_id: Req(links[1].map(U64Str)),
        rockets_entity: Req::null(),
    })
}

pub(in crate::decode::entity) fn decode_attack_heli_turret(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<AttackHeliTurretComponent, WireError> {
    let mut clip_ammo: Option<i32> = None;
    let mut total_ammo: Option<i32> = None;
    let mut gun_state: Option<i32> = None;
    let mut x_rot: Option<F32> = None;
    let mut y_rot: Option<F32> = None;
    let mut held_entity_id: Option<u64> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => read_int32_field(reader, field, wire, &mut seen, &mut clip_ammo)?,
            2 => read_int32_field(reader, field, wire, &mut seen, &mut total_ammo)?,
            3 => read_int32_field(reader, field, wire, &mut seen, &mut gun_state)?,
            6 => read_uint64_field(reader, field, wire, &mut seen, &mut held_entity_id)?,
            4 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut x_rot,
                |reader| read_f32r(reader, "AttackHeliTurret.xRot"),
            )?,
            5 => read_singular(
                reader,
                field,
                wire,
                WireType::Fixed32,
                &mut seen,
                &mut y_rot,
                |reader| read_f32r(reader, "AttackHeliTurret.yRot"),
            )?,
            _ => diagnostics.skip_unsupported_field(reader, "AttackHeliTurret", field, wire)?,
        }
    }
    Ok(AttackHeliTurretComponent {
        clip_ammo: Req(clip_ammo),
        total_ammo: Req(total_ammo),
        gun_state: Req(gun_state),
        x_rot: Req(x_rot),
        y_rot: Req(y_rot),
        held_entity_id: Req(held_entity_id.map(U64Str)),
        held_entity: Req::null(),
    })
}

pub(in crate::decode::entity) fn decode_attack_heli_rockets(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<AttackHeliRocketsComponent, WireError> {
    let mut total_ammo: Option<i32> = None;
    let mut rockets_since_reload: Option<i32> = None;
    let mut has_flares: Option<bool> = None;
    let mut ammo_item_id: Option<i32> = None;
    let mut preferred_ammo_type: Option<i32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => read_int32_field(reader, field, wire, &mut seen, &mut total_ammo)?,
            2 => read_int32_field(reader, field, wire, &mut seen, &mut rockets_since_reload)?,
            3 => read_bool_field(reader, field, wire, &mut seen, &mut has_flares)?,
            4 => read_int32_field(reader, field, wire, &mut seen, &mut ammo_item_id)?,
            5 => read_int32_field(reader, field, wire, &mut seen, &mut preferred_ammo_type)?,
            _ => diagnostics.skip_unsupported_field(reader, "AttackHeliRockets", field, wire)?,
        }
    }
    Ok(AttackHeliRocketsComponent {
        total_ammo: Req(total_ammo),
        rockets_since_reload: Req(rockets_since_reload),
        has_flares: Req(has_flares),
        ammo_item_id: Req(ammo_item_id),
        preferred_ammo_type: Req(preferred_ammo_type),
    })
}
