//! Replay archives: open and entry reads.
//!
//! `open` and every query read the raw end records and central directory before
//! `zip::ZipArchive::new`, so the layout, entry count, duplicate names, and
//! entry attributes are checked before the ZIP parser allocates its entry
//! table.

mod query;
mod validate;

pub use query::{for_each_chat, for_each_player, is_replay};

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::de::DeserializeOwned;
use zip::{CompressionMethod, ZipArchive};

use super::error::{ArchiveError, QueryError, ReplayError};
use super::paths;
use crate::contract::{self, Checkpoint, Event, JsonKind, JsonReadError, Manifest, TimelineEntry};
use crate::limits::{
    MAX_ACTIVE_ENTITIES, MAX_ARCHIVE_BYTES, MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_MANIFEST_BYTES,
    MAX_RECORD_BYTES, MAX_TOTAL_ENTRY_BYTES,
};
use crate::state::CheckpointRecord;

/// End of central directory signature `PK\x05\x06`.
const EOCD_SIG: &[u8; 4] = b"PK\x05\x06";
/// ZIP64 end of central directory record signature `PK\x06\x06`.
const EOCD64_SIG: &[u8; 4] = b"PK\x06\x06";
/// ZIP64 end of central directory locator signature `PK\x06\x07`.
const EOCD64_LOCATOR_SIG: &[u8; 4] = b"PK\x06\x07";
/// Central directory header signature `PK\x01\x02`.
const CENTRAL_SIG: &[u8; 4] = b"PK\x01\x02";
/// Fixed length of an end of central directory record, before its comment.
const EOCD_LEN: usize = 22;
/// Largest possible distance of the end record from the file end.
const EOCD_SEARCH_LEN: u64 = 65_557;
/// Length of the ZIP64 end of central directory locator.
const EOCD64_LOCATOR_LEN: usize = 20;
/// Fixed length of a ZIP64 end of central directory record.
const EOCD64_LEN: usize = 56;
/// Length of the fixed part that the ZIP64 end record size field counts.
const EOCD64_BODY_LEN: u64 = EOCD64_LEN as u64 - 12;
/// Fixed length of a central directory header, before its name and extras.
const CENTRAL_HEADER_LEN: usize = 46;
/// General purpose flag bit 0: the entry is encrypted.
const FLAG_ENCRYPTED: u16 = 0x0001;
/// MS-DOS directory attribute bit.
const DOS_DIRECTORY: u32 = 0x10;
/// Unix file type bits in the high half of the external attributes.
const UNIX_TYPE_MASK: u32 = 0xF000;
/// Unix directory file type.
const UNIX_DIRECTORY: u32 = 0x4000;
/// Unix symbolic link file type.
const UNIX_SYMLINK: u32 = 0xA000;
/// Stored compression method code.
const METHOD_STORED: u16 = 0;
/// Deflate compression method code.
const METHOD_DEFLATED: u16 = 8;
/// Fewest JSONL records that one thread parses in one task.
const PARSE_BATCH_RECORDS: usize = 64;

fn read_entry_bounded(
    archive: &mut ZipArchive<File>,
    name: &str,
    expected: u64,
) -> Result<Vec<u8>, ReplayError> {
    let file = open_entry(archive, name)?;
    let mut limited = file.take(expected.saturating_add(1));
    let mut data = Vec::new();
    read_entry_bytes(&mut limited, name, &mut data)?;
    if data.len() as u64 != expected {
        return Err(
            ArchiveError::new("ZIP entry", "size differs from the manifest")
                .at(name)
                .value(format!("{} bytes", data.len()))
                .detail(format!("the manifest declares {expected} bytes"))
                .into(),
        );
    }
    Ok(data)
}

/// Open one entry and name it when the ZIP layer rejects it.
fn open_entry<'a>(
    archive: &'a mut ZipArchive<File>,
    name: &'a str,
) -> Result<zip::read::ZipFile<'a, File>, ReplayError> {
    archive.by_name(name).map_err(|source| {
        ArchiveError::new("ZIP entry", "cannot be opened")
            .at(name)
            .detail(source)
            .into()
    })
}

/// Read one entry to the end and name it when decompression or the CRC fails.
fn read_entry_bytes(
    reader: &mut impl Read,
    name: &str,
    out: &mut Vec<u8>,
) -> Result<(), ReplayError> {
    reader.read_to_end(out).map(|_| ()).map_err(|source| {
        ArchiveError::new("ZIP entry", "cannot be decoded")
            .at(name)
            .detail(source)
            .into()
    })
}

/// One manifest-declared entry expected in the archive.
struct ExpectedEntry {
    /// Archive path.
    path: String,
    /// Declared uncompressed bytes.
    bytes: u64,
}

fn manifest_indexes(manifest: &Manifest) -> Vec<ExpectedEntry> {
    let mut out = Vec::new();
    for item in &manifest.events {
        out.push(ExpectedEntry {
            path: item.path.clone(),
            bytes: item.bytes,
        });
    }
    for checkpoint in &manifest.checkpoints {
        for entry in &checkpoint.entries {
            out.push(ExpectedEntry {
                path: entry.path.clone(),
                bytes: entry.bytes,
            });
        }
    }
    out.push(ExpectedEntry {
        path: manifest.aux.players.path.clone(),
        bytes: manifest.aux.players.bytes,
    });
    for item in manifest
        .aux
        .chat
        .iter()
        .chain(manifest.aux.stats.iter())
        .chain(manifest.aux.activity.iter())
    {
        out.push(ExpectedEntry {
            path: item.path.clone(),
            bytes: item.bytes,
        });
    }
    if let Some(terrain) = manifest.terrain.0.as_ref() {
        for entry in [&terrain.metadata, &terrain.heights, &terrain.surface] {
            out.push(ExpectedEntry {
                path: entry.path.clone(),
                bytes: entry.bytes,
            });
        }
    }
    out
}

fn check_archive_file(path: &Path) -> Result<File, ReplayError> {
    let metadata = std::fs::metadata(path).map_err(|source| ReplayError::io(path, source))?;
    let label = path.display().to_string();
    if !metadata.is_file() {
        return Err(ArchiveError::new("replay file", "must be a regular file")
            .at(label)
            .into());
    }
    if metadata.len() > MAX_ARCHIVE_BYTES {
        return Err(
            ArchiveError::new("replay file", "exceeds the archive byte limit")
                .at(label)
                .value(format!("{} bytes", metadata.len()))
                .max(MAX_ARCHIVE_BYTES)
                .into(),
        );
    }
    File::open(path).map_err(|source| ReplayError::io(path, source))
}

/// Read exactly `buf.len()` bytes at `offset`, mapping a short read to a
/// malformed directory record.
fn read_at(file: &mut File, path: &Path, offset: u64, buf: &mut [u8]) -> Result<(), ReplayError> {
    file.seek(SeekFrom::Start(offset))
        .map_err(|source| ReplayError::io(path, source))?;
    match file.read_exact(buf) {
        Ok(()) => Ok(()),
        Err(source) if source.kind() == std::io::ErrorKind::UnexpectedEof => {
            Err(ArchiveError::zip_directory().into())
        }
        Err(source) => Err(ReplayError::io(path, source)),
    }
}

