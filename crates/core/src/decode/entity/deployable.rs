//! Deployable container and corpse decoders.
//!
//! Covers storage boxes, world items, buildings, resources, code locks, and lootable
//! corpses. Container projections only emit item observations; they supply no
//! component.

use super::super::diagnostics::DecoderSession;
use super::super::fields::{SeenFields, read_f32r};
use super::super::observation::StatPayload;
use super::item::{ItemScope, decode_item, decode_item_container};
use crate::contract::{BuildingComponent, F32, LockComponent, Req, ResourceComponent, U64Str};
use crate::wire::{WireError, WireReader, WireType};

pub(super) fn decode_storage_box(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
    stats: &mut Vec<StatPayload>,
) -> Result<(), WireError> {
    decode_projected_container(
        session,
        reader,
        t_ms,
        stats,
        "StorageBox",
        "StorageBox.container",
        "WorldContainer.inventoryProjection",
    )
}

/// Decode field 1 of a container message as an unverified item projection.
fn decode_projected_container(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
    stats: &mut Vec<StatPayload>,
    label: &'static str,
    context: &'static str,
    marker: &'static str,
) -> Result<(), WireError> {
    let Some(mut child) = projection_child(session, reader, label)? else {
        return Ok(());
    };
    session.note_unsupported(marker);
    decode_item_container(
        session,
        &mut child,
        t_ms,
        stats,
        ItemScope {
            seen_uids: None,
            context,
            include_metadata: false,
        },
    )
    .map(|_| ())
}

pub(super) fn decode_world_item(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
    stats: &mut Vec<StatPayload>,
) -> Result<(), WireError> {
    let Some(mut child) = projection_child(session, reader, "WorldItem")? else {
        return Ok(());
    };
    session.note_unsupported("WorldItem.itemProjection");
    decode_item(
        session,
        &mut child,
        t_ms,
        stats,
        ItemScope {
            seen_uids: None,
            context: "WorldItem.item",
            include_metadata: false,
        },
    )
    .map(|_| ())
}

/// Read field 1 of a container message as its projection sub-message.
fn projection_child<'a>(
    session: &mut DecoderSession,
    reader: &mut WireReader<'a>,
    label: &'static str,
) -> Result<Option<WireReader<'a>>, WireError> {
    let mut child = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        if field == 1 {
            reader.expect_wire(field, wire, WireType::LengthDelimited)?;
            seen.check(field, reader)?;
            child = Some(reader.submessage(false)?);
        } else {
            session.skip_unsupported_field(reader, label, field, wire)?;
        }
    }
    Ok(child)
}

pub(super) fn decode_building(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<BuildingComponent, WireError> {
    let mut model_id: Option<u64> = None;
    let mut grade: Option<i32> = None;
    let mut being_demolished: Option<bool> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                model_id = Some(reader.read_uint64()?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                grade = Some(reader.read_int32()?);
            }
            3 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                being_demolished = Some(reader.read_bool()?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "BuildingBlock", field, wire)?,
        }
    }
    Ok(BuildingComponent {
        model_id: Req(model_id.map(U64Str)),
        grade: Req(grade),
        being_demolished: Req(being_demolished),
    })
}

pub(super) fn decode_resource(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<ResourceComponent, WireError> {
    let mut stage: Option<i32> = None;
    let mut health: Option<F32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                stage = Some(reader.read_int32()?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                health = Some(read_f32r(reader, "BaseResource.health")?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "BaseResource", field, wire)?,
        }
    }
    Ok(ResourceComponent {
        stage: Req(stage),
        health: Req(health),
    })
}

pub(super) fn decode_code_lock(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<LockComponent, WireError> {
    let mut has_code: Option<bool> = None;
    let mut has_guest_code: Option<bool> = None;
    let mut has_auth: Option<bool> = None;
    let mut has_guest_auth: Option<bool> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            2 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                has_code = Some(reader.read_bool()?);
            }
            3 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                has_guest_code = Some(reader.read_bool()?);
            }
            4 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                has_auth = Some(reader.read_bool()?);
            }
            5 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                has_guest_auth = Some(reader.read_bool()?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "CodeLock", field, wire)?,
        }
    }
    Ok(LockComponent {
        has_code: Req(has_code),
        has_guest_code: Req(has_guest_code),
        has_auth: Req(has_auth),
        has_guest_auth: Req(has_guest_auth),
    })
}

pub(super) fn decode_lootable_corpse(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
    stats: &mut Vec<StatPayload>,
) -> Result<(), WireError> {
    let Some(mut private) = projection_child(session, reader, "LootableCorpse")? else {
        return Ok(());
    };
    decode_projected_container(
        session,
        &mut private,
        t_ms,
        stats,
        "LootableCorpse.Private",
        "LootableCorpse.inventory",
        "LootableCorpse.inventoryProjection",
    )
}
