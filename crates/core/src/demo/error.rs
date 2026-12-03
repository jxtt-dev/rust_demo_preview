//! Demo container errors.
//!
//! [`DemoError`] reports a truncated or out-of-contract `.dem` input with the
//! source byte offset and packet type when known.

use std::path::PathBuf;

use thiserror::Error;

use crate::limits::{MAX_DURATION_MS, MAX_HEADER_BYTES, MAX_INPUT_BYTES, MAX_PACKET_BYTES};

/// Invalid container, with the source byte offset and packet type when known.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum DemoError {
    /// Input is not a regular file.
    #[error("input must be a regular file")]
    NotRegularFile,
    /// File is larger than the accepted cap.
    #[error("file size {size} bytes exceeds {MAX_INPUT_BYTES}")]
    FileTooLarge {
        /// Observed file size in bytes.
        size: u64,
    },
    /// Magic prefix does not match.
    #[error("invalid demo magic at offset {offset}")]
    InvalidMagic {
        /// Byte offset of the failure.
        offset: u64,
    },
    /// Header length is outside `[1, MAX_HEADER_BYTES]`.
    #[error("header length {len} must be in [1, {MAX_HEADER_BYTES}] at offset {offset}")]
    BadHeaderLength {
        /// Byte offset of the failure.
        offset: u64,
        /// Claimed header length.
        len: u32,
    },
    /// Header claims bytes past the end of the file, or the final boundary is missing.
    #[error("truncated header or missing final boundary at offset {offset}")]
    TruncatedHeader {
        /// Byte offset of the failure.
        offset: u64,
    },
    /// Header is missing `version` or `duration_ms`.
    #[error("header requires version and duration at offset {offset}")]
    MissingVersionOrDuration {
        /// Byte offset of the failure.
        offset: u64,
    },
    /// Header version is not 3.
    #[error("unsupported demo version {version} at offset {offset}")]
    UnsupportedVersion {
        /// Byte offset of the failure.
        offset: u64,
        /// Claimed version.
        version: u32,
    },
    /// Header duration is outside `[0, MAX_DURATION_MS]`.
    #[error("duration {duration} must be in [0, {MAX_DURATION_MS}] ms at offset {offset}")]
    BadDuration {
        /// Byte offset of the failure.
        offset: u64,
        /// Claimed duration.
        duration: i64,
    },
    /// Header protobuf payload is malformed.
    #[error("invalid header")]
    InvalidHeader {
        /// Underlying wire failure with its absolute offset.
        #[source]
        source: crate::wire::WireError,
    },
    /// Fewer bytes remain than requested outside a record body.
    #[error("truncated input: need {need} bytes, got {got} at offset {offset}")]
    Truncated {
        /// Byte offset of the failure.
        offset: u64,
        /// Requested byte count.
        need: usize,
        /// Bytes actually available.
        got: usize,
    },
    /// Record body or trailing boundary is shorter than the claimed packet size.
    #[error(
        "truncated record: need {need} bytes, got {got} at offset {offset}, type 0x{raw_type:02x}"
    )]
    TruncatedRecord {
        /// Byte offset of the failure.
        offset: u64,
        /// Requested byte count.
        need: usize,
        /// Bytes actually available.
        got: usize,
        /// Raw packet type of the enclosing record.
        raw_type: u8,
    },
    /// Expected a zero boundary byte.
    #[error("expected zero boundary at offset {offset}")]
    ExpectedZero {
        /// Byte offset of the failure.
        offset: u64,
    },
    /// Expected the trailing zero after a record body.
    #[error("expected trailing zero boundary at offset {offset}, type 0x{raw_type:02x}")]
    TrailingZero {
        /// Byte offset of the failure.
        offset: u64,
        /// Raw packet type of the enclosing record.
        raw_type: u8,
    },
    /// Packet `size` is outside `[1, MAX_PACKET_BYTES]`.
    #[error("packet length {len} must be in [1, {MAX_PACKET_BYTES}] at offset {offset}")]
    BadPacketLength {
        /// Byte offset of the failure.
        offset: u64,
        /// Claimed packet size.
        len: u32,
    },
    /// Packet claims bytes past the end of the file.
    #[error("packet length {len} exceeds file bounds at offset {offset}")]
    PacketOverrun {
        /// Byte offset of the failure.
        offset: u64,
        /// Claimed packet size.
        len: u32,
    },
    /// Record timestamp is outside the header duration.
    #[error("timestamp outside header duration at offset {offset}, type 0x{raw_type:02x}")]
    BadTimestamp {
        /// Byte offset of the failure.
        offset: u64,
        /// Raw packet type of the enclosing record.
        raw_type: u8,
    },
    /// Record timestamp moved backwards.
    #[error("timestamp regression at offset {offset}, type 0x{raw_type:02x}")]
    TimestampRegression {
        /// Byte offset of the failure.
        offset: u64,
        /// Raw packet type of the enclosing record.
        raw_type: u8,
    },
    /// Record count exceeds the accepted cap.
    #[error("record count exceeds {limit} at offset {offset}")]
    TooManyRecords {
        /// Byte offset of the rejected record.
        offset: u64,
        /// Accepted record count.
        limit: usize,
    },
    /// Extra bytes appeared after the open file size.
    #[error("input grew after open at offset {offset}")]
    InputGrew {
        /// Byte offset of the failure.
        offset: u64,
    },
    /// A read already failed at `offset`; the reader yields no further records.
    #[error("reader stopped after the failure at offset {offset}")]
    ReaderFailed {
        /// Byte offset of the earlier failure.
        offset: u64,
    },
    /// Underlying file operation failed.
    #[error("i/o error for {} at offset {offset}", path.display())]
    Io {
        /// Path of the file that failed.
        path: PathBuf,
        /// Byte offset of the failure.
        offset: u64,
        /// Underlying failure.
        #[source]
        source: std::io::Error,
    },
}

impl DemoError {
    /// Byte offset of the failure.
    #[must_use]
    pub const fn offset(&self) -> u64 {
        match self {
            Self::InvalidMagic { offset }
            | Self::BadHeaderLength { offset, .. }
            | Self::TruncatedHeader { offset }
            | Self::MissingVersionOrDuration { offset }
            | Self::UnsupportedVersion { offset, .. }
            | Self::BadDuration { offset, .. }
            | Self::Truncated { offset, .. }
            | Self::TruncatedRecord { offset, .. }
            | Self::ExpectedZero { offset }
            | Self::TrailingZero { offset, .. }
            | Self::BadPacketLength { offset, .. }
            | Self::PacketOverrun { offset, .. }
            | Self::BadTimestamp { offset, .. }
            | Self::TimestampRegression { offset, .. }
            | Self::TooManyRecords { offset, .. }
            | Self::InputGrew { offset }
            | Self::ReaderFailed { offset }
            | Self::Io { offset, .. } => *offset,
            Self::InvalidHeader { source } => source.offset,
            Self::NotRegularFile | Self::FileTooLarge { .. } => 0,
        }
    }

    /// Raw packet type of the enclosing record, when known.
    #[must_use]
    pub const fn raw_type(&self) -> Option<u8> {
        match *self {
            Self::TruncatedRecord { raw_type, .. }
            | Self::TrailingZero { raw_type, .. }
            | Self::BadTimestamp { raw_type, .. }
            | Self::TimestampRegression { raw_type, .. } => Some(raw_type),
            _ => None,
        }
    }
}
