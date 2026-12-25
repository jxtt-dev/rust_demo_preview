//! In-memory scan of a borrowed `.dem` buffer.
//!
//! [`scan_demo_bytes`] applies the same checks as the streaming reader
//! and returns one [`RecordSlice`] per record.

use super::frame::{
    FRAME_HEADER_LEN, PREFIX_LEN, check_file_size, check_record_count, validate_prefix,
    validate_record,
};
use super::header::parse_header;
use super::{DemoError, Header};

/// One record location inside a borrowed `.dem` buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RecordSlice {
    /// Zero-based record index.
    pub(crate) ordinal: u64,
    /// Buffer offset of the leading zero boundary.
    pub(crate) offset: u64,
    /// Start of the body within the buffer (after the type byte).
    pub(crate) body_start: usize,
    /// End of the body within the buffer.
    pub(crate) body_end: usize,
    /// Record timestamp in milliseconds.
    pub(crate) t_ms: u64,
    /// Raw packet type byte.
    pub(crate) raw_type: u8,
}

/// One validated record with the buffer position of the next record.
struct ScannedRecord {
    slice: RecordSlice,
    next_pos: u64,
}

/// Scan a borrowed `.dem` buffer with the same checks as [`crate::demo::DemoReader`].
///
/// Returns the validated header plus one [`RecordSlice`] per record. Slice
/// offsets are absolute buffer positions; bodies are `data[body_start..body_end]`.
///
/// # Errors
///
/// Returns [`DemoError`] on the same truncated or out-of-contract inputs that
/// [`crate::demo::DemoReader::open`] and [`crate::demo::DemoReader::next_record_into`] reject.
pub(crate) fn scan_demo_bytes(data: &[u8]) -> Result<(Header, Vec<RecordSlice>), DemoError> {
    let file_size = u64::try_from(data.len()).expect("buffer length fits in u64");
    check_file_size(file_size)?;
    let (_, record_start) = validate_prefix(data, file_size)?;
    let header = read_container_header(data, record_start)?;
    let slices = scan_record_slices(data, &header, record_start, file_size)?;
    Ok((header, slices))
}

/// Record scan that a caller can stop and continue.
///
/// Applies the same checks as [`scan_demo_bytes`], but reports a broken record
/// only when the scan reaches it.
pub(crate) struct DemoScanner<'a> {
    data: &'a [u8],
    header: Header,
    file_size: u64,
    pos: u64,
    ordinal: u64,
    last_t_ms: u64,
}

impl<'a> DemoScanner<'a> {
    /// Check the container prefix and the header.
    pub(crate) fn new(data: &'a [u8]) -> Result<Self, DemoError> {
        let file_size = u64::try_from(data.len()).expect("buffer length fits in u64");
        check_file_size(file_size)?;
        let (_, record_start) = validate_prefix(data, file_size)?;
        Ok(Self {
            data,
            header: read_container_header(data, record_start)?,
            file_size,
            pos: record_start,
            ordinal: 0,
            last_t_ms: 0,
        })
    }

    /// Parsed demo header.
    pub(crate) fn header(&self) -> &Header {
        &self.header
    }

    /// Buffer offset of the next record.
    pub(crate) fn position(&self) -> usize {
        usize::try_from(self.pos).expect("buffer offsets fit in usize")
    }

    /// Scan the next record; `None` at the validated final boundary.
    pub(crate) fn next_slice(&mut self) -> Result<Option<RecordSlice>, DemoError> {
        let next = scan_next_slice(
            self.data,
            self.pos,
            self.file_size,
            self.header.duration_ms,
            self.last_t_ms,
            self.ordinal,
        )?;
        Ok(next.map(|next| {
            self.last_t_ms = next.slice.t_ms;
            self.ordinal = self.ordinal.saturating_add(1);
            self.pos = next.next_pos;
            next.slice
        }))
    }
}

