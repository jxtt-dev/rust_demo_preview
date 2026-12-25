//! Blocks, index, and footer of a `.rustpack` file.
//!
//! Finished blocks go to the file in any order, and the index at the end says
//! where each one is. A reader needs the footer and the index to find a part,
//! so it never touches the parts that it does not need.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::sync::{Mutex, PoisonError};

use flate2::Compression;
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use zstd::zstd_safe::CParameter;

use crate::limits::{MAX_ARCHIVE_BYTES, MAX_ENTRY_BYTES};
use crate::replay::ArchiveError;

/// First and last bytes of a `.rustpack` file.
pub(super) const MAGIC: &[u8; 8] = b"RUSTPACK";
/// Layout version. A reader rejects a version that it does not know.
const VERSION: u32 = 1;
/// Magic and layout version.
const HEADER_BYTES: u64 = 12;
/// Index offset, stored index length, decoded index length, and magic.
const FOOTER_BYTES: u64 = 24;

/// Zstandard level and window, chosen by the measurements in
/// `docs/rustpack-format.md`.
const ZSTD_LEVEL: i32 = 9;
const ZSTD_WINDOW_LOG: u32 = 26;
/// Largest Zstandard block, which the window covers completely.
const ZSTD_BLOCK_BYTES: usize = 64 << 20;

/// Place of one block: offset, stored length, and decoded length.
pub(crate) type Block = [u64; 3];

/// Compression of a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Codec {
    /// A gzip member. Browsers can read it, and it has its own checksum.
    Gzip,
    /// A Zstandard frame. It finds repeats across the whole block, which packs
    /// demo data much better, but browsers cannot read it.
    Zstd,
}

impl Codec {
    /// Largest block. Gzip looks back 32 KiB only, so small blocks cost nothing
    /// and compress in parallel. A long Zstandard block finds more repeats.
    pub(super) fn block_bytes(self) -> usize {
        match self {
            Self::Gzip => 2 << 20,
            Self::Zstd => ZSTD_BLOCK_BYTES,
        }
    }

    pub(crate) fn compress(self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        match self {
            Self::Gzip => {
                let out = Vec::with_capacity(bytes.len() / 2 + 64);
                let mut encoder = GzEncoder::new(out, Compression::new(6));
                encoder.write_all(bytes)?;
                encoder.finish()
            }
            Self::Zstd => {
                let mut encoder = zstd::bulk::Compressor::new(ZSTD_LEVEL)?;
                encoder.set_parameter(CParameter::WindowLog(ZSTD_WINDOW_LOG))?;
                encoder.set_parameter(CParameter::EnableLongDistanceMatching(true))?;
                encoder.compress(bytes)
            }
        }
    }

    /// Decode a block into `out`. Fails unless the block gives exactly that
    /// many bytes.
    pub(super) fn decompress(self, stored: &[u8], out: &mut [u8]) -> io::Result<()> {
        match self {
            Self::Gzip => {
                let mut decoder = MultiGzDecoder::new(stored);
                decoder.read_exact(out)?;
                // Reading to the end also checks the checksum of the member.
                match decoder.read(&mut [0])? {
                    0 => Ok(()),
                    _ => Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "it is longer than its index entry",
                    )),
                }
            }
            Self::Zstd => {
                let length = zstd::bulk::Decompressor::new()?.decompress_to_buffer(stored, out)?;
                if length == out.len() {
                    Ok(())
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "it is shorter than its index entry",
                    ))
                }
            }
        }
    }
}

/// Appends finished blocks from several threads to one file.
pub(crate) struct Container {
    out: Mutex<(File, u64)>,
}

impl Container {
    pub(super) fn new(mut file: File) -> io::Result<Self> {
        file.write_all(MAGIC)?;
        file.write_all(&VERSION.to_le_bytes())?;
        Ok(Self {
            out: Mutex::new((file, HEADER_BYTES)),
        })
    }

    /// Append blocks next to each other. Each comes with its decoded length.
    pub(crate) fn append(&self, blocks: &[(Vec<u8>, usize)]) -> io::Result<Vec<Block>> {
        let mut out = self.out.lock().unwrap_or_else(PoisonError::into_inner);
        let (file, end) = &mut *out;
        blocks
            .iter()
            .map(|(stored, raw)| {
                file.write_all(stored)?;
                let block = [*end, stored.len() as u64, *raw as u64];
                *end += block[1];
                Ok(block)
            })
            .collect()
    }