/// Entry count, central directory offset, and central directory size.
struct DirectoryEnd {
    entries: u64,
    offset: u64,
    size: u64,
    /// Offset of the end record that declares the directory.
    record_offset: u64,
}

/// Locate the one end of central directory record from the file tail.
///
/// The record must be the last plausible signature, its comment must end at the
/// file end, and no second plausible candidate may appear in the search window.
/// A second candidate would let the ZIP parser fall back to a directory that
/// this scan never checked.
///
/// A plausible record has zero disk numbers, equal entry counts (unless a
/// ZIP64 sentinel), and a declared directory that ends at or before its own
/// position (unless a ZIP64 sentinel). Entry data can contain the signature
/// bytes by chance; those bytes almost never form a plausible record, so they
/// do not count and do not reject a valid archive.
fn locate_eocd(file: &mut File, path: &Path, file_len: u64) -> Result<u64, ReplayError> {
    if file_len < EOCD_LEN as u64 {
        return Err(ArchiveError::zip_directory().into());
    }
    let tail_len = file_len.min(EOCD_SEARCH_LEN) as usize;
    let start = file_len - tail_len as u64;
    let mut tail = vec![0_u8; tail_len];
    read_at(file, path, start, &mut tail)?;
    let last = tail.len() - EOCD_LEN;
    let mut found: Option<(usize, usize)> = None;
    for index in (0..=last).rev() {
        if tail[index..index + 4] != *EOCD_SIG {
            continue;
        }
        if !is_end_record_candidate(&tail, index, start + index as u64) {
            continue;
        }
        let comment_len = u16::from_le_bytes([tail[index + 20], tail[index + 21]]) as usize;
        if index + EOCD_LEN + comment_len > tail.len() {
            continue;
        }
        if found.is_some() {
            return Err(ArchiveError::new(
                "ZIP archive",
                "holds more than one end of central directory record",
            )
            .into());
        }
        found = Some((index, comment_len));
    }
    let Some((index, comment_len)) = found else {
        return Err(ArchiveError::zip_directory().into());
    };
    if index + EOCD_LEN + comment_len != tail.len() {
        return Err(ArchiveError::zip_directory().into());
    }
    Ok(start + index as u64)
}

/// True when the bytes at `index` form an end record that `zip` could parse.
///
/// ZIP64 sentinels are treated as plausible without resolving them, because the
/// real values are in the ZIP64 record. This keeps the check simple; the full
/// ZIP64 rules run when the selected record is read.
fn is_end_record_candidate(tail: &[u8], index: usize, position: u64) -> bool {
    let disk = u16::from_le_bytes([tail[index + 4], tail[index + 5]]);
    let directory_disk = u16::from_le_bytes([tail[index + 6], tail[index + 7]]);
    if disk != 0 || directory_disk != 0 {
        return false;
    }
    let entries_on_disk = u16::from_le_bytes([tail[index + 8], tail[index + 9]]);
    let entries = u16::from_le_bytes([tail[index + 10], tail[index + 11]]);
    if entries_on_disk != u16::MAX && entries != u16::MAX && entries_on_disk != entries {
        return false;
    }
    let size = u32::from_le_bytes([
        tail[index + 12],
        tail[index + 13],
        tail[index + 14],
        tail[index + 15],
    ]);
    let offset = u32::from_le_bytes([
        tail[index + 16],
        tail[index + 17],
        tail[index + 18],
        tail[index + 19],
    ]);
    if size != u32::MAX && offset != u32::MAX {
        let directory_end = u64::from(offset) + u64::from(size);
        if directory_end > position {
            return false;
        }
    }
    true
}

/// Read the end records, using the ZIP64 records when the 32-bit fields overflow.
fn read_directory_end(
    file: &mut File,
    path: &Path,
    file_len: u64,
) -> Result<DirectoryEnd, ReplayError> {
    let eocd_offset = locate_eocd(file, path, file_len)?;
    let mut record_offset = eocd_offset;
    let mut eocd = [0_u8; EOCD_LEN];
    read_at(file, path, eocd_offset, &mut eocd)?;
    // This disk number and the central directory disk number are zero.
    if eocd[4..8] != [0, 0, 0, 0] {
        return Err(ArchiveError::zip_directory().into());
    }
    let mut entries = u64::from(u16::from_le_bytes([eocd[10], eocd[11]]));
    let mut size = u64::from(u32::from_le_bytes([eocd[12], eocd[13], eocd[14], eocd[15]]));
    let mut offset = u64::from(u32::from_le_bytes([eocd[16], eocd[17], eocd[18], eocd[19]]));
    let overflowing = entries == u64::from(u16::MAX)
        || size == u64::from(u32::MAX)
        || offset == u64::from(u32::MAX);
    if overflowing {
        if eocd_offset < EOCD64_LOCATOR_LEN as u64 {
            return Err(ArchiveError::zip_directory().into());
        }
        let mut locator = [0_u8; EOCD64_LOCATOR_LEN];
        read_at(
            file,
            path,
            eocd_offset - EOCD64_LOCATOR_LEN as u64,
            &mut locator,
        )?;
        if locator[..4] != *EOCD64_LOCATOR_SIG || locator[4..8] != [0, 0, 0, 0] {
            return Err(ArchiveError::zip_directory().into());
        }
        if u32::from_le_bytes([locator[16], locator[17], locator[18], locator[19]]) != 1 {
            return Err(ArchiveError::zip_directory().into());
        }
        let eocd64_offset = u64::from_le_bytes([
            locator[8],
            locator[9],
            locator[10],
            locator[11],
            locator[12],
            locator[13],
            locator[14],
            locator[15],
        ]);
        let mut record = [0_u8; EOCD64_LEN];
        read_at(file, path, eocd64_offset, &mut record)?;
        record_offset = eocd64_offset;
        let record_size =
            u64::from_le_bytes(record[4..12].try_into().expect("slice length is eight"));
        let version_made_by = u16::from_le_bytes([record[12], record[13]]);
        let version_needed = u16::from_le_bytes([record[14], record[15]]);
        let entries_on_disk =
            u64::from_le_bytes(record[24..32].try_into().expect("slice length is eight"));
        let entries_total =
            u64::from_le_bytes(record[32..40].try_into().expect("slice length is eight"));
        if record[..4] != *EOCD64_SIG
            || record[16..24] != [0, 0, 0, 0, 0, 0, 0, 0]
            || record_size != EOCD64_BODY_LEN
            || version_needed > VERSION_MAX
            || version_needed > version_made_by
            || entries_on_disk > entries_total
        {
            return Err(ArchiveError::zip_directory().into());
        }
        entries = entries_total;
        size = u64::from_le_bytes(record[40..48].try_into().expect("slice length is eight"));
        offset = u64::from_le_bytes(record[48..56].try_into().expect("slice length is eight"));
    }
    Ok(DirectoryEnd {
        entries,
        offset,
        size,
        record_offset,
    })
}

/// Central record version-needed ceiling: ZIP64 is 4.5.
const VERSION_MAX: u16 = 45;
/// ZIP64 extended information extra field ID.
const ZIP64_EXTRA_ID: u16 = 0x0001;
/// Length of the ZIP64 extra field that holds only the local-header offset.
const ZIP64_OFFSET_EXTRA_LEN: usize = 12;