/// Parse the header payload that starts after the container prefix.
fn read_container_header(data: &[u8], record_start: u64) -> Result<Header, DemoError> {
    let end = usize::try_from(record_start).expect("buffer offsets fit in usize");
    let payload = data
        .get(PREFIX_LEN..end)
        .ok_or(DemoError::TruncatedHeader {
            offset: PREFIX_LEN as u64,
        })?;
    parse_header(payload)
}

/// Scan every record after the header into slices.
fn scan_record_slices(
    data: &[u8],
    header: &Header,
    record_start: u64,
    file_size: u64,
) -> Result<Vec<RecordSlice>, DemoError> {
    let mut slices = Vec::new();
    let mut pos = record_start;
    let mut ordinal: u64 = 0;
    let mut last_t_ms: u64 = 0;
    while let Some(next) =
        scan_next_slice(data, pos, file_size, header.duration_ms, last_t_ms, ordinal)?
    {
        last_t_ms = next.slice.t_ms;
        ordinal = ordinal.saturating_add(1);
        pos = next.next_pos;
        slices.push(next.slice);
    }
    Ok(slices)
}

/// Scan one record at `offset`; `None` at the validated final boundary.
fn scan_next_slice(
    data: &[u8],
    offset: u64,
    file_size: u64,
    duration_ms: u64,
    last_t_ms: u64,
    ordinal: u64,
) -> Result<Option<ScannedRecord>, DemoError> {
    let pos_usize = usize::try_from(offset).expect("buffer offsets fit in usize");
    let Some(&boundary) = data.get(pos_usize) else {
        return Err(DemoError::Truncated {
            offset,
            need: 1,
            got: 0,
        });
    };
    if boundary != 0 {
        return Err(DemoError::ExpectedZero { offset });
    }
    if offset == file_size.saturating_sub(1) {
        return Ok(None);
    }
    check_record_count(ordinal, offset)?;
    let frame_offset = offset.saturating_add(1);
    let frame_usize = usize::try_from(frame_offset).expect("buffer offsets fit in usize");
    let Some(frame) = data.get(frame_usize..frame_usize.saturating_add(FRAME_HEADER_LEN)) else {
        return Err(DemoError::Truncated {
            offset: frame_offset,
            need: FRAME_HEADER_LEN,
            got: data.len().saturating_sub(frame_usize),
        });
    };
    let frame: &[u8; FRAME_HEADER_LEN] = frame
        .try_into()
        .expect("frame slice length is FRAME_HEADER_LEN");
    let (raw_type, t_ms, layout) = validate_record(
        offset,
        file_size,
        duration_ms,
        last_t_ms,
        frame,
        |type_offset| {
            let index = usize::try_from(type_offset).expect("buffer offsets fit in usize");
            Ok(*data
                .get(index)
                .expect("record bounds include the type byte"))
        },
    )?;
    confirm_trailing_zero(data, layout.trailing_offset, raw_type)?;
    let body_start = usize::try_from(layout.body_start).expect("buffer offsets fit in usize");
    let body_end = body_start.saturating_add(layout.body_len);
    Ok(Some(ScannedRecord {
        slice: RecordSlice {
            ordinal,
            offset,
            body_start,
            body_end,
            t_ms,
            raw_type,
        },
        next_pos: layout.trailing_offset.saturating_add(1),
    }))
}

/// Confirm the trailing boundary of one record.
///
/// Record bounds are already checked, so the trailing boundary is in the buffer.
fn confirm_trailing_zero(data: &[u8], trailing_offset: u64, raw_type: u8) -> Result<(), DemoError> {
    let index = usize::try_from(trailing_offset).expect("buffer offsets fit in usize");
    let trailing = *data
        .get(index)
        .expect("record bounds include the trailing zero");
    if trailing != 0 {
        return Err(DemoError::TrailingZero {
            offset: trailing_offset,
            raw_type,
        });
    }
    Ok(())
}
