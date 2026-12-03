//! Weapon and held-entity decoders: held entities, projectiles, explosives, melee
//! weapons, gun mods, and mounted weapons.
//!
//! The magazine, mount-point, and modifier sub-messages live in `submessage.rs`.

use super::super::diagnostics::DecoderSession;
use super::super::fields::{SeenFields, read_f32r, read_vector3};
use super::submessage::decode_magazine;
use crate::contract::{
    BaseMeleeComponent, BaseProjectileComponent, DudExplosiveComponent, F32, GunWeaponModComponent,
    HeldEntityComponent, ItemUid, Magazine, MountedWeaponComponent, Req, TimedExplosiveComponent,
    U64Str,
};
use crate::wire::{WireError, WireReader, WireType};

pub(super) fn decode_held_entity(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<HeldEntityComponent, WireError> {
    let mut item_uid: Option<u64> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        if field == 1 {
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            item_uid = Some(reader.read_uint64()?);
        } else {
            diagnostics.skip_unsupported_field(reader, "HeldEntity", field, wire)?;
        }
    }
    Ok(HeldEntityComponent {
        item_uid: Req(item_uid.map(ItemUid)),
    })
}

pub(super) fn decode_base_projectile(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<BaseProjectileComponent, WireError> {
    let mut primary_magazine: Option<Magazine> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        if field == 1 {
            reader.expect_wire(field, wire, WireType::LengthDelimited)?;
            seen.check(field, reader)?;
            let mut child = reader.submessage(false)?;
            primary_magazine = Some(decode_magazine(diagnostics, &mut child)?);
        } else {
            diagnostics.skip_unsupported_field(reader, "BaseProjectile", field, wire)?;
        }
    }
    Ok(BaseProjectileComponent {
        primary_magazine: Req(primary_magazine),
    })
}

pub(super) fn decode_dud_explosive(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<DudExplosiveComponent, WireError> {
    let mut fuse_time_left: Option<F32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        if field == 1 {
            reader.expect_wire(field, wire, WireType::Fixed32)?;
            seen.check(field, reader)?;
            fuse_time_left = Some(read_f32r(reader, "DudExplosive.fuseTimeLeft")?);
        } else {
            diagnostics.skip_unsupported_field(reader, "DudExplosive", field, wire)?;
        }
    }
    Ok(DudExplosiveComponent {
        fuse_time_left: Req(fuse_time_left),
    })
}

pub(super) fn decode_timed_explosive(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<TimedExplosiveComponent, WireError> {
    let mut parent_id: Option<u64> = None;
    let mut position: Option<[Option<F32>; 3]> = None;
    let mut normal: Option<[Option<F32>; 3]> = None;
    let mut rf_on: Option<bool> = None;
    let mut rf_frequency: Option<i32> = None;
    let mut creator_id: Option<u64> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                parent_id = Some(reader.read_uint64()?);
            }
            2 | 3 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                let label = if field == 2 {
                    "TimedExplosive.position"
                } else {
                    "TimedExplosive.normal"
                };
                let vector = Some(read_vector3(diagnostics, reader, label)?);
                if field == 2 {
                    position = vector;
                } else {
                    normal = vector;
                }
            }
            4 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                rf_on = Some(reader.read_bool()?);
            }
            5 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                rf_frequency = Some(reader.read_int32()?);
            }
            6 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                creator_id = Some(reader.read_uint64()?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "TimedExplosive", field, wire)?,
        }
    }
    Ok(TimedExplosiveComponent {
        parent_id: Req(parent_id.map(U64Str)),
        parent_entity: Req::null(),
        position: Req(position),
        normal: Req(normal),
        rf_on: Req(rf_on),
        rf_frequency: Req(rf_frequency),
        creator_id: Req(creator_id.map(U64Str)),
    })
}

pub(super) fn decode_base_melee(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<BaseMeleeComponent, WireError> {
    let mut can_throw_as_projectile: Option<bool> = None;
    let mut only_throw_as_projectile: Option<bool> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 | 2 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                if field == 1 {
                    can_throw_as_projectile = Some(reader.read_bool()?);
                } else {
                    only_throw_as_projectile = Some(reader.read_bool()?);
                }
            }
            _ => diagnostics.skip_unsupported_field(reader, "BaseMelee", field, wire)?,
        }
    }
    Ok(BaseMeleeComponent {
        can_throw_as_projectile: Req(can_throw_as_projectile),
        only_throw_as_projectile: Req(only_throw_as_projectile),
    })
}

pub(super) fn decode_gun_weapon_mod(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<GunWeaponModComponent, WireError> {
    let mut zoom_level: Option<i32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        if field == 1 {
            reader.expect_wire(field, wire, WireType::Varint)?;
            seen.check(field, reader)?;
            zoom_level = Some(reader.read_int32()?);
        } else {
            diagnostics.skip_unsupported_field(reader, "GunWeaponMod", field, wire)?;
        }
    }
    Ok(GunWeaponModComponent {
        zoom_level: Req(zoom_level),
    })
}

pub(super) fn decode_mounted_weapon(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<MountedWeaponComponent, WireError> {
    let mut ammo_item_id: Option<i32> = None;
    let mut ammo_stack_size: Option<i32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 | 2 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                if field == 1 {
                    ammo_item_id = Some(reader.read_int32()?);
                } else {
                    ammo_stack_size = Some(reader.read_int32()?);
                }
            }
            _ => diagnostics.skip_unsupported_field(reader, "MountedWeapon", field, wire)?,
        }
    }
    Ok(MountedWeaponComponent {
        ammo_item_id: Req(ammo_item_id),
        ammo_stack_size: Req(ammo_stack_size),
    })
}
