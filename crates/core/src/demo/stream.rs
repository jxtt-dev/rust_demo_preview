//! Streaming reads of a demo container from a file.
//!
//! [`DemoReader`] validates the prefix and header on open, then streams one
//! borrowed [`RecordRef`] at a time into a caller-owned buffer.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use super::frame::{
    FRAME_HEADER_LEN, PREFIX_LEN, RecordLayout, check_record_count, open_demo, validate_prefix,
    validate_record,
};
use super::header::parse_header;
use super::{DemoError, Header};

/// Buffered read capacity. Most record frames fit, so each record usually
/// costs one read; larger bodies still stream into the caller's buffer.
const BUFFER_CAPACITY: usize = 256 * 1024;

/// One owned container record. Used by tests that read a demo without a buffer.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    /// Zero-based record index.
    pub(crate) ordinal: u64,
    /// File offset of the leading zero boundary.
    pub(crate) offset: u64,
    /// Record timestamp in milliseconds.
    pub(crate) t_ms: u64,
    /// Raw packet type byte.
    pub(crate) raw_type: u8,
    /// Record body without the type byte.
    pub(crate) body: Vec<u8>,
}

/// One borrowed record view over a caller-owned buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RecordRef<'a> {
    /// Zero-based record index.
    pub(crate) ordinal: u64,
    /// File offset of the leading zero boundary.
    pub(crate) offset: u64,
    /// Record timestamp in milliseconds.
    pub(crate) t_ms: u64,
    /// Raw packet type byte.
    pub(crate) raw_type: u8,
    /// Record body without the type byte.
    pub(crate) body: &'a [u8],
}

/// Read progress of a [`DemoReader`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReaderState {
    /// Records remain to be read.
    Open,
    /// The final boundary was validated.
    Ended,
    /// A record failed at this offset; later reads return `ReaderFailed` with
    /// the same offset.
    Failed { offset: u64 },
}

/// Streaming owner of a demo file handle.
#[derive(Debug)]
pub(crate) struct DemoReader {
    /// Buffered file handle positioned after the header.
    inner: BufReader<File>,
    /// Path of the open file, kept for read errors.
    path: PathBuf,
    /// File size observed at open.
    file_size: u64,
    /// Current absolute read position.
    pos: u64,
    /// Next record index.
    ordinal: u64,
    /// Previous record timestamp for regression checks.
    last_t_ms: u64,
    /// Whether records remain, have ended, or failed.
    state: ReaderState,
    /// Validated container header.
    header: Header,
    /// Raw header payload, reused by the trim header patch.
    header_payload: Vec<u8>,
}

impl DemoReader {
    /// Open `path` and validate the prefix plus header.
    ///
    /// # Errors
    ///
    /// Returns [`DemoError`] when the file is not a regular demo container.
    pub(crate) fn open(path: &Path) -> Result<Self, DemoError> {
        let (file, file_size) = open_demo(path)?;
        let mut inner = BufReader::with_capacity(BUFFER_CAPACITY, file);
        let mut pos = 0_u64;
        let (header, header_payload) = load_header(&mut inner, file_size, &mut pos, path)?;
        Ok(Self {
            inner,
            path: path.to_path_buf(),
            file_size,
            pos,
            ordinal: 0,
            last_t_ms: 0,
            state: ReaderState::Open,
            header,
            header_payload,
        })
    }

    /// Validated container header.
    #[must_use]
    pub(crate) const fn header(&self) -> &Header {
        &self.header
    }

    /// Raw header payload, without the prefix.
    #[must_use]
    pub(crate) fn header_payload(&self) -> &[u8] {
        &self.header_payload
    }