/// Check one central directory record and add its name to the seen set.
fn check_central_entry(
    name: &str,
    method: u16,
    version_needed: u16,
    flags: u16,
    disk_start: u16,
    external: u32,
    seen: &mut FxHashSet<String>,
) -> Result<(), ReplayError> {
    if method != METHOD_STORED && method != METHOD_DEFLATED {
        return Err(ArchiveError::new(
            "ZIP entry",
            "entry uses a compression method other than stored or deflate",
        )
        .at(name)
        .into());
    }
    let kind = (external >> 16) & UNIX_TYPE_MASK;
    if flags & FLAG_ENCRYPTED != 0
        || external & DOS_DIRECTORY != 0
        || kind == UNIX_DIRECTORY
        || kind == UNIX_SYMLINK
        || name.ends_with('/')
    {
        return Err(ArchiveError::new(
            "ZIP entry",
            "entry is a directory, a symbolic link, or encrypted",
        )
        .at(name)
        .into());
    }
    if disk_start != 0 {
        return Err(
            ArchiveError::new("ZIP entry", "entry starts on another disk")
                .at(name)
                .into(),
        );
    }
    if version_needed > VERSION_MAX {
        return Err(
            ArchiveError::new("ZIP entry", "entry needs an unsupported ZIP version")
                .at(name)
                .value(version_needed)
                .max(u64::from(VERSION_MAX))
                .into(),
        );
    }
    if !seen.insert(name.to_owned()) {
        return Err(ArchiveError::new("ZIP entry", "duplicate entry")
            .at(name)
            .into());
    }
    contract::validate_entry_path(name).map_err(ReplayError::Contract)?;
    Ok(())
}

/// Check one central-directory extra field and return the local-header offset.
///
/// The writer emits no extra field, or one 12-byte ZIP64 field that holds only
/// the local-header offset. Any other field would make the ZIP parser allocate
/// metadata that the format does not use. A ZIP64 size field makes the parser
/// read a different value than this scan, so it is rejected.
fn central_local_offset(
    name: &str,
    local_offset: u32,
    compressed_size: u32,
    uncompressed_size: u32,
    extra: &[u8],
) -> Result<u64, ReplayError> {
    if compressed_size == u32::MAX || uncompressed_size == u32::MAX {
        return Err(ArchiveError::new("ZIP entry", "declares a ZIP64 size")
            .at(name)
            .into());
    }
    if local_offset != u32::MAX {
        if extra.is_empty() {
            return Ok(u64::from(local_offset));
        }
        return Err(zip64_extra_error(name));
    }
    let is_offset = extra.len() == ZIP64_OFFSET_EXTRA_LEN
        && extra[..2] == ZIP64_EXTRA_ID.to_le_bytes()
        && extra[2..4] == 8_u16.to_le_bytes();
    if !is_offset {
        return Err(zip64_extra_error(name));
    }
    Ok(u64::from_le_bytes(
        extra[4..12].try_into().expect("slice length is eight"),
    ))
}

fn zip64_extra_error(name: &str) -> ReplayError {
    ArchiveError::new(
        "ZIP entry",
        "extra field is not a ZIP64 local-header offset",
    )
    .at(name)
    .into()
}

/// Pre-scan the raw central directory: enforce the entry count, detect
/// duplicate names, and reject directory, symlink, and encrypted entries.
fn scan_central_directory(
    file: &mut File,
    path: &Path,
    end: &DirectoryEnd,
) -> Result<(), ReplayError> {
    if end.entries == 0 || end.entries > MAX_ENTRIES as u64 {
        return Err(
            ArchiveError::new("ZIP archive", "entry count is outside the allowed range")
                .value(format!("{} entries", end.entries))
                .max(MAX_ENTRIES as u64)
                .into(),
        );
    }
    let directory_end = end
        .offset
        .checked_add(end.size)
        .ok_or_else(ArchiveError::zip_directory)?;
    if directory_end > end.record_offset {
        return Err(ArchiveError::zip_directory().into());
    }
    file.seek(SeekFrom::Start(end.offset))
        .map_err(|source| ReplayError::io(path, source))?;
    let mut reader = BufReader::new(file);
    let mut seen = FxHashSet::default();
    for _ in 0..end.entries {
        let mut header = [0_u8; CENTRAL_HEADER_LEN];
        read_directory_bytes(&mut reader, path, &mut header)?;
        if header[..4] != *CENTRAL_SIG {
            return Err(ArchiveError::zip_directory().into());
        }
        let version_needed = u16::from_le_bytes([header[6], header[7]]);
        let flags = u16::from_le_bytes([header[8], header[9]]);
        let method = u16::from_le_bytes([header[10], header[11]]);
        let compressed_size = u32::from_le_bytes([header[20], header[21], header[22], header[23]]);
        let uncompressed_size =
            u32::from_le_bytes([header[24], header[25], header[26], header[27]]);
        let name_len = usize::from(u16::from_le_bytes([header[28], header[29]]));
        let extra_len = usize::from(u16::from_le_bytes([header[30], header[31]]));
        let comment_len = usize::from(u16::from_le_bytes([header[32], header[33]]));
        let disk_start = u16::from_le_bytes([header[34], header[35]]);
        let external = u32::from_le_bytes([header[38], header[39], header[40], header[41]]);
        let local_offset = u32::from_le_bytes([header[42], header[43], header[44], header[45]]);
        let mut name = vec![0_u8; name_len];
        read_directory_bytes(&mut reader, path, &mut name)?;
        let mut extra = vec![0_u8; extra_len];
        read_directory_bytes(&mut reader, path, &mut extra)?;
        let name = std::str::from_utf8(&name).map_err(|_| ArchiveError::zip_directory())?;
        check_central_entry(
            name,
            method,
            version_needed,
            flags,
            disk_start,
            external,
            &mut seen,
        )?;
        let offset = central_local_offset(
            name,
            local_offset,
            compressed_size,
            uncompressed_size,
            &extra,
        )?;
        if offset >= end.offset {
            return Err(ArchiveError::new(
                "ZIP entry",
                "local header offset is not before the central directory",
            )
            .at(name)
            .value(offset)
            .into());
        }
        if comment_len != 0 {
            return Err(
                ArchiveError::new("ZIP entry", "entry comment is not allowed")
                    .at(name)
                    .into(),
            );
        }
    }
    Ok(())
}

fn read_directory_bytes(
    reader: &mut impl BufRead,
    path: &Path,
    buf: &mut [u8],
) -> Result<(), ReplayError> {
    match reader.read_exact(buf) {
        Ok(()) => Ok(()),
        Err(source) if source.kind() == std::io::ErrorKind::UnexpectedEof => {
            Err(ArchiveError::zip_directory().into())
        }
        Err(source) => Err(ReplayError::io(path, source)),
    }
}

