//! Demo container header and its protobuf payload.
//!
//! [`Header`] is the validated container header. Parsing rejects
//! missing fields, wrong versions, and out-of-range durations.

use crate::limits::MAX_DURATION_MS;
use crate::wire::{WireError, WireReader, WireType};

use super::DemoError;
use super::frame::PREFIX_LEN;

/// Validated container header.
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    /// Container version; always 3.
    pub version: u32,
    /// Recording length in milliseconds.
    pub duration_ms: u64,
    /// Map level name, when present.
    pub level: Option<String>,
    /// Map seed, when present.
    pub level_seed: Option<u32>,
    /// Map size, when present.
    pub level_size: Option<u32>,
    /// Map checksum text, when present.
    pub checksum: Option<String>,
    /// Recording client identifier, when present.
    pub local_client_id: Option<u64>,
    /// Map URL, when present.
    pub level_url: Option<String>,
    /// Recording time, when present.
    pub recorded_time: Option<i64>,
}

/// Unvalidated header fields collected from the wire.
#[derive(Default)]
struct RawHeader {
    version: Option<(u32, u64)>,
    duration: Option<(i64, u64)>,
    level: Option<String>,
    level_seed: Option<u32>,
    level_size: Option<u32>,
    checksum: Option<String>,
    local_client_id: Option<u64>,
    level_url: Option<String>,
    recorded_time: Option<i64>,
}

/// Collect header fields from the protobuf payload.
fn collect_fields(data: &[u8]) -> Result<RawHeader, WireError> {
    let mut reader = WireReader::new(data).with_offset(PREFIX_LEN as u64);
    let mut state = RawHeader::default();
    while let Some((field, wire_type)) = reader.read_key()? {
        apply_header_field(&mut state, &mut reader, field, wire_type)?;
    }
    Ok(state)
}

fn apply_header_field(
    state: &mut RawHeader,
    reader: &mut WireReader<'_>,
    field: u32,
    wire_type: WireType,
) -> Result<(), WireError> {
    match field {
        1 => {
            reader.expect_wire(field, wire_type, WireType::Varint)?;
            let offset = reader.offset();
            let version = reader.read_uint32()?;
            state.version = Some((version, offset));
        }
        2 => {
            reader.expect_wire(field, wire_type, WireType::LengthDelimited)?;
            state.level = Some(reader.read_string()?);
        }
        3 => {
            reader.expect_wire(field, wire_type, WireType::Varint)?;
            state.level_seed = Some(reader.read_uint32()?);
        }
        4 => {
            reader.expect_wire(field, wire_type, WireType::Varint)?;
            state.level_size = Some(reader.read_uint32()?);
        }
        5 => {
            reader.expect_wire(field, wire_type, WireType::LengthDelimited)?;
            state.checksum = Some(reader.read_string()?);
        }
        6 => {
            reader.expect_wire(field, wire_type, WireType::Varint)?;
            state.local_client_id = Some(reader.read_uint64()?);
        }
        // Fields 7, 8, and 12 are validated but not kept.
        7 | 8 | 12 => {
            reader.expect_wire(field, wire_type, WireType::LengthDelimited)?;
            reader.skip(wire_type)?;
        }
        9 => {
            reader.expect_wire(field, wire_type, WireType::LengthDelimited)?;
            state.level_url = Some(reader.read_string()?);
        }
        10 => {
            reader.expect_wire(field, wire_type, WireType::Varint)?;
            state.recorded_time = Some(reader.read_int64()?);
        }
        11 => {
            reader.expect_wire(field, wire_type, WireType::Varint)?;
            let offset = reader.offset();
            let duration = reader.read_int64()?;
            state.duration = Some((duration, offset));
        }
        13 => {
            reader.expect_wire(field, wire_type, WireType::Varint)?;
            reader.read_bool()?;
        }
        14 => {
            reader.expect_wire(field, wire_type, WireType::Varint)?;
            reader.skip(wire_type)?;
        }
        _ => reader.skip(wire_type)?,
    }
    Ok(())
}

/// Validate version and duration, then build the header.
fn finish_header(state: RawHeader) -> Result<Header, DemoError> {
    let Some((version, version_offset)) = state.version else {
        return Err(DemoError::MissingVersionOrDuration {
            offset: PREFIX_LEN as u64,
        });
    };
    let Some((duration, duration_offset)) = state.duration else {
        return Err(DemoError::MissingVersionOrDuration {
            offset: PREFIX_LEN as u64,
        });
    };
    if version != 3 {
        return Err(DemoError::UnsupportedVersion {
            offset: version_offset,
            version,
        });
    }
    let Ok(duration_ms) = u64::try_from(duration) else {
        return Err(DemoError::BadDuration {
            offset: duration_offset,
            duration,
        });
    };
    if duration_ms > MAX_DURATION_MS {
        return Err(DemoError::BadDuration {
            offset: duration_offset,
            duration,
        });
    }
    Ok(Header {
        version,
        duration_ms,
        level: state.level,
        level_seed: state.level_seed,
        level_size: state.level_size,
        checksum: state.checksum,
        local_client_id: state.local_client_id,
        level_url: state.level_url,
        recorded_time: state.recorded_time,
    })
}

/// Parse and validate the header protobuf payload.
pub(crate) fn parse_header(data: &[u8]) -> Result<Header, DemoError> {
    let state = collect_fields(data).map_err(|source| DemoError::InvalidHeader { source })?;
    finish_header(state)
}
