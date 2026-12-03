//! Fixtures shared by unit tests: demo headers, wire bodies, and containers.

use crate::demo::{Header, MAGIC, RecordRef};

pub(crate) use crate::wire::encode_varint;

/// Protobuf header payload with a version and a duration field.
pub(crate) fn header_payload(duration: u64, extra: &[u8], version: u64) -> Vec<u8> {
    let mut out = vec![0x08];
    out.extend(encode_varint(version));
    out.push(0x58);
    out.extend(encode_varint(duration));
    out.extend_from_slice(extra);
    out
}

/// Build one demo container with the given header payload and records.
///
/// A `None` payload uses a 100 ms version-3 header, the usual unit-test default.
pub(crate) fn demo_bytes(payload: Option<Vec<u8>>, records: &[u8]) -> Vec<u8> {
    let payload = payload.unwrap_or_else(|| header_payload(100, b"", 3));
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(
        &u32::try_from(payload.len())
            .expect("header fits")
            .to_le_bytes(),
    );
    out.extend_from_slice(&payload);
    out.extend_from_slice(records);
    out.push(0);
    out
}

/// Write one container record frame.
pub(crate) fn frame(t_ms: i64, raw_type: u8, body: &[u8]) -> Vec<u8> {
    let size = u32::try_from(body.len())
        .expect("body fits")
        .saturating_add(1);
    let mut out = vec![0];
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&t_ms.to_le_bytes());
    out.push(raw_type);
    out.extend_from_slice(body);
    out.push(0);
    out
}

/// Header with neutral identity fields; tests set the duration and recorder.
pub(crate) fn test_header(duration_ms: u64, local_client_id: Option<u64>) -> Header {
    Header {
        version: 3,
        duration_ms,
        level: None,
        level_seed: None,
        level_size: None,
        checksum: None,
        local_client_id,
        level_url: None,
        recorded_time: None,
    }
}

/// Protobuf varint field.
pub(crate) fn scalar(field: u32, value: u64) -> Vec<u8> {
    let mut out = encode_varint(u64::from(field) << 3);
    out.extend(encode_varint(value));
    out
}

/// Protobuf length-delimited field.
pub(crate) fn msg(field: u32, body: &[u8]) -> Vec<u8> {
    let mut out = encode_varint((u64::from(field) << 3) | 2);
    out.extend(encode_varint(body.len() as u64));
    out.extend_from_slice(body);
    out
}

/// Networked component body with the given network id.
pub(crate) fn network_bytes(uid: u64) -> Vec<u8> {
    [scalar(1, uid), scalar(2, 0), scalar(3, 0)].concat()
}

/// Record view for one test body.
pub(crate) fn record_ref(raw_type: u8, body: &[u8]) -> RecordRef<'_> {
    RecordRef {
        ordinal: 0,
        offset: 100,
        t_ms: 10,
        raw_type,
        body,
    }
}