    /// Read the next owned record, or `None` at the validated end.
    ///
    /// # Errors
    ///
    /// Returns [`DemoError`] on truncated or out-of-contract input.
    #[cfg(test)]
    pub(crate) fn next_record(&mut self) -> Result<Option<Record>, DemoError> {
        let mut body = Vec::new();
        match self.next_record_into(&mut body)? {
            None => Ok(None),
            Some(view) => {
                let (ordinal, offset, t_ms, raw_type) =
                    (view.ordinal, view.offset, view.t_ms, view.raw_type);
                Ok(Some(Record {
                    ordinal,
                    offset,
                    t_ms,
                    raw_type,
                    body,
                }))
            }
        }
    }

    /// Read the next record into `body_buf` with no per-packet allocation.
    ///
    /// Body capacity is reused across calls but may grow to fit larger bodies;
    /// only the borrowed view is returned. After the final boundary, every call
    /// returns `None`. After a record error, every call returns
    /// [`DemoError::ReaderFailed`] so a failed read never looks like a clean end.
    ///
    /// # Errors
    ///
    /// Returns [`DemoError`] on truncated or out-of-contract input.
    pub(crate) fn next_record_into<'buf>(
        &mut self,
        body_buf: &'buf mut Vec<u8>,
    ) -> Result<Option<RecordRef<'buf>>, DemoError> {
        match self.state {
            ReaderState::Ended => return Ok(None),
            ReaderState::Failed { offset } => return Err(DemoError::ReaderFailed { offset }),
            ReaderState::Open => {}
        }
        match self.next_record_inner(body_buf) {
            Ok(None) => {
                self.state = ReaderState::Ended;
                Ok(None)
            }
            Ok(Some(view)) => Ok(Some(view)),
            Err(error) => {
                self.state = ReaderState::Failed {
                    offset: error.offset(),
                };
                Err(error)
            }
        }
    }

    fn next_record_inner<'buf>(
        &mut self,
        body_buf: &'buf mut Vec<u8>,
    ) -> Result<Option<RecordRef<'buf>>, DemoError> {
        let offset = self.pos;
        let mut boundary = [0_u8; 1];
        self.read_exact(&mut boundary, offset, None)?;
        if boundary != [0] {
            return Err(DemoError::ExpectedZero { offset });
        }
        if self.check_final_boundary(offset)? {
            return Ok(None);
        }
        check_record_count(self.ordinal, offset)?;
        let frame_offset = offset.saturating_add(1);
        let mut frame = [0_u8; FRAME_HEADER_LEN];
        self.read_exact(&mut frame, frame_offset, None)?;
        let (raw_type, t_ms, layout) = validate_record(
            offset,
            self.file_size,
            self.header.duration_ms,
            self.last_t_ms,
            &frame,
            |type_offset| {
                let mut type_byte = [0_u8; 1];
                self.read_exact(&mut type_byte, type_offset, None)?;
                Ok(type_byte[0])
            },
        )?;
        self.read_body_into(body_buf, &layout, raw_type)?;
        self.read_trailing(layout.trailing_offset, raw_type)?;
        let view = RecordRef {
            ordinal: self.ordinal,
            offset,
            t_ms,
            raw_type,
            body: body_buf.as_slice(),
        };
        self.ordinal = self.ordinal.saturating_add(1);
        self.last_t_ms = t_ms;
        Ok(Some(view))
    }

    /// Validate the final boundary; `true` when the stream ends here.
    fn check_final_boundary(&mut self, offset: u64) -> Result<bool, DemoError> {
        if offset != self.file_size.saturating_sub(1) {
            return Ok(false);
        }
        let mut extra = [0_u8; 1];
        loop {
            match self.inner.read(&mut extra) {
                Ok(0) => return Ok(true),
                Ok(_) => {
                    return Err(DemoError::InputGrew {
                        offset: self.file_size,
                    });
                }
                Err(source) if source.kind() == std::io::ErrorKind::Interrupted => {}
                Err(source) => {
                    return Err(DemoError::Io {
                        path: self.path.clone(),
                        offset: self.pos,
                        source,
                    });
                }
            }
        }
    }

    /// Fill `body_buf` with the record body.
    fn read_body_into(
        &mut self,
        body_buf: &mut Vec<u8>,
        layout: &RecordLayout,
        raw_type: u8,
    ) -> Result<(), DemoError> {
        body_buf.resize(layout.body_len, 0);
        if layout.body_len > 0 {
            self.read_exact(body_buf.as_mut_slice(), layout.body_start, Some(raw_type))?;
        }
        Ok(())
    }

    /// Read and validate the trailing zero after a record body.
    fn read_trailing(&mut self, trailing_offset: u64, raw_type: u8) -> Result<(), DemoError> {
        let mut trailing = [0_u8; 1];
        self.read_exact(&mut trailing, trailing_offset, Some(raw_type))?;
        if trailing != [0] {
            return Err(DemoError::TrailingZero {
                offset: trailing_offset,
                raw_type,
            });
        }
        Ok(())
    }

    fn read_exact(
        &mut self,
        buf: &mut [u8],
        offset: u64,
        raw_type: Option<u8>,
    ) -> Result<(), DemoError> {
        read_counted(
            &mut self.inner,
            buf,
            &mut self.pos,
            offset,
            raw_type,
            &self.path,
        )
    }
}

