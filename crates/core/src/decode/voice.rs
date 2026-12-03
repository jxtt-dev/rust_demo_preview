//! Voice payload decoding and file export.
//!
//! [`decode_voice`] parses one voice body. [`VoiceSink`] writes the complete body
//! of every voice record to `<dir>/<speaker>.bin`, in record order and in
//! append-only form, and appends one JSON object to `<dir>/index.jsonl`:
//!
//! ```text
//! {"ordinal":N,"tMs":N,"speakerId":N,"file":"<speaker>.bin","offset":N,"length":N}
//! ```
//!
//! `offset` is the byte offset of the body in its speaker file. `length` and the
//! event `bytes` field count the complete body, including its 12-byte header. The
//! wire length field counts only the payload bytes after the 12-byte header.
use super::decoder::DecodeError;
use super::fields::read_reserved_zero;
use super::observation::VoicePayload;
use crate::wire::WireReader;
use serde::Serialize;
use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Failure while exporting one voice payload.
///
/// The type is public and opaque; it is re-exported as
/// [`demo_parser_core::VoiceError`](crate::VoiceError).
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum VoiceError {
    /// Voice file or index could not be written.
    #[error("cannot write voice export file {}", path.display())]
    Io {
        /// File that failed.
        path: PathBuf,
        /// Underlying failure.
        #[source]
        source: std::io::Error,
    },
}

impl VoiceError {
    /// Attach the failing file to an I/O error.
    fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

/// Append-only voice export directory.
#[derive(Debug)]
pub(crate) struct VoiceSink {
    dir: PathBuf,
}

#[derive(Serialize)]
struct IndexEntry {
    ordinal: u64,
    #[serde(rename = "tMs")]
    t_ms: u64,
    #[serde(rename = "speakerId")]
    speaker_id: u32,
    file: String,
    offset: u32,
    length: u32,
}

impl VoiceSink {
    /// Create `dir`.
    ///
    /// # Errors
    ///
    /// Returns the file-system error when the directory cannot be created.
    pub(crate) fn new(dir: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self {
            dir: dir.to_path_buf(),
        })
    }

    /// Append one complete record body and its index entry.
    ///
    /// # Errors
    ///
    /// Returns [`VoiceError`] when a file cannot be written or the file offset
    /// does not fit the contract `u32` offset.
    pub(crate) fn write(
        &self,
        ordinal: u64,
        t_ms: u64,
        speaker: u32,
        body: &[u8],
    ) -> Result<(String, u32), VoiceError> {
        let file = format!("{speaker}.bin");
        let speaker_path = self.dir.join(&file);
        let mut handle = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&speaker_path)
            .map_err(|source| VoiceError::io(&speaker_path, source))?;
        let offset = handle
            .seek(SeekFrom::End(0))
            .map_err(|source| VoiceError::io(&speaker_path, source))?;
        let offset = u32::try_from(offset).map_err(|_| {
            VoiceError::io(
                &speaker_path,
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "voice file offset exceeds u32",
                ),
            )
        })?;
        handle
            .write_all(body)
            .map_err(|source| VoiceError::io(&speaker_path, source))?;
        let length = u32::try_from(body.len()).expect("record bodies are capped below u32::MAX");
        let entry = IndexEntry {
            ordinal,
            t_ms,
            speaker_id: speaker,
            file: file.clone(),
            offset,
            length,
        };
        let line = serde_json::to_string(&entry).expect("voice index entries are serializable");
        let index_path = self.dir.join("index.jsonl");
        let mut index = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&index_path)
            .map_err(|source| VoiceError::io(&index_path, source))?;
        writeln!(index, "{line}").map_err(|source| VoiceError::io(&index_path, source))?;
        Ok((file, offset))
    }
}

pub(crate) fn decode_voice(
    voice: Option<&mut VoiceSink>,
    reader: &mut WireReader<'_>,
    ordinal: u64,
    t_ms: u64,
    full_body: &[u8],
) -> Result<VoicePayload, DecodeError> {
    if reader.remaining() < 12 {
        return Err(DecodeError::Wire(reader.fail(
            "Voice body must have [u32 speaker][4 zero][u32 payloadLen][payload]",
        )));
    }
    let speaker = reader.read_fixed32()?;
    read_reserved_zero(reader, "Voice reserved bytes must be zero")?;
    let payload_off = reader.offset();
    let payload_len_u = reader.read_fixed32()?;
    let payload_len =
        usize::try_from(payload_len_u).map_err(|_| reader.fail("length out of range"))?;
    if payload_len != reader.remaining() {
        return Err(DecodeError::Wire(reader.fail_at(
            "Voice payload length must equal the payload bytes after the 12-byte header",
            payload_off,
        )));
    }
    reader.skip_raw(reader.remaining())?;
    let (file, offset) = match voice {
        Some(sink) => {
            let (file, offset) = sink.write(ordinal, t_ms, speaker, full_body)?;
            (Some(file), Some(offset))
        }
        None => (None, None),
    };
    let bytes = u32::try_from(full_body.len()).expect("record bodies are capped below u32::MAX");
    Ok(VoicePayload {
        speaker_id: speaker,
        bytes,
        file,
        offset,
    })
}
