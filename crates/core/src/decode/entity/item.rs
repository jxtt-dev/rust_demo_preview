//! Item, container, and player inventory decoders.
//!
//! `ItemScope` selects the caller's duplicate UID check and catalog lookup. Every
//! container decoder rejects a repeated item slot in the same snapshot; a decoder
//! that passes `seen_uids` also rejects a repeated item UID, and the player
//! inventory and the inventory RPC use this rule.
//!
//! `Item.ownership` (field 20) repeats: each entry is one ownership property and
//! produces one stat observation.

use super::super::diagnostics::DecoderSession;
use super::super::fields::{
    SeenFields, SmallSet, check_collection_len, read_int32_field, read_uint64_field,
};
use super::super::observation::StatPayload;
use super::super::partial::PartialInventory;
use super::base::decode_ownership;
use crate::catalog::item;
use crate::contract::{Container, Item, ItemUid, Req, U64Str};
use crate::wire::{WireError, WireReader, WireType};

/// Decode scope for item and container decoding.
pub(crate) struct ItemScope<'a> {
    /// When set, the snapshot rejects a repeated item UID.
    pub(crate) seen_uids: Option<&'a mut SmallSet<u64>>,
    /// Component path used in error messages.
    pub(crate) context: &'static str,
    /// Fill `shortname` and `displayName` from the item catalog.
    pub(crate) include_metadata: bool,
}

pub(crate) fn decode_item_container(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
    stats: &mut Vec<StatPayload>,
    scope: ItemScope<'_>,
) -> Result<Container, WireError> {
    let ItemScope {
        mut seen_uids,
        context,
        include_metadata,
    } = scope;
    let mut uid: Option<u64> = None;
    let mut slots: Option<i32> = None;
    let mut items = Vec::new();
    let mut slots_seen = SmallSet::<i32>::default();
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                uid = Some(reader.read_uint64()?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                slots = Some(reader.read_int32()?);
            }
            100 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                let start = reader.offset();
                let mut child = reader.submessage(false)?;
                let item = decode_item(
                    diagnostics,
                    &mut child,
                    t_ms,
                    stats,
                    ItemScope {
                        seen_uids: seen_uids.as_deref_mut(),
                        context,
                        include_metadata,
                    },
                )?;
                if let Some(slot) = item.slot.0
                    && !slots_seen.insert(slot)
                {
                    return Err(reader.fail_at(
                        format!("{context}: duplicate item slot {slot} in supplied snapshot"),
                        start,
                    ));
                }
                check_collection_len(reader, items.len(), "ItemContainer.items")?;
                items.push(item);
            }
            _ => diagnostics.skip_unsupported_field(reader, "ItemContainer", field, wire)?,
        }
    }
    Ok(Container {
        uid: Req(uid.map(U64Str)),
        slots: Req(slots),
        items,
    })
}

pub(crate) fn decode_item(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
    stats: &mut Vec<StatPayload>,
    scope: ItemScope<'_>,
) -> Result<Item, WireError> {
    let ItemScope {
        seen_uids,
        context,
        include_metadata,
    } = scope;
    let start = reader.offset();
    let mut uid: Option<u64> = None;
    let mut item_id: Option<i32> = None;
    let mut slot: Option<i32> = None;
    let mut amount: Option<i32> = None;
    let mut skin: Option<u64> = None;
    let mut ownership_count = 0_usize;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => read_uint64_field(reader, field, wire, &mut seen, &mut uid)?,
            2 => read_int32_field(reader, field, wire, &mut seen, &mut item_id)?,
            3 => read_int32_field(reader, field, wire, &mut seen, &mut slot)?,
            4 => read_int32_field(reader, field, wire, &mut seen, &mut amount)?,
            16 => read_uint64_field(reader, field, wire, &mut seen, &mut skin)?,
            20 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                check_collection_len(reader, ownership_count, "Item.ownership")?;
                ownership_count += 1;
                let mut child = reader.submessage(false)?;
                decode_ownership(diagnostics, &mut child, t_ms, stats)?;
            }
            100 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                diagnostics.note_unsupported("Item.contentsProjection");
                let mut child = reader.submessage(false)?;
                decode_item_container(
                    diagnostics,
                    &mut child,
                    t_ms,
                    stats,
                    ItemScope {
                        seen_uids: None,
                        context,
                        include_metadata: false,
                    },
                )?;
            }
            _ => diagnostics.skip_unsupported_field(reader, "Item", field, wire)?,
        }
    }
    if let Some(set) = seen_uids
        && let Some(uid) = uid
        && !set.insert(uid)
    {
        return Err(reader.fail_at(
            format!("{context}: duplicate item UID {uid} in supplied snapshot"),
            start,
        ));
    }
    let known = if include_metadata {
        item_id.and_then(item)
    } else {
        None
    };
    Ok(Item {
        uid: Req(uid.map(ItemUid)),
        item_id: Req(item_id),
        slot: Req(slot),
        amount: Req(amount),
        skin_id: Req(skin.map(U64Str)),
        shortname: Req(known.map(|k| k.shortname.clone())),
        display_name: Req(known.map(|k| k.display_name.clone())),
    })
}

pub(super) fn decode_player_inventory(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
    stats: &mut Vec<StatPayload>,
) -> Result<PartialInventory, WireError> {
    let mut inventory = PartialInventory::default();
    let mut seen_uids = SmallSet::<u64>::default();
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1..=3 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                seen.check(field, reader)?;
                let mut child = reader.submessage(false)?;
                let (context, destination): (&'static str, &mut Option<Container>) = match field {
                    1 => ("BasePlayer.inventory.main", &mut inventory.main),
                    2 => ("BasePlayer.inventory.belt", &mut inventory.belt),
                    3 => ("BasePlayer.inventory.wear", &mut inventory.wear),
                    _ => {
                        return Err(
                            reader.fail(format!("unexpected PlayerInventory field {field}"))
                        );
                    }
                };
                let container = decode_item_container(
                    diagnostics,
                    &mut child,
                    t_ms,
                    stats,
                    ItemScope {
                        seen_uids: Some(&mut seen_uids),
                        context,
                        include_metadata: true,
                    },
                )?;
                *destination = Some(container);
            }
            _ => diagnostics.skip_unsupported_field(reader, "PlayerInventory", field, wire)?,
        }
    }
    Ok(inventory)
}
