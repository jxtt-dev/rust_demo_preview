//! Single frame validator for demo records.
//!
//! Both the streaming reader and the buffer scan use these checks, so the
//! two paths reject the same inputs with the same error.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use super::{DemoError, MAGIC};
use crate::limits::{MAX_HEADER_BYTES, MAX_INPUT_BYTES, MAX_PACKET_BYTES, MAX_RECORDS};

/// Length of the fixed container prefix: `MAGIC` plus the `uint32` header length.
pub(crate) const PREFIX_LEN: usize = MAGIC.len() + 4;
/// Offset of the little-endian header length inside the prefix.
const HEADER_LEN_OFFSET: usize = MAGIC.len();
/// Byte length of the packet `size` field at the start of a frame header.
const SIZE_LEN: usize = 4;
/// Frame header read in one piece: the size field followed by `t_ms`.
pub(crate) const FRAME_HEADER_LEN: usize = SIZE_LEN + 8;
/// Frame bytes before the type byte: leading zero, size field, and `t_ms`.
const FRAME_PREFIX_LEN: usize = 1 + FRAME_HEADER_LEN;
/// Frame bytes outside the packet `size`: leading zero, size field, `t_ms`, and trailing zero.
const FRAME_OVERHEAD: usize = FRAME_HEADER_LEN + 2;

/// Open `path` as a regular demo file and return the handle plus its checked
/// length.
///
/// The returned handle is the input for every later read, so a file that grows
/// after the check cannot bypass the metadata size check. Callers that read the
/// whole file must apply [`MAX_INPUT_BYTES`] to the result.
pub(crate) fn open_demo(path: &Path) -> Result<(File, u64), DemoError> {
    let metadata = std::fs::metadata(path).map_err(|source| DemoError::Io {
        path: path.to_path_buf(),
        offset: 0,
        source,
    })?;
    if !metadata.is_file() {
        return Err(DemoError::NotRegularFile);
    }
    let file = File::open(path).map_err(|source| DemoError::Io {
        path: path.to_path_buf(),
        offset: 0,
        source,
    })?;
    let file_size = metadata.len();
    check_file_size(file_size)?;
    Ok((file, file_size))
}

/// Read a whole demo file from one opened handle.
///
/// Reads at most [`MAX_INPUT_BYTES`] plus one byte and rejects a file that grew
/// past the limit after the metadata check.
pub(crate) fn read_demo_bytes(path: &Path) -> Result<Vec<u8>, DemoError> {
    let (file, file_size) = open_demo(path)?;
    // One allocation for the whole file; growing the buffer while reading
    // would copy it several times. The extra byte lets the read see the end.
    let mut data = Vec::with_capacity(usize::try_from(file_size).unwrap_or(0).saturating_add(1));
    file.take(MAX_INPUT_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|source| DemoError::Io {
            path: path.to_path_buf(),
            offset: data.len() as u64,
            source,
        })?;
    if data.len() as u64 > MAX_INPUT_BYTES {
        return Err(DemoError::FileTooLarge {
            size: data.len() as u64,
        });
    }
    Ok(data)
}

/// Reject a file larger than [`MAX_INPUT_BYTES`].
pub(crate) fn check_file_size(file_size: u64) -> Result<(), DemoError> {
    if file_size > MAX_INPUT_BYTES {
        return Err(DemoError::FileTooLarge { size: file_size });
    }
    Ok(())
}

/// Validate the magic and header length in a [`PREFIX_LEN`]-byte prefix.
///
/// Returns the header length and the absolute offset where records start.
pub(crate) fn validate_prefix(prefix: &[u8], file_size: u64) -> Result<(u32, u64), DemoError> {
    if prefix.len() < PREFIX_LEN {
        return Err(DemoError::Truncated {
            offset: 0,
            need: PREFIX_LEN,
            got: prefix.len(),
        });
    }
    if prefix.get(..MAGIC.len()) != Some(MAGIC.as_slice()) {
        return Err(DemoError::InvalidMagic { offset: 0 });
    }
    let len_bytes = prefix
        .get(HEADER_LEN_OFFSET..PREFIX_LEN)
        .and_then(<[u8]>::first_chunk::<4>)
        .expect("prefix length is checked above");
    let header_len = u32::from_le_bytes(*len_bytes);
    if header_len == 0 || u64::from(header_len) > MAX_HEADER_BYTES as u64 {
        return Err(DemoError::BadHeaderLength {
            offset: HEADER_LEN_OFFSET as u64,
            len: header_len,
        });
    }
    // `header_len` is capped by MAX_HEADER_BYTES, so this sum cannot overflow.
    let header_end = PREFIX_LEN as u64 + u64::from(header_len);
    // The header must leave at least the final boundary byte.
    if header_end >= file_size {
        return Err(DemoError::TruncatedHeader {
            offset: PREFIX_LEN as u64,
        });
    }
    Ok((header_len, header_end))
}

