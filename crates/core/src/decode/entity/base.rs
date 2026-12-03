//! Base entity, network, parent, and ownership decoders.
//!
//! Singular fields reject a repeat, and an unknown field number is recorded in the
//! coverage report and skipped. Field 1 (`BaseNetworkable`) is the only place that
//! supplies the entity UID.

use super::super::diagnostics::{DecoderSession, GapKind};
use super::super::fields::{SeenFields, Supplied, read_text, read_uint32_field, read_vector3};
use super::super::observation::StatPayload;
use super::super::partial::{PartialFlags, PartialParent, PartialTransform};
use crate::catalog::has_prefab;
use crate::contract::{
    F32, NetworkComponent, ObservedIdentity, PositionSource, Req, RotationSource, SkinComponent,
    StatValue, StatValueType, TransformSpace, U64Str,
};
use crate::wire::{WireError, WireReader, WireType};
use std::num::NonZeroU64;

/// Error text for every UID failure; the UID has one source and one rule.
pub(super) const MISSING_UID: &str = "Entity requires an explicit nonzero BaseNetworkable.uid";

pub(super) fn decode_network(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<(NonZeroU64, NetworkComponent), WireError> {
    let mut uid: Option<NonZeroU64> = None;
    let mut group: Option<u32> = None;
    let mut prefab_id: Option<u32> = None;
    let start = reader.offset();
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                uid = NonZeroU64::new(reader.read_uint64()?);
            }
            2 => read_uint32_field(reader, field, wire, &mut seen, &mut group)?,
            3 => read_uint32_field(reader, field, wire, &mut seen, &mut prefab_id)?,
            _ => session.skip_unsupported_field(reader, "BaseNetworkable", field, wire)?,
        }
    }
    let Some(uid) = uid else {
        return Err(reader.fail_at(MISSING_UID, start));
    };
    // Prefab ID 0 means that the packet did not name a prefab.
    let prefab_id = prefab_id.filter(|id| *id != 0);
    if let Some(prefab) = prefab_id
        && !has_prefab(prefab)
    {
        session.note_unknown_prefab(prefab);
    }
    Ok((
        uid,
        NetworkComponent {
            prefab_id: Req(prefab_id),
            group: Req(group),
        },
    ))
}

pub(super) struct BaseEntityOutput {
    pub(super) transform: PartialTransform,
    pub(super) flags: PartialFlags,
    pub(super) skin: Option<SkinComponent>,
}

pub(super) fn decode_base_entity(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<BaseEntityOutput, WireError> {
    let mut position: Option<[Option<F32>; 3]> = None;
    let mut rotation: Option<[Option<F32>; 3]> = None;
    let mut flags: Option<i32> = None;
    let mut skin: Option<u64> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                position = Some(read_vector3(session, reader, "BaseEntity.position")?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                rotation = Some(read_vector3(session, reader, "BaseEntity.rotation")?);
            }
            3 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                flags = Some(reader.read_int32()?);
            }
            5 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                skin = Some(reader.read_uint64()?);
            }
            _ => session.skip_unsupported_field(reader, "BaseEntity", field, wire)?,
        }
    }
    // The serializer leaves out a zero vector, so a missing `pos` or `rot` in a present
    // BaseEntity is the zero vector, for example a child at its parent's origin.
    let zero = Some([Some(F32::ZERO); 3]);
    Ok(BaseEntityOutput {
        transform: PartialTransform {
            position: position.or(zero),
            rotation: rotation.or(zero),
            position_source: Some(PositionSource::BaseEntity),
            rotation_source: Some(RotationSource::BaseEntity),
            space: Some(TransformSpace::Unverified),
        },
        flags: PartialFlags {
            entity: flags,
            player: None,
        },
        skin: skin.map(|id| SkinComponent { id: U64Str(id) }),
    })
}

pub(super) fn decode_parent_info(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<PartialParent, WireError> {
    let mut net: Option<u64> = None;
    let mut bone: Option<u32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                net = Some(reader.read_uint64()?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                bone = Some(reader.read_uint32()?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "ParentInfo", field, wire)?,
        }
    }
    Ok(PartialParent {
        network_id: net.map_or(Supplied::Absent, |id| Supplied::Value(U64Str(id))),
        bone: bone.map_or(Supplied::Absent, Supplied::Value),
    })
}

pub(super) fn decode_ownership(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
    stats: &mut Vec<StatPayload>,
) -> Result<(), WireError> {
    let mut reason: Option<String> = None;
    let mut amount: Option<i32> = None;
    let mut username: Option<String> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                reason = Some(read_text(reader, "ItemOwnershipAmount.reason")?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                amount = Some(reader.read_int32()?);
            }
            3 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                username = Some(read_text(reader, "ItemOwnershipAmount.username")?);
            }
            _ => session.skip_unsupported_field(reader, "ItemOwnershipAmount", field, wire)?,
        }
    }
    let (Some(reason), Some(username)) = (reason, username) else {
        session.gap(t_ms, GapKind::OwnershipMissing);
        return Ok(());
    };
    stats.push(StatPayload {
        name: reason,
        subject: ObservedIdentity {
            steam_id: Req::null(),
            name: Req(Some(username)),
        },
        value: match amount {
            Some(a) => StatValue {
                value_type: StatValueType::Number,
                value: Req(Some(a.to_string())),
            },
            None => StatValue {
                value_type: StatValueType::None,
                value: Req::null(),
            },
        },
    });
    Ok(())
}
