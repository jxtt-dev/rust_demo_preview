//! Packet records for flags, sync values, and tokens.
//!
//! Flags and group tokens carry a target network id. A connection token has no
//! target id.
//!
//! `EntityFlags` and `GroupToken` use the 12-byte body
//! `[u32 target][u32 zero][u32 word]`. `EntitySync` starts with
//! `[u32 target][u32 zero][u32 kind]` and then selects a form by the remaining
//! length: 4 bytes is the short form, 8 bytes the paired form, and a longer body
//! is the named string form. Source for every field number and kind bit: not
//! recorded.
//!
//! | Record | Field or bit | Meaning |
//! | --- | --- | --- |
//! | `EntitySync` | kind 2 | short form, `f32` float value |
//! | `EntitySync` | kind 1, 128 | short form, raw `u32` value |
//! | `EntitySync` | kind 1 | paired form: first word is the secondary id, second word zero |
//! | `EntitySync` | any other kind | paired form: two raw words, no kind check |
//! | `EntitySync` | kind 3, 7, 11, 15 | named form: first word plus a length-prefixed name |
//! | `EntitySync` | kind bit `0x4` | named form carries a presence byte |
//! | `EntitySync` | kind bit `0x8` | named form carries a secondary id |

use super::super::diagnostics::DecoderSession;
use super::super::fields::{read_f32r, read_reserved_zero};
use super::super::observation::{FlagsPayload, GroupPayload, SyncPayload, TokenPayload};
use crate::contract::SyncValue;
use crate::limits::MAX_STRING_BYTES;
use crate::wire::{WireError, WireReader};

/// Kind bit that selects the presence byte in the named sync form.
const SYNC_PRESENCE_BYTE: u32 = 1 << 2;

/// Kind bit that selects the secondary id in the named sync form.
const SYNC_SECONDARY_ID: u32 = 1 << 3;

/// Read a 12-byte body of `[u32 target][4 zero][u32 word]`.
fn read_target_word(reader: &mut WireReader<'_>, label: &str) -> Result<(u64, u32), WireError> {
    if reader.remaining() != 12 {
        return Err(reader.fail(format!("{label} body must have exactly 12 bytes")));
    }
    let target = u64::from(reader.read_fixed32()?);
    read_reserved_zero(reader, &format!("{label} reserved bytes must be zero"))?;
    Ok((target, reader.read_fixed32()?))
}

pub(crate) fn decode_flags(reader: &mut WireReader<'_>) -> Result<FlagsPayload, WireError> {
    let (target_id, flags) = read_target_word(reader, "EntityFlags")?;
    Ok(FlagsPayload { target_id, flags })
}

fn sync_short_value(
    kind: u32,
    reader: &mut WireReader<'_>,
) -> Result<(SyncValue, Option<u64>), WireError> {
    if kind == 2 {
        let value = read_f32r(reader, "EntitySync.value")?;
        return Ok((SyncValue::Float { value }, None));
    }
    if kind == 1 || kind == 128 {
        let word = reader.read_fixed32()?;
        return Ok((SyncValue::Raw { value: word }, None));
    }
    Err(reader.fail("EntitySync 16-byte form requires syncKind 1, 2, or 128"))
}

/// Paired form: two raw words. Kind 1 writes the first word as the secondary id and
/// requires a zero trailing word; every other kind keeps both words raw.
fn sync_paired_ids(
    kind: u32,
    reader: &mut WireReader<'_>,
) -> Result<(SyncValue, Option<u64>), WireError> {
    let first = reader.read_fixed32()?;
    let trailing = reader.offset();
    let second = reader.read_fixed32()?;
    if kind == 1 {
        if second != 0 {
            return Err(reader.fail_at("EntitySync trailing bytes must be zero", trailing));
        }
        return Ok((SyncValue::Raw { value: 0 }, Some(u64::from(first))));
    }
    Ok((SyncValue::Raw { value: first }, Some(u64::from(second))))
}

fn sync_named_string(
    session: &mut DecoderSession,
    kind: u32,
    reader: &mut WireReader<'_>,
) -> Result<(SyncValue, Option<u64>), WireError> {
    if ![3, 7, 11, 15].contains(&kind) || reader.remaining() < 8 {
        return Err(reader.fail("EntitySync named form requires kind 3, 7, 11, or 15"));
    }
    let first = reader.read_fixed32()?;
    let name_off = reader.offset();
    let name_len_u = reader.read_fixed32()?;
    let name_len = usize::try_from(name_len_u).map_err(|_| reader.fail("length out of range"))?;
    let tail = usize::from(kind & SYNC_PRESENCE_BYTE != 0)
        + if kind & SYNC_SECONDARY_ID != 0 { 4 } else { 0 };
    if name_len == 0 || name_len > MAX_STRING_BYTES || reader.remaining() != name_len + tail {
        return Err(reader.fail_at(
            "EntitySync named form length does not match the encoded string",
            name_off,
        ));
    }
    let name_start = reader.offset();
    let name_bytes = reader.read_slice(name_len)?;
    std::str::from_utf8(name_bytes).map_err(|e| {
        reader.fail_at(
            "invalid EntitySync UTF-8 string",
            name_start + e.valid_up_to() as u64,
        )
    })?;
    // The sync contract carries no name, so the decoded string is recorded as unsupported.
    session.note_unsupported("EntitySync.namedValue");
    if kind & SYNC_PRESENCE_BYTE != 0 {
        reader.read_u8()?;
        session.note_unsupported("EntitySync.presenceByte");
    }
    let second = if kind & SYNC_SECONDARY_ID != 0 {
        Some(u64::from(reader.read_fixed32()?))
    } else {
        None
    };
    Ok((SyncValue::Raw { value: first }, second))
}

pub(crate) fn decode_sync(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<SyncPayload, WireError> {
    if reader.remaining() < 16 {
        return Err(reader.fail("EntitySync body must be at least 16 bytes"));
    }
    let target_id = u64::from(reader.read_fixed32()?);
    read_reserved_zero(reader, "EntitySync reserved bytes must be zero")?;
    let kind = reader.read_fixed32()?;
    // A 16-byte body leaves one word, a 20-byte body leaves two ids, and a longer
    // body holds the named string form.
    let (value, secondary_id) = if reader.remaining() == 4 {
        sync_short_value(kind, reader)?
    } else if reader.remaining() == 8 {
        sync_paired_ids(kind, reader)?
    } else {
        sync_named_string(session, kind, reader)?
    };
    Ok(SyncPayload {
        target_id,
        sync_kind: kind,
        value,
        secondary_id,
    })
}

pub(crate) fn decode_group(reader: &mut WireReader<'_>) -> Result<GroupPayload, WireError> {
    let (target_id, token) = read_target_word(reader, "GroupToken")?;
    Ok(GroupPayload { target_id, token })
}

pub(crate) fn decode_token(reader: &mut WireReader<'_>) -> Result<TokenPayload, WireError> {
    if reader.remaining() != 4 {
        return Err(reader.fail("ConnectionToken body must have exactly 4 bytes"));
    }
    Ok(TokenPayload {
        token: reader.read_fixed32()?,
    })
}