/// Packet `size` from a frame header (`size + t_ms`).
#[must_use]
pub(crate) fn frame_size(frame: &[u8; FRAME_HEADER_LEN]) -> u32 {
    let size_bytes = &frame[..SIZE_LEN];
    u32::from_le_bytes(
        size_bytes
            .try_into()
            .expect("size field length is SIZE_LEN"),
    )
}

/// Signed timestamp from a frame header.
#[must_use]
pub(crate) fn frame_time(frame: &[u8; FRAME_HEADER_LEN]) -> i64 {
    let time_bytes = &frame[SIZE_LEN..];
    i64::from_le_bytes(
        time_bytes
            .try_into()
            .expect("timestamp field length is eight bytes"),
    )
}

/// Reject a packet `size` outside `[1, MAX_PACKET_BYTES]`.
pub(crate) fn check_packet_size(size: u32, frame_offset: u64) -> Result<(), DemoError> {
    if size == 0 || u64::from(size) > MAX_PACKET_BYTES as u64 {
        return Err(DemoError::BadPacketLength {
            offset: frame_offset,
            len: size,
        });
    }
    Ok(())
}

/// Reject a record index at or past [`MAX_RECORDS`].
pub(crate) fn check_record_count(ordinal: u64, offset: u64) -> Result<(), DemoError> {
    if ordinal >= MAX_RECORDS as u64 {
        return Err(DemoError::TooManyRecords {
            offset,
            limit: MAX_RECORDS,
        });
    }
    Ok(())
}

/// Reject a record that claims bytes past the file end.
pub(crate) fn check_record_end(
    offset: u64,
    size: u32,
    file_size: u64,
    frame_offset: u64,
) -> Result<(), DemoError> {
    let Some(record_end) = offset
        .checked_add(FRAME_OVERHEAD as u64)
        .and_then(|end| end.checked_add(u64::from(size)))
    else {
        return Err(DemoError::PacketOverrun {
            offset: frame_offset,
            len: size,
        });
    };
    if record_end > file_size {
        return Err(DemoError::PacketOverrun {
            offset: frame_offset,
            len: size,
        });
    }
    Ok(())
}

/// Reject a timestamp outside the header duration or before the last record.
pub(crate) fn check_timestamp(
    t_ms_signed: i64,
    duration_ms: u64,
    last_t_ms: u64,
    time_offset: u64,
    raw_type: u8,
) -> Result<u64, DemoError> {
    let Ok(t_ms) = u64::try_from(t_ms_signed) else {
        return Err(DemoError::BadTimestamp {
            offset: time_offset,
            raw_type,
        });
    };
    if t_ms > duration_ms {
        return Err(DemoError::BadTimestamp {
            offset: time_offset,
            raw_type,
        });
    }
    if t_ms < last_t_ms {
        return Err(DemoError::TimestampRegression {
            offset: time_offset,
            raw_type,
        });
    }
    Ok(t_ms)
}

/// Byte layout of one record after its frame is validated.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RecordLayout {
    /// Offset of the type byte.
    pub(crate) type_offset: u64,
    /// Offset of the first body byte.
    pub(crate) body_start: u64,
    /// Body length in bytes.
    pub(crate) body_len: usize,
    /// Offset of the trailing zero.
    pub(crate) trailing_offset: u64,
}

/// Byte layout for a validated packet `size`.
#[must_use]
pub(crate) fn body_layout(offset: u64, size: u32) -> RecordLayout {
    let body_len =
        usize::try_from(size.saturating_sub(1)).expect("validated packet size fits in usize");
    let type_offset = offset.saturating_add(FRAME_PREFIX_LEN as u64);
    let body_start = type_offset.saturating_add(1);
    RecordLayout {
        type_offset,
        body_start,
        body_len,
        trailing_offset: body_start.saturating_add(body_len as u64),
    }
}

/// Validate one record frame and return its type byte, timestamp, and layout.
///
/// `read_type` supplies the type byte at the given offset; it runs only after
/// the packet size and record bounds are valid.
///
/// # Errors
///
/// Returns [`DemoError`] on an out-of-range size, an overrun, or a bad timestamp.
pub(crate) fn validate_record(
    offset: u64,
    file_size: u64,
    duration_ms: u64,
    last_t_ms: u64,
    frame: &[u8; FRAME_HEADER_LEN],
    read_type: impl FnOnce(u64) -> Result<u8, DemoError>,
) -> Result<(u8, u64, RecordLayout), DemoError> {
    let frame_offset = offset.saturating_add(1);
    let size = frame_size(frame);
    let t_ms_signed = frame_time(frame);
    check_packet_size(size, frame_offset)?;
    check_record_end(offset, size, file_size, frame_offset)?;
    let layout = body_layout(offset, size);
    let raw_type = read_type(layout.type_offset)?;
    let time_offset = offset.saturating_add(1).saturating_add(SIZE_LEN as u64);
    let t_ms = check_timestamp(t_ms_signed, duration_ms, last_t_ms, time_offset, raw_type)?;
    Ok((raw_type, t_ms, layout))
}
