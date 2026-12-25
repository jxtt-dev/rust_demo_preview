//! Demo container reads for version-3 Rust demo containers.
//!
//! Layout is `MAGIC + uint32 header length + protobuf header` followed by
//! zero-delimited records (`zero + size + t_ms + type + body + zero`), where
//! `size` counts the type byte and the body. Records are read in one pass,
//! either from a buffered file handle or from a borrowed buffer.

mod error;
mod frame;
mod header;
mod scan;
mod stream;

pub use error::DemoError;
pub(crate) use frame::{PREFIX_LEN, read_demo_bytes};
pub use header::Header;
#[cfg(test)]
pub(crate) use header::parse_header;
pub(crate) use scan::{DemoScanner, RecordSlice, scan_demo_bytes};
pub use stream::read_header;
pub(crate) use stream::{DemoReader, RecordRef};

/// Magic prefix of every demo container.
pub(crate) const MAGIC: &[u8; 17] = b"\x10RUST DEMO FORMAT";

#[cfg(test)]
mod tests;