/// Check the compression method and decoded size of every entry.
fn check_zip_entries(
    archive: &mut ZipArchive<File>,
) -> Result<FxHashMap<String, u64>, ReplayError> {
    let mut sizes = FxHashMap::default();
    let mut total: u64 = 0;
    for index in 0..archive.len() {
        let name = archive
            .name_for_index(index)
            .map_or_else(|| format!("index {index}"), str::to_owned);
        let entry = archive.by_index(index).map_err(|source| -> ReplayError {
            ArchiveError::new("ZIP entry", "cannot be opened")
                .at(name)
                .detail(source)
                .into()
        })?;
        if entry.compression() != CompressionMethod::Stored
            && entry.compression() != CompressionMethod::Deflated
        {
            return Err(ArchiveError::new(
                "ZIP entry",
                "entry uses a compression method other than stored or deflate",
            )
            .at(entry.name())
            .into());
        }
        let size = entry.size();
        if size > MAX_ENTRY_BYTES as u64 {
            return Err(
                ArchiveError::new("ZIP entry", "exceeds the entry byte limit")
                    .at(entry.name())
                    .value(format!("{size} bytes"))
                    .max(MAX_ENTRY_BYTES as u64)
                    .into(),
            );
        }
        total += size;
        if total > MAX_TOTAL_ENTRY_BYTES {
            return Err(
                ArchiveError::new("archive", "decodes to more bytes than the total limit")
                    .value(format!("{total} bytes"))
                    .max(MAX_TOTAL_ENTRY_BYTES)
                    .into(),
            );
        }
        sizes.insert(entry.name().to_owned(), size);
    }
    Ok(sizes)
}

fn read_manifest(archive: &mut ZipArchive<File>) -> Result<Manifest, ReplayError> {
    let file = open_entry(archive, paths::MANIFEST)?;
    let declared = file.size();
    if declared > MAX_MANIFEST_BYTES as u64 {
        return Err(
            ArchiveError::new("ZIP entry", "exceeds the manifest byte limit")
                .at(paths::MANIFEST)
                .value(format!("{declared} bytes"))
                .max(MAX_MANIFEST_BYTES as u64)
                .into(),
        );
    }
    let mut limited = file.take(MAX_MANIFEST_BYTES as u64 + 1);
    let mut raw = Vec::new();
    read_entry_bytes(&mut limited, paths::MANIFEST, &mut raw)?;
    if raw.len() as u64 != declared {
        return Err(
            ArchiveError::new("ZIP entry", "size differs from the ZIP header")
                .at(paths::MANIFEST)
                .value(format!("{} bytes", raw.len()))
                .detail(format!("the ZIP header declares {declared} bytes"))
                .into(),
        );
    }
    let manifest: Manifest =
        match contract::from_slice_typed(&raw, JsonKind::Manifest, paths::MANIFEST) {
            Ok(manifest) => manifest,
            Err(JsonReadError::Contract(error)) => return Err(ReplayError::Contract(error)),
            Err(JsonReadError::Syntax(source)) => {
                return Err(ArchiveError::new(paths::MANIFEST, "invalid JSON")
                    .detail(source)
                    .into());
            }
        };
    contract::validate_manifest(&manifest, raw.len() as u64).map_err(ReplayError::Contract)?;
    Ok(manifest)
}

fn check_manifest_entries(
    manifest: &Manifest,
    sizes: &FxHashMap<String, u64>,
) -> Result<(), ReplayError> {
    let mut expected: FxHashSet<String> = FxHashSet::default();
    expected.insert(paths::MANIFEST.to_owned());
    for item in manifest_indexes(manifest) {
        if !expected.insert(item.path.clone()) {
            return Err(ArchiveError::new("ZIP entry", "duplicate entry")
                .at(item.path)
                .into());
        }
        match sizes.get(&item.path) {
            Some(size) if *size == item.bytes => {}
            Some(size) => {
                return Err(
                    ArchiveError::new("ZIP entry", "entry size differs from the manifest")
                        .at(item.path)
                        .value(format!("{size} bytes"))
                        .detail(format!("the manifest declares {} bytes", item.bytes))
                        .into(),
                );
            }
            None => {
                return Err(ArchiveError::new("ZIP entry", "entry is missing")
                    .at(item.path)
                    .detail(format!("the manifest declares {} bytes", item.bytes))
                    .into());
            }
        }
    }
    if expected.len() != sizes.len() {
        return Err(ArchiveError::new(
            "ZIP archive",
            "contains entries that the manifest does not list",
        )
        .value(format!("{} entries", sizes.len()))
        .detail(format!("the manifest lists {} entries", expected.len()))
        .into());
    }
    Ok(())
}

/// Open a ZIP after the raw central directory is pre-scanned.
///
/// The entry count, duplicate names, and entry attributes are checked before
/// `zip::ZipArchive::new` allocates its entry table.
fn open_checked_zip(path: &Path) -> Result<ZipArchive<File>, ReplayError> {
    let mut file = check_archive_file(path)?;
    let file_len = file
        .metadata()
        .map_err(|source| ReplayError::io(path, source))?
        .len();
    let end = read_directory_end(&mut file, path, file_len)?;
    scan_central_directory(&mut file, path, &end)?;
    file.seek(SeekFrom::Start(0))
        .map_err(|source| ReplayError::io(path, source))?;
    let archive = ZipArchive::new(file)?;
    if archive.len() as u64 != end.entries || archive.central_directory_start() != end.offset {
        return Err(ArchiveError::zip_directory().into());
    }
    Ok(archive)
}

/// Archive handle: the archive path plus its validated manifest.
///
/// `open` checks only the structure. `validate` also replays the timeline and
/// compares the checkpoints, auxiliary logs, player catalog, and terrain.
pub struct ReplayArchive {
    /// Archive path on disk.
    path: PathBuf,
    /// Validated manifest.
    manifest: Manifest,
}

impl ReplayArchive {
    /// Open an archive and check its structure and manifest.
    ///
    /// This does not replay the timeline. Call [`Self::validate`] before you
    /// trust checkpoint state or auxiliary logs.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] on unsafe or duplicate paths, directory,
    /// symlink, or encrypted entries, entry comments, unsupported extra
    /// fields or versions, oversized declarations, manifest mismatches, or
    /// unlisted entries.
    pub fn open(path: &Path) -> Result<Self, ReplayError> {
        let mut archive = open_checked_zip(path)?;
        let sizes = check_zip_entries(&mut archive)?;
        let manifest = read_manifest(&mut archive)?;
        check_manifest_entries(&manifest, &sizes)?;
        Ok(Self {
            path: path.to_path_buf(),
            manifest,
        })
    }

    /// Validated manifest.
    pub(crate) fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Re-open the archive for one query.
    ///
    /// Runs the same pre-scan and entry checks as [`Self::open`], then checks
    /// the sizes against the validated manifest, so a file that changed after
    /// `open` cannot reach the ZIP parser unchecked.
    fn open_zip(&self) -> Result<ZipArchive<File>, ReplayError> {
        let mut archive = open_checked_zip(&self.path)?;
        let sizes = check_zip_entries(&mut archive)?;
        check_manifest_entries(&self.manifest, &sizes)?;
        Ok(archive)
    }

    fn read_records<T: DeserializeOwned + Send>(
        archive: &mut ZipArchive<File>,
        path: &str,
        expected: u64,
        records: u64,
    ) -> Result<Vec<T>, ReplayError> {
        let data = read_entry_bounded(archive, path, expected)?;
        split_jsonl(&data, path, records)
    }

