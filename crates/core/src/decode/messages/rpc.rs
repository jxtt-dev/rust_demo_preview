//! RPC records: inventory updates that carry item and container state.
//!
//! Only `UpdateItemContainer` and `UpdateItem` are decoded. Other method IDs
//! are recorded as unsupported and skipped.
//!
//! Source for the method hashes and field numbers: not recorded.
//!
//! | Method hash | Method | Decoded fields |
//! | --- | --- | --- |
//! | 1,571,447,769 | `UpdateItemContainer` | 1 `updateType` (varint), 2 `container` (length-delimited) |
//! | 3,559,537,971 | `UpdateItem` | 1 `item` (length-delimited) |
//!
//! Every RPC body starts with `[u64 target][u32 method]`.

use super::super::diagnostics::DecoderSession;
use super::super::entity::item::{ItemScope, decode_item, decode_item_container};
use super::super::fields::{SeenFields, SmallSet, check_collection_len};
use super::super::observation::{InventoryUpdate, StatPayload};
use crate::wire::{WireError, WireReader, WireType};

/// Stable 32-bit hash of the `UpdateItemContainer` RPC method name. The game
/// build is not recorded.
pub(crate) const METHOD_UPDATE_ITEM_CONTAINER: u32 = 1_571_447_769;

/// Stable 32-bit hash of the `UpdateItem` RPC method name. The game build is not
/// recorded.
pub(crate) const METHOD_UPDATE_ITEM: u32 = 3_559_537_971;

/// Entity patch that an inventory RPC produces.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RpcPrimary {
    /// Target network id.
    pub(crate) target: u64,
    /// Container update carried by the primary.
    pub(crate) update: InventoryUpdate,
}

/// Output of one RPC record: its optional entity patch and every ownership stat.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RpcOutcome {
    /// Ownership stats decoded from item ownership properties.
    pub(crate) stats: Vec<StatPayload>,
    /// Entity patch when the method carries one.
    pub(crate) primary: Option<RpcPrimary>,
}

fn decode_update_item_container(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
    target: u64,
) -> Result<(Option<RpcPrimary>, Vec<StatPayload>), WireError> {
    let mut stats = Vec::new();
    let mut update_type: Option<i32> = None;
    let mut pending: Vec<WireReader<'_>> = Vec::new();
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                update_type = Some(reader.read_int32()?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::LengthDelimited)?;
                check_collection_len(reader, pending.len(), "UpdateItemContainer.containers")?;
                pending.push(reader.submessage(false)?);
            }
            _ => {
                reader.skip(wire)?;
                session.note_unsupported_field("UpdateItemContainer", field);
            }
        }
    }
    if update_type != Some(1) {
        session.note_unsupported("RPCMessage.inventoryUpdateType");
        return Ok((None, stats));
    }
    let mut containers = Vec::new();
    let mut seen_containers = SmallSet::<u64>::default();
    let mut seen_uids = SmallSet::<u64>::default();
    for mut child in pending {
        let container = decode_item_container(
            session,
            &mut child,
            t_ms,
            &mut stats,
            ItemScope {
                seen_uids: Some(&mut seen_uids),
                context: "RPCMessage.UpdateItemContainer",
                include_metadata: true,
            },
        )?;
        if let Some(uid) = container.uid.0.as_ref().map(|u| u.0)
            && !seen_containers.insert(uid)
        {
            return Err(reader.fail("duplicate container UID in inventory RPC"));
        }
        containers.push(container);
    }
    session.note_inventory_rpc();
    Ok((
        Some(RpcPrimary {
            target,
            update: InventoryUpdate { containers },
        }),
        stats,
    ))
}

fn decode_update_item(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
) -> Result<Vec<StatPayload>, WireError> {
    let mut stats = Vec::new();
    let mut seen = SeenFields::default();
    let mut seen_item = false;
    while let Some((field, wire)) = reader.read_key()? {
        if field == 1 {
            reader.expect_wire(field, wire, WireType::LengthDelimited)?;
            seen.check(field, reader)?;
            seen_item = true;
            let mut child = reader.submessage(false)?;
            decode_item(
                session,
                &mut child,
                t_ms,
                &mut stats,
                ItemScope {
                    seen_uids: None,
                    context: "RPCMessage.UpdateItem",
                    include_metadata: false,
                },
            )?;
        } else {
            session.skip_unsupported_field(reader, "UpdateItem", field, wire)?;
        }
    }
    if !seen_item {
        return Err(reader.fail("UpdateItem requires its item message"));
    }
    session.note_unsupported("UpdateItem.itemProjection");
    Ok(stats)
}

pub(crate) fn decode_rpc(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
) -> Result<RpcOutcome, WireError> {
    if reader.remaining() < 12 {
        return Err(reader.fail("RPCMessage requires uint64 target and uint32 method ID"));
    }
    let target = reader.read_fixed64()?;
    let method = reader.read_fixed32()?;
    let (primary, stats) = if method == METHOD_UPDATE_ITEM_CONTAINER {
        decode_update_item_container(session, reader, t_ms, target)?
    } else if method == METHOD_UPDATE_ITEM {
        (None, decode_update_item(session, reader, t_ms)?)
    } else {
        session.note_unsupported(&format!("RPCMessage.method{method}"));
        reader.skip_raw(reader.remaining())?;
        (None, Vec::new())
    };
    Ok(RpcOutcome { stats, primary })
}
