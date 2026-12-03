//! Demo header duration patching.

use crate::demo::PREFIX_LEN;
use crate::wire::{WireReader, WireType};

use super::TrimError;

/// Byte offset inside the header payload for a reader positioned at `offset`.
fn payload_offset(reader: &WireReader<'_>) -> Result<usize, TrimError> {
    usize::try_from(reader.offset().saturating_sub(PREFIX_LEN as u64))
        .map_err(|_| TrimError::MalformedHeader("header payload offset is out of range"))
}

/// Replace header field 11 with the new duration.
pub(super) fn patch_header_duration(
    payload: &[u8],
    new_duration_ms: u64,
) -> Result<Vec<u8>, TrimError> {
    let mut reader = WireReader::new(payload).with_offset(PREFIX_LEN as u64);
    let mut span: Option<(usize, usize)> = None;
    while let Some((field, wire)) = reader.read_key()? {
        if field == 11 && wire == WireType::Varint {
            let start = payload_offset(&reader)?;
            reader.read_int64()?;
            let end = payload_offset(&reader)?;
            span = Some((start, end));
        } else {
            reader.skip(wire)?;
        }
    }
    let Some((start, end)) = span else {
        return Err(TrimError::MalformedHeader(
            "header has no duration field 11",
        ));
    };
    let (Some(head), Some(tail)) = (payload.get(..start), payload.get(end..)) else {
        return Err(TrimError::MalformedHeader(
            "header duration span is out of range",
        ));
    };
    let mut out = Vec::with_capacity(payload.len() + 10);
    out.extend_from_slice(head);
    out.extend_from_slice(&crate::wire::encode_varint(new_duration_ms));
    out.extend_from_slice(tail);
    Ok(out)
}