    /// Walk timeline events in index order without collecting them.
    ///
    /// Reads and checks one chunk at a time. A chunk that ends before
    /// `after_seq` is skipped, and iteration stops before a chunk that starts
    /// after `until_ms`; both bounds behave as in [`Self::events`].
    fn for_each_event(
        &self,
        archive: &mut ZipArchive<File>,
        after_seq: i64,
        until_ms: Option<u64>,
        visit: &mut dyn FnMut(Event) -> Result<(), ReplayError>,
    ) -> Result<(), ReplayError> {
        for item in &self.manifest.events {
            if item.last_seq.cast_signed() <= after_seq {
                continue;
            }
            if until_ms.is_some_and(|until| item.first_t_ms > until) {
                break;
            }
            let values: Vec<Event> =
                Self::read_records(archive, &item.path, item.bytes, item.records)?;
            let parsed = parse_timeline_chunk(values, item, self.manifest.duration_ms)?;
            for event in parsed {
                if event.seq().cast_signed() > after_seq
                    && until_ms.is_none_or(|until| event.t_ms() <= until)
                {
                    visit(event)?;
                }
            }
        }
        Ok(())
    }

    fn read_aux_log(
        &self,
        items: &[TimelineEntry],
        until_ms: Option<u64>,
        kind: &str,
    ) -> Result<Vec<Event>, ReplayError> {
        let mut archive = self.open_zip()?;
        let mut out = Vec::new();
        for item in items {
            if until_ms.is_some_and(|until| item.first_t_ms > until) {
                break;
            }
            let values: Vec<Event> =
                Self::read_records(&mut archive, &item.path, item.bytes, item.records)?;
            let parsed = parse_timeline_chunk(values, item, self.manifest.duration_ms)?;
            for event in parsed {
                check_aux_kind(&event, &item.path, kind)?;
                if until_ms.is_none_or(|until| event.t_ms() <= until) {
                    out.push(event);
                }
            }
        }
        Ok(out)
    }

    fn checkpoint_records<'a, 'b>(
        archive: &'a mut ZipArchive<File>,
        checkpoint: &'b Checkpoint,
    ) -> CheckpointShards<'a, 'b> {
        CheckpointShards::new(archive, checkpoint)
    }
}

/// Checkpoint shards fed to `World::restore` one record at a time.
///
/// A read failure stops the iterator and is kept in `error`, so the caller can
/// prefer it over the restore error that the short iterator causes.
struct CheckpointShards<'a, 'b> {
    /// Open archive handle.
    archive: &'a mut ZipArchive<File>,
    /// Unread checkpoint shard index entries.
    entries: std::slice::Iter<'b, contract::ArchiveEntry>,
    /// Records of the current shard.
    current: std::vec::IntoIter<CheckpointRecord>,
    /// First shard read failure.
    error: Option<ReplayError>,
}

impl<'a, 'b> CheckpointShards<'a, 'b> {
    fn new(archive: &'a mut ZipArchive<File>, checkpoint: &'b Checkpoint) -> Self {
        Self {
            archive,
            entries: checkpoint.entries.iter(),
            current: Vec::new().into_iter(),
            error: None,
        }
    }
}

impl Iterator for CheckpointShards<'_, '_> {
    type Item = Result<CheckpointRecord, crate::contract::ContractError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(record) = self.current.next() {
                return Some(Ok(record));
            }
            if self.error.is_some() {
                return None;
            }
            let entry = self.entries.next()?;
            match ReplayArchive::read_records::<CheckpointRecord>(
                self.archive,
                &entry.path,
                entry.bytes,
                entry.records,
            ) {
                Ok(values) => self.current = values.into_iter(),
                Err(error) => {
                    self.error = Some(error);
                    return None;
                }
            }
        }
    }
}

/// Reject a checkpoint whose entity count is above the world limit.
fn check_checkpoint_entities(checkpoint: &Checkpoint) -> Result<(), ReplayError> {
    if checkpoint.entities > MAX_ACTIVE_ENTITIES as u64 {
        return Err(
            ArchiveError::new("checkpoint", "exceeds the entity count limit")
                .value(format!("{} entities", checkpoint.entities))
                .max(MAX_ACTIVE_ENTITIES as u64)
                .into(),
        );
    }
    Ok(())
}

/// Check that an auxiliary log record has the kind its entry declares.
fn check_aux_kind(event: &Event, path: &str, kind: &str) -> Result<(), ReplayError> {
    if event.kind() == kind {
        return Ok(());
    }
    Err(
        ArchiveError::new("auxiliary log", "contains an event of the wrong kind")
            .at(path)
            .detail(format!("expected {kind}"))
            .into(),
    )
}

/// Parse one JSONL line; `index` is the record position in the entry.
fn parse_record<T: DeserializeOwned>(
    line: &[u8],
    index: usize,
    path: &str,
) -> Result<T, ReplayError> {
    if line.is_empty() {
        return Err(ArchiveError::new("JSONL entry", "contains a blank record")
            .at(path)
            .value(format!("record {index}"))
            .into());
    }
    if line.len() > MAX_RECORD_BYTES {
        return Err(
            ArchiveError::new("JSONL entry", "contains a record above the byte limit")
                .at(path)
                .value(format!("record {index}, {} bytes", line.len()))
                .max(MAX_RECORD_BYTES as u64)
                .into(),
        );
    }
    match contract::from_slice_typed(line, JsonKind::Record, path) {
        Ok(value) => Ok(value),
        Err(JsonReadError::Contract(error)) => Err(ReplayError::Contract(error)),
        Err(JsonReadError::Syntax(source)) => {
            Err(ArchiveError::new("JSONL entry", "invalid JSONL record")
                .at(path)
                .detail(format!("record {index}: {source}"))
                .into())
        }
    }
}

fn split_jsonl<T: DeserializeOwned + Send>(
    data: &[u8],
    path: &str,
    records: u64,
) -> Result<Vec<T>, ReplayError> {
    if data.is_empty() {
        if records == 0 {
            return Ok(Vec::new());
        }
        return Err(
            ArchiveError::new("JSONL entry", "record count does not match the index")
                .at(path)
                .value("0 records".to_owned())
                .detail(format!("the index declares {records} records"))
                .into(),
        );
    }
    let Some(body) = data.strip_suffix(b"\n") else {
        return Err(
            ArchiveError::new("JSONL entry", "last record is not newline-terminated")
                .at(path)
                .into(),
        );
    };
    let lines: Vec<&[u8]> = body.split(|byte| *byte == b'\n').collect();
    // Parsing takes most of the read time. The records keep the file order, and
    // the first bad record in that order is the one that is reported.
    let parsed: Vec<Result<T, ReplayError>> = lines
        .par_iter()
        .enumerate()
        .with_min_len(PARSE_BATCH_RECORDS)
        .map(|(index, line)| parse_record(line, index, path))
        .collect();
    let out = parsed
        .into_iter()
        .collect::<Result<Vec<T>, ReplayError>>()?;
    if out.len() as u64 != records {
        return Err(
            ArchiveError::new("JSONL entry", "record count does not match the index")
                .at(path)
                .value(format!("{} records", out.len()))
                .detail(format!("the index declares {records} records"))
                .into(),
        );
    }
    Ok(out)
}