    /// Write the index and the footer. Returns the file size.
    pub(super) fn finish(self, index: &impl Serialize) -> io::Result<u64> {
        let raw = serde_json::to_vec(index)?;
        let stored = Codec::Gzip.compress(&raw)?;
        let (mut file, at) = self
            .out
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        let length = |bytes: &[u8]| {
            u32::try_from(bytes.len()).map_err(|_| io::Error::from(io::ErrorKind::FileTooLarge))
        };
        file.write_all(&stored)?;
        file.write_all(&at.to_le_bytes())?;
        file.write_all(&length(&stored)?.to_le_bytes())?;
        file.write_all(&length(&raw)?.to_le_bytes())?;
        file.write_all(MAGIC)?;
        file.sync_all()?;
        Ok(at + stored.len() as u64 + FOOTER_BYTES)
    }
}

/// Reads blocks of a finished file.
pub(super) struct BlockReader {
    file: Mutex<File>,
    /// End of the readable blocks.
    end: u64,
}

impl BlockReader {
    /// Open a file and decode its index.
    pub(super) fn open<T: DeserializeOwned>(mut file: File) -> Result<(Self, T), PackFault> {
        let size = file.seek(SeekFrom::End(0))?;
        file.seek(SeekFrom::Start(0))?;
        let mut magic = [0; MAGIC.len()];
        let mut version = [0; 4];
        if size < HEADER_BYTES || {
            file.read_exact(&mut magic)?;
            file.read_exact(&mut version)?;
            magic != *MAGIC
        } {
            return Err(damaged("this is not a .rustpack file"));
        }
        let version = u32::from_le_bytes(version);
        if version != VERSION {
            return Err(ArchiveError::new(
                "pack file",
                "has an unknown version; open it with a newer Rust Demo Preview",
            )
            .value(version)
            .into());
        }
        if size > MAX_ARCHIVE_BYTES {
            return Err(ArchiveError::new("pack file", "is too large")
                .value(size)
                .max(MAX_ARCHIVE_BYTES)
                .into());
        }
        let cut = || damaged("the end is missing, so the file is incomplete");
        let end = size
            .checked_sub(FOOTER_BYTES)
            .filter(|end| *end >= HEADER_BYTES)
            .ok_or_else(cut)?;
        file.seek(SeekFrom::Start(end))?;
        let (mut at, mut stored, mut raw) = ([0; 8], [0; 4], [0; 4]);
        file.read_exact(&mut at)?;
        file.read_exact(&mut stored)?;
        file.read_exact(&mut raw)?;
        file.read_exact(&mut magic)?;
        if magic != *MAGIC {
            return Err(cut());
        }
        let at = u64::from_le_bytes(at);
        let stored = u64::from(u32::from_le_bytes(stored));
        let raw = u64::from(u32::from_le_bytes(raw));
        if at.checked_add(stored) != Some(end) {
            return Err(damaged("the index position is wrong"));
        }
        let mut reader = Self {
            file: Mutex::new(file),
            end,
        };
        let index = reader.block(Codec::Gzip, [at, stored, raw])?;
        let index = serde_json::from_slice(&index).map_err(|error| {
            PackFault::from(ArchiveError::new("pack index", "is malformed").detail(error))
        })?;
        reader.end = at;
        Ok((reader, index))
    }

    /// Stored bytes of one block.
    pub(super) fn stored(&self, [at, stored, _]: Block) -> Result<Vec<u8>, PackFault> {
        let inside =
            at >= HEADER_BYTES && at.checked_add(stored).is_some_and(|end| end <= self.end);
        let length = usize::try_from(stored)
            .ok()
            .filter(|length| inside && *length <= MAX_ENTRY_BYTES)
            .ok_or_else(|| damaged("a block has a wrong position"))?;
        let mut bytes = vec![0; length];
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    /// Decoded bytes of one block.
    pub(super) fn block(&self, codec: Codec, block: Block) -> Result<Vec<u8>, PackFault> {
        let length = usize::try_from(block[2])
            .ok()
            .filter(|length| *length <= MAX_ENTRY_BYTES)
            .ok_or_else(|| damaged("a block is larger than the limit"))?;
        let stored = self.stored(block)?;
        let mut out = vec![0; length];
        codec
            .decompress(&stored, &mut out)
            .map_err(|error| broken_block(&error))?;
        Ok(out)
    }
}

/// Damaged block, with the reason of the decoder.
pub(super) fn broken_block(error: &io::Error) -> PackFault {
    ArchiveError::new("pack file", "a block is damaged")
        .detail(error)
        .into()
}

/// Rule that a damaged file breaks.
pub(super) fn damaged(rule: &'static str) -> PackFault {
    ArchiveError::new("pack file", rule).into()
}

/// Failure to read a file, before the caller adds its path.
#[derive(Debug, thiserror::Error)]
pub(super) enum PackFault {
    #[error(transparent)]
    Rule(#[from] ArchiveError),
    #[error(transparent)]
    Io(#[from] io::Error),
}