#[cfg(test)]
impl Iterator for DemoReader {
    /// Fallible record, or no item after the first failure.
    type Item = Result<Record, DemoError>;

    fn next(&mut self) -> Option<Self::Item> {
        if matches!(self.state, ReaderState::Failed { .. }) {
            return None;
        }
        match self.next_record() {
            Ok(None) => None,
            Ok(Some(record)) => Some(Ok(record)),
            Err(error) => Some(Err(error)),
        }
    }
}

/// Read and validate only the container header.
///
/// # Errors
///
/// Returns [`DemoError`] when the file is not a regular demo container.
pub fn read_header(path: &Path) -> Result<Header, DemoError> {
    let (mut file, file_size) = open_demo(path)?;
    let mut pos = 0_u64;
    Ok(load_header(&mut file, file_size, &mut pos, path)?.0)
}

/// Shared counted read that tracks the absolute cursor.
///
/// Retries `Interrupted`, preserves the request offset and filled count for
/// EOF truncation, and reports I/O failures at the current cursor.
fn read_counted<R: Read>(
    reader: &mut R,
    buf: &mut [u8],
    pos: &mut u64,
    offset: u64,
    raw_type: Option<u8>,
    path: &Path,
) -> Result<(), DemoError> {
    let mut filled = 0_usize;
    while filled < buf.len() {
        let target = &mut buf[filled..];
        match reader.read(target) {
            Ok(0) => {
                return Err(match raw_type {
                    Some(raw_type) => DemoError::TruncatedRecord {
                        offset,
                        need: buf.len(),
                        got: filled,
                        raw_type,
                    },
                    None => DemoError::Truncated {
                        offset,
                        need: buf.len(),
                        got: filled,
                    },
                });
            }
            Ok(n) => {
                filled = filled.saturating_add(n);
                *pos = pos.saturating_add(n as u64);
            }
            Err(source) if source.kind() == std::io::ErrorKind::Interrupted => {}
            Err(source) => {
                return Err(DemoError::Io {
                    path: path.to_path_buf(),
                    offset: *pos,
                    source,
                });
            }
        }
    }
    Ok(())
}

/// Read and validate the prefix plus header payload, returning the header and
/// the raw payload.
fn load_header<R: Read>(
    reader: &mut R,
    file_size: u64,
    pos: &mut u64,
    path: &Path,
) -> Result<(Header, Vec<u8>), DemoError> {
    let mut prefix = [0_u8; PREFIX_LEN];
    read_counted(reader, &mut prefix, pos, 0, None, path)?;
    let (header_len, _) = validate_prefix(&prefix, file_size)?;
    let header_len_usize = usize::try_from(header_len)
        .expect("validate_prefix bounds the header length by MAX_HEADER_BYTES");
    let mut payload = vec![0_u8; header_len_usize];
    read_counted(reader, &mut payload, pos, PREFIX_LEN as u64, None, path)?;
    Ok((parse_header(&payload)?, payload))
}