fn parse_timeline_chunk(
    events: Vec<Event>,
    item: &TimelineEntry,
    duration_ms: u64,
) -> Result<Vec<Event>, ReplayError> {
    for event in &events {
        contract::validate_event_fields(event, duration_ms).map_err(ReplayError::Contract)?;
    }
    let index_mismatch = || -> ReplayError {
        ArchiveError::new(
            "timeline chunk",
            "index endpoints or record count do not match the records",
        )
        .at(item.path.clone())
        .into()
    };
    let (Some(first), Some(last)) = (events.first(), events.last()) else {
        return Err(index_mismatch());
    };
    if first.t_ms() != item.first_t_ms
        || last.t_ms() != item.last_t_ms
        || first.seq() != item.first_seq
        || last.seq() != item.last_seq
    {
        return Err(index_mismatch());
    }
    let mut previous: Option<&Event> = None;
    for event in &events {
        if let Some(before) = previous
            && (event.t_ms() < before.t_ms() || event.seq() <= before.seq())
        {
            return Err(ArchiveError::new(
                "timeline chunk",
                "sequence numbers are not strictly increasing, or a time is earlier than the previous time",
            )
            .at(item.path.clone())
            .into());
        }
        previous = Some(event);
    }
    Ok(events)
}

fn check_query_time(time: u64, duration_ms: u64) -> Result<(), ReplayError> {
    // The manifest validator rejects a duration above MAX_DURATION_MS.
    if time > duration_ms {
        return Err(QueryError::Time { t_ms: time }.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::export::test_helpers::{
        ExportInputs, export_events, fixture_events, synthetic_terrain, temp_output,
    };
    use crate::test_fixtures::test_header;
    use std::io::Read;
    use zip::ZipArchive;

    /// One entry for a hand-built ZIP, with the attribute fields under test.
    struct RawEntry<'a> {
        name: &'a str,
        data: &'a [u8],
        method: u16,
        flags: u16,
        external: u32,
        version_needed: u16,
        disk_start: u16,
        /// Central local-header offset override.
        offset: Option<u32>,
        /// Write `u32::MAX` in the central size slots.
        size_sentinel: bool,
        extra: &'a [u8],
        comment: &'a [u8],
    }

    fn entry(name: &str) -> RawEntry<'_> {
        RawEntry {
            name,
            data: b"{}\n",
            method: METHOD_STORED,
            flags: 0,
            external: 0,
            version_needed: 20,
            disk_start: 0,
            offset: None,
            size_sentinel: false,
            extra: b"",
            comment: b"",
        }
    }

    fn write_local_entries(entries: &[RawEntry<'_>]) -> (Vec<u8>, Vec<u32>) {
        let mut out = Vec::new();
        let mut offsets = Vec::new();
        for item in entries {
            offsets.push(u32::try_from(out.len()).expect("offset fits"));
            let crc = crc32fast::hash(item.data);
            let size = u32::try_from(item.data.len()).expect("size fits");
            let name_len = u16::try_from(item.name.len()).expect("name fits");
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20_u16.to_le_bytes());
            out.extend_from_slice(&item.flags.to_le_bytes());
            out.extend_from_slice(&item.method.to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(&DOS_DATE.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&name_len.to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(item.name.as_bytes());
            out.extend_from_slice(item.data);
        }
        (out, offsets)
    }

    fn write_central_records(entries: &[RawEntry<'_>], offsets: &[u32]) -> Vec<u8> {
        let mut central = Vec::new();
        for (item, offset) in entries.iter().zip(offsets) {
            let crc = crc32fast::hash(item.data);
            let size = u32::try_from(item.data.len()).expect("size fits");
            let declared = if item.size_sentinel { u32::MAX } else { size };
            let offset = item.offset.unwrap_or(*offset);
            let name_len = u16::try_from(item.name.len()).expect("name fits");
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&63_u16.to_le_bytes());
            central.extend_from_slice(&item.version_needed.to_le_bytes());
            central.extend_from_slice(&item.flags.to_le_bytes());
            central.extend_from_slice(&item.method.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&DOS_DATE.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&declared.to_le_bytes());
            central.extend_from_slice(&declared.to_le_bytes());
            central.extend_from_slice(&name_len.to_le_bytes());
            central.extend_from_slice(
                &u16::try_from(item.extra.len())
                    .expect("extra fits")
                    .to_le_bytes(),
            );
            central.extend_from_slice(
                &u16::try_from(item.comment.len())
                    .expect("comment fits")
                    .to_le_bytes(),
            );
            central.extend_from_slice(&item.disk_start.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&item.external.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(item.name.as_bytes());
            central.extend_from_slice(item.extra);
            central.extend_from_slice(item.comment);
        }
        central
    }

    /// Build a ZIP with raw headers so that the test controls every field.
    ///
    /// `declared` overrides the entry count in the end record. `zip64` writes
    /// ZIP64 end records and puts the declared count there.
    fn craft_zip(entries: &[RawEntry<'_>], declared: Option<u64>, zip64: bool) -> Vec<u8> {
        let (mut out, offsets) = write_local_entries(entries);
        let central = write_central_records(entries, &offsets);
        let central_start = u32::try_from(out.len()).expect("offset fits");
        let central_size = u32::try_from(central.len()).expect("size fits");
        out.extend_from_slice(&central);
        let count = declared.unwrap_or(entries.len() as u64);
        if zip64 {
            let eocd64_offset = out.len() as u64;
            out.extend_from_slice(b"PK\x06\x06");
            out.extend_from_slice(&44_u64.to_le_bytes());
            out.extend_from_slice(&45_u16.to_le_bytes());
            out.extend_from_slice(&45_u16.to_le_bytes());
            out.extend_from_slice(&0_u32.to_le_bytes());
            out.extend_from_slice(&0_u32.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&u64::from(central_size).to_le_bytes());
            out.extend_from_slice(&u64::from(central_start).to_le_bytes());
            out.extend_from_slice(b"PK\x06\x07");
            out.extend_from_slice(&0_u32.to_le_bytes());
            out.extend_from_slice(&eocd64_offset.to_le_bytes());
            out.extend_from_slice(&1_u32.to_le_bytes());
        }
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        let (small_count, small_size, small_offset) = if zip64 {
            (u16::MAX, u32::MAX, u32::MAX)
        } else {
            (
                u16::try_from(count).expect("count fits"),
                central_size,
                central_start,
            )
        };
        out.extend_from_slice(&small_count.to_le_bytes());
        out.extend_from_slice(&small_count.to_le_bytes());
        out.extend_from_slice(&small_size.to_le_bytes());
        out.extend_from_slice(&small_offset.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out
    }

    const DOS_DATE: u16 = 0x0021;

    fn write_crafted(dir: &tempfile::TempDir, bytes: &[u8]) -> PathBuf {
        let path = dir.path().join("crafted.rustreplay");
        std::fs::write(&path, bytes).expect("write works");
        path
    }

    fn open_crafted(entries: &[RawEntry<'_>], declared: Option<u64>, zip64: bool) -> ReplayError {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = write_crafted(&dir, &craft_zip(entries, declared, zip64));
        match ReplayArchive::open(&path) {
            Ok(_) => panic!("crafted archive is accepted"),
            Err(error) => error,
        }
    }

    #[test]
    fn duplicate_entry_names_are_rejected() {
        let error = open_crafted(
            &[entry("events/000000.jsonl"), entry("events/000000.jsonl")],
            None,
            false,
        );
        let text = error.to_string();
        assert!(
            text.contains("duplicate entry") && text.contains("events/000000.jsonl"),
            "the error names the rule and the path: {text}"
        );
    }

    #[test]
    fn entry_count_limit_runs_before_the_zip_parser() {
        let error = open_crafted(
            &[entry("manifest.json")],
            Some(MAX_ENTRIES as u64 + 1),
            false,
        );
        let text = error.to_string();
        assert!(
            text.contains("entry count is outside the allowed range")
                && text.contains(&MAX_ENTRIES.to_string()),
            "the error names the count and the limit: {text}"
        );
    }

    #[test]
    fn zip64_entry_count_limit_is_read() {
        let error = open_crafted(
            &[entry("manifest.json")],
            Some(MAX_ENTRIES as u64 + 1),
            true,
        );
        let text = error.to_string();
        assert!(
            text.contains("entry count is outside the allowed range")
                && text.contains(&MAX_ENTRIES.to_string()),
            "the error names the count and the limit: {text}"
        );
    }

    #[test]
    fn directory_symlink_and_encrypted_entries_are_rejected() {
        // Each entry has a normal name, so only the attributes can reject it.
        let mut unix_directory = entry("events");
        unix_directory.external = UNIX_DIRECTORY << 16;
        let mut dos_directory = entry("events");
        dos_directory.external = DOS_DIRECTORY;
        let mut symlink = entry("events/link");
        symlink.external = UNIX_SYMLINK << 16;
        let mut encrypted = entry("events/encrypted.jsonl");
        encrypted.flags = FLAG_ENCRYPTED;
        for item in [&unix_directory, &dos_directory, &symlink, &encrypted] {
            let error = open_crafted(std::slice::from_ref(item), None, false);
            let text = error.to_string();
            assert!(
                text.contains("directory, a symbolic link, or encrypted")
                    && text.contains(item.name),
                "{} is rejected by its attributes: {text}",
                item.name
            );
        }
    }

    #[test]
    fn a_query_rechecks_an_archive_that_changed_after_open() {
        let (_dir, output) = temp_output();
        let header = test_header(31_000, Some(9_007_199_254_740_995));
        export_events(ExportInputs {
            events: fixture_events(),
            header: &header,
            output: &output,
            input_bytes: 0,
            terrain: None,
        })
        .expect("export works");
        let archive = ReplayArchive::open(&output).expect("archive opens");
        let duplicate = craft_zip(
            &[entry("manifest.json"), entry("manifest.json")],
            None,
            false,
        );
        std::fs::write(&output, duplicate).expect("rewrite works");
        let Err(error) = archive.open_zip() else {
            panic!("a changed archive must be re-checked");
        };
        assert!(
            error.to_string().contains("duplicate entry"),
            "the query pre-scan rejects the changed file: {error}"
        );
    }

    #[test]
    fn unsupported_central_fields_and_comments_are_rejected() {
        let mut comment = entry("manifest.json");
        comment.comment = b"note";
        let text = open_crafted(&[comment], None, false).to_string();
        assert!(
            text.contains("entry comment is not allowed"),
            "the error names the rule: {text}"
        );

        let mut extra = entry("manifest.json");
        extra.extra = b"\x02\x00\x04\x00abcd";
        let text = open_crafted(&[extra], None, false).to_string();
        assert!(
            text.contains("extra field is not a ZIP64 local-header offset"),
            "the error names the rule: {text}"
        );

        let mut other_disk = entry("manifest.json");
        other_disk.disk_start = 1;
        let text = open_crafted(&[other_disk], None, false).to_string();
        assert!(
            text.contains("entry starts on another disk"),
            "the error names the rule: {text}"
        );

        let mut newer = entry("manifest.json");
        newer.version_needed = VERSION_MAX + 1;
        let text = open_crafted(&[newer], None, false).to_string();
        assert!(
            text.contains("needs an unsupported ZIP version"),
            "the error names the rule: {text}"
        );
    }

    #[test]
    fn unsupported_compression_and_offsets_are_rejected() {
        let mut method = entry("manifest.json");
        method.method = 14;
        let text = open_crafted(&[method], None, false).to_string();
        assert!(
            text.contains("compression method other than stored or deflate")
                && text.contains("manifest.json"),
            "the error names the method rule and the path: {text}"
        );

        let mut offset = entry("manifest.json");
        offset.offset = Some(1_000_000);
        let text = open_crafted(&[offset], None, false).to_string();
        assert!(
            text.contains("local header offset is not before the central directory")
                && text.contains("manifest.json"),
            "the error names the offset rule and the path: {text}"
        );
    }

    /// One valid 12-byte ZIP64 extra field that holds a local-header offset.
    const ZIP64_OFFSET_EXTRA: [u8; 12] = [1, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    #[test]
    fn zip64_sentinels_must_match_the_offset_extra() {
        let mut absent = entry("manifest.json");
        absent.offset = Some(u32::MAX);
        let text = open_crafted(&[absent], None, false).to_string();
        assert!(
            text.contains("extra field is not a ZIP64 local-header offset"),
            "a sentinel offset needs the extra field: {text}"
        );

        let mut sizes = entry("manifest.json");
        sizes.size_sentinel = true;
        sizes.offset = Some(u32::MAX);
        sizes.extra = &ZIP64_OFFSET_EXTRA;
        let text = open_crafted(&[sizes], None, false).to_string();
        assert!(
            text.contains("declares a ZIP64 size"),
            "a ZIP64 size slot is rejected: {text}"
        );

        let mut extra = entry("manifest.json");
        extra.extra = &ZIP64_OFFSET_EXTRA;
        let text = open_crafted(&[extra], None, false).to_string();
        assert!(
            text.contains("extra field is not a ZIP64 local-header offset"),
            "an offset extra needs the sentinel: {text}"
        );

        // The pre-scan accepts the one valid form; the manifest content fails later.
        let mut valid = entry("manifest.json");
        valid.data = b"{}";
        valid.offset = Some(u32::MAX);
        valid.extra = &ZIP64_OFFSET_EXTRA;
        let error = open_crafted(&[valid], None, false);
        let text = error.to_string();
        assert!(
            text.contains("manifest.json") && text.contains("invalid JSON"),
            "the ZIP64 offset form reaches the manifest parser: {text}"
        );
    }

    #[test]
    fn a_second_end_record_is_rejected() {
        let mut bytes = craft_zip(&[entry("manifest.json")], None, false);
        let real = bytes.split_off(bytes.len() - EOCD_LEN);
        bytes.extend_from_slice(EOCD_SIG);
        bytes.extend_from_slice(&[0_u8; 18]);
        bytes.extend_from_slice(&real);
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = write_crafted(&dir, &bytes);
        let Err(error) = ReplayArchive::open(&path) else {
            panic!("a second end record is accepted");
        };
        assert!(
            error
                .to_string()
                .contains("more than one end of central directory record"),
            "the error names the layout rule: {error}"
        );
    }

    #[test]
    fn an_implausible_signature_in_entry_data_is_not_a_second_end_record() {
        use crate::replay::zip::{RawZipWriter, compress_entry};
        let header = test_header(31_000, Some(9_007_199_254_740_995));
        let terrain = synthetic_terrain();
        let (_dir, output) = temp_output();
        export_events(ExportInputs {
            events: fixture_events(),
            header: &header,
            output: &output,
            input_bytes: 0,
            terrain: Some(&terrain),
        })
        .expect("export works");
        let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
        {
            let file = File::open(&output).expect("open works");
            let mut archive = ZipArchive::new(file).expect("zip opens");
            for index in 0..archive.len() {
                let mut item = archive.by_index(index).expect("entry opens");
                let name = item.name().to_owned();
                let mut data = Vec::new();
                item.read_to_end(&mut data).expect("read works");
                entries.push((name, data));
            }
        }
        // Nonzero disk numbers and a count mismatch make this signature
        // implausible, so it must not count as a second end record.
        let mut decoy = b"PK\x05\x06".to_vec();
        decoy.extend_from_slice(&[1, 0, 0, 0, 1, 0, 2, 0]);
        decoy.extend_from_slice(&[0; 8]);
        decoy.extend_from_slice(&[0; 2]);
        let mut chunk = Vec::new();
        chunk.extend_from_slice(
            &u32::try_from(decoy.len())
                .expect("chunk data fits")
                .to_be_bytes(),
        );
        chunk.extend_from_slice(b"ruSt");
        chunk.extend_from_slice(&decoy);
        let mut crc = crc32fast::Hasher::new();
        crc.update(b"ruSt");
        crc.update(&decoy);
        chunk.extend_from_slice(&crc.finalize().to_be_bytes());
        let surface = entries
            .iter_mut()
            .find(|(name, _)| name == "terrain/surface.png")
            .expect("the surface is an entry");
        let split = surface.1.len() - 12;
        surface.1.splice(split..split, chunk);
        let surface_bytes = u64::try_from(surface.1.len()).expect("the surface length fits");
        let manifest_data = entries
            .iter()
            .find(|(name, _)| name == "manifest.json")
            .expect("the manifest is an entry");
        let mut manifest: Manifest =
            serde_json::from_slice(&manifest_data.1).expect("manifest decodes");
        manifest
            .terrain
            .0
            .as_mut()
            .expect("the archive holds terrain")
            .surface
            .bytes = surface_bytes;
        let encoded = serde_json::to_vec(&manifest).expect("manifest encodes");
        entries
            .iter_mut()
            .find(|(name, _)| name == "manifest.json")
            .expect("the manifest is an entry")
            .1 = encoded;
        let file = File::create(&output).expect("rewrite works");
        let mut writer = RawZipWriter::create(file, output.clone());
        for (name, data) in entries {
            let prepared = compress_entry(name, &data, CompressionMethod::Stored, 0)
                .expect("entry compresses");
            writer.write_prepared(&prepared).expect("entry writes");
        }
        writer.finish().expect("zip finishes");
        let archive = ReplayArchive::open(&output).expect("the archive opens");
        archive.validate().expect("the archive validates");
    }

    #[test]
    fn bytes_after_the_end_record_comment_are_rejected() {
        let mut bytes = craft_zip(&[entry("manifest.json")], None, false);
        bytes.push(0);
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = write_crafted(&dir, &bytes);
        let Err(error) = ReplayArchive::open(&path) else {
            panic!("trailing bytes are accepted");
        };
        assert!(
            error
                .to_string()
                .contains("the directory is malformed or uses an unsupported layout"),
            "the error names the layout rule: {error}"
        );
    }

    #[test]
    fn zip64_end_record_size_and_version_are_checked() {
        let base = craft_zip(&[entry("manifest.json")], Some(1), true);
        let eocd64 = base.len() - EOCD_LEN - EOCD64_LOCATOR_LEN - EOCD64_LEN;
        let mut bad_size = base.clone();
        bad_size[eocd64 + 4..eocd64 + 12].copy_from_slice(&0_u64.to_le_bytes());
        let mut bad_version = base;
        bad_version[eocd64 + 14..eocd64 + 16].copy_from_slice(&46_u16.to_le_bytes());
        for bytes in [bad_size, bad_version] {
            let dir = tempfile::TempDir::new().expect("temp dir");
            let path = write_crafted(&dir, &bytes);
            let Err(error) = ReplayArchive::open(&path) else {
                panic!("a bad ZIP64 end record is accepted");
            };
            assert!(
                error
                    .to_string()
                    .contains("the directory is malformed or uses an unsupported layout"),
                "the error names the layout rule: {error}"
            );
        }
    }

    #[test]
    fn a_manifest_above_the_byte_limit_is_rejected_by_size() {
        let data = vec![b'x'; MAX_MANIFEST_BYTES + 1];
        let mut item = entry("manifest.json");
        item.data = &data;
        let text = open_crafted(&[item], None, false).to_string();
        assert!(
            text.contains("exceeds the manifest byte limit")
                && text.contains(&MAX_MANIFEST_BYTES.to_string()),
            "the error names the limit and the value: {text}"
        );
    }

    #[test]
    fn hostile_zip_inputs_rejected() {
        use crate::replay::zip::{RawZipWriter, compress_entry};
        let header = test_header(31_000, Some(9_007_199_254_740_995));
        let (_dir, output) = temp_output();
        export_events(ExportInputs {
            events: fixture_events(),
            header: &header,
            output: &output,
            input_bytes: 0,
            terrain: None,
        })
        .expect("export works");
        let raw = std::fs::read(&output).expect("read archive");
        std::fs::write(&output, &raw[..raw.len() - 1]).expect("truncate works");
        assert!(matches!(
            ReplayArchive::open(&output),
            Err(ReplayError::Archive(_))
        ));
        export_events(ExportInputs {
            events: fixture_events(),
            header: &header,
            output: &output,
            input_bytes: 0,
            terrain: None,
        })
        .expect("export works again");
        {
            let file = File::open(&output).expect("open works");
            let mut archive = ZipArchive::new(file).expect("zip opens");
            let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
            for index in 0..archive.len() {
                let mut item = archive.by_index(index).expect("entry opens");
                let mut data = Vec::new();
                item.read_to_end(&mut data).expect("read works");
                entries.push((item.name().to_owned(), data));
            }
            drop(archive);
            let file = File::create(&output).expect("rewrite works");
            let mut writer = RawZipWriter::create(file, output.clone());
            for (name, data) in entries {
                let prepared = compress_entry(name, &data, CompressionMethod::Stored, 0)
                    .expect("entry starts");
                writer.write_prepared(&prepared).expect("entry writes");
            }
            let prepared =
                compress_entry("../unsafe".to_owned(), b"{}", CompressionMethod::Stored, 0);
            assert!(matches!(prepared, Err(ReplayError::Contract(_))));
            writer.finish().expect("zip finishes");
        }
        // The rewritten archive is still valid.
        ReplayArchive::open(&output).expect("rewritten archive opens");
    }

    #[test]
    fn jsonl_records_keep_their_order_and_the_first_bad_one_is_reported() {
        let count = PARSE_BATCH_RECORDS * 20;
        let mut lines: Vec<String> = (0..count).map(|index| index.to_string()).collect();
        let read = |lines: &[String]| {
            let text = lines.join("\n") + "\n";
            split_jsonl::<u64>(text.as_bytes(), "events/000000.jsonl", lines.len() as u64)
        };
        let values = read(&lines).expect("valid records");
        assert!(values.into_iter().eq(0..count as u64));

        lines[count - 1] = "x".to_owned();
        lines[count / 2] = "x".to_owned();
        lines[count / 2 + 1].clear();
        let error = read(&lines).expect_err("bad records").to_string();
        assert!(error.contains(&format!("record {}:", count / 2)), "{error}");
    }
}
