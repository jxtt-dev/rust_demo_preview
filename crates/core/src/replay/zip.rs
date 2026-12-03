//! Raw ZIP writer: stored, deflate, and ZIP64 archives.
//!
//! The writer exists instead of `zip::ZipWriter` for two reasons: it compresses
//! entries in parallel on rayon before the write, and it produces byte-identical
//! output for the same entries on every run. Entries are written with sizes
//! known up front, so no data descriptors are used.
//!
//! Entry paths are ASCII (see [`contract::validate_entry_path`]), so the UTF-8
//! name flag is never set. One entry is capped at [`MAX_ENTRY_BYTES`], so only
//! the central-directory local-header offset and the end records can need ZIP64.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use rustc_hash::FxHashSet;
use zip::CompressionMethod;

use super::error::{ArchiveError, ReplayError};
use crate::contract;
use crate::limits::MAX_ENTRY_BYTES;

/// Local file header signature `PK\x03\x04`.
const LOCAL_HEADER_SIG: &[u8; 4] = b"PK\x03\x04";
/// Central directory header signature `PK\x01\x02`.
const CENTRAL_HEADER_SIG: &[u8; 4] = b"PK\x01\x02";
/// End of central directory signature `PK\x05\x06`.
const EOCD_SIG: &[u8; 4] = b"PK\x05\x06";
/// ZIP64 end of central directory record signature `PK\x06\x06`.
const EOCD64_SIG: &[u8; 4] = b"PK\x06\x06";
/// ZIP64 end of central directory locator signature `PK\x06\x07`.
const EOCD64_LOCATOR_SIG: &[u8; 4] = b"PK\x06\x07";
/// Local header length before the name and extra fields.
const LOCAL_HEADER_FIXED_LEN: usize = 30;
/// Central header length before the name and extra fields.
const CENTRAL_HEADER_FIXED_LEN: usize = 46;
/// ZIP64 extended information extra field ID.
const ZIP64_EXTRA_ID: u16 = 0x0001;
/// Version needed to extract entries that use no ZIP64 features (2.0).
const VERSION_BASIC: u16 = 20;
/// Version needed to extract entries with a ZIP64 central-directory offset (4.5).
const VERSION_ZIP64: u16 = 45;
/// Version made by: host 0 (MS-DOS), specification 6.3.
///
/// The external attributes stay zero, so each entry is a regular file with no
/// attribute bits.
const VERSION_MADE_BY: u16 = 63;
/// Compression method ID for stored entries.
const METHOD_STORED: u16 = 0;
/// Compression method ID for deflated entries.
const METHOD_DEFLATED: u16 = 8;
/// MS-DOS date for 1980-01-01, the earliest date that the format can encode.
///
/// The date is fixed so that the output bytes are identical on every run.
const DOS_DATE_1980: u16 = 0x0021;
/// Size of the ZIP64 end of central directory record after its size field.
const EOCD64_RECORD_BODY_LEN: u64 = 44;
/// Buffer size for the output file.
const OUTPUT_BUFFER_BYTES: usize = 1024 * 1024;
/// Deflate level for JSONL, index, and metadata payloads; favors export speed over ratio.
pub(crate) const FAST_DEFLATE_LEVEL: u32 = 1;

/// Prepared ZIP entry: validated path plus compressed bytes and metadata.
pub(crate) struct PreparedEntry {
    /// Archive path.
    pub(crate) path: String,
    /// Compression method used for `compressed`.
    pub(crate) method: CompressionMethod,
    /// Compressed payload bytes.
    pub(crate) compressed: Vec<u8>,
    /// CRC32 of the uncompressed bytes.
    pub(crate) crc: u32,
    /// Uncompressed byte length.
    pub(crate) uncompressed_len: u64,
}

/// Central directory record for one entry.
struct CentralRecord {
    /// Archive path.
    path: String,
    /// Compression method.
    method: CompressionMethod,
    /// CRC32 of uncompressed data.
    crc: u32,
    /// Compressed length.
    comp: u64,
    /// Uncompressed length.
    uncomp: u64,
    /// Local header offset.
    header_offset: u64,
}

fn write_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// Narrow a 64-bit value to a 32-bit ZIP field.
///
/// Values at or above `u32::MAX` are stored as `u32::MAX`, the ZIP64 sentinel
/// that tells readers to take the exact value from the ZIP64 extra field.
fn u32_sat(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn method_code(method: CompressionMethod) -> Result<u16, ReplayError> {
    match method {
        CompressionMethod::Stored => Ok(METHOD_STORED),
        CompressionMethod::Deflated => Ok(METHOD_DEFLATED),
        _ => Err(ArchiveError::new(
            "ZIP entry",
            "entry uses a compression method other than stored or deflate",
        )
        .into()),
    }
}

/// Write the header fields shared by local and central directory records:
/// version, flags, method, time, date, `(crc, compressed, uncompressed)`, and
/// name/extra lengths.
fn write_common_fields(
    out: &mut Vec<u8>,
    version: u16,
    method_id: u16,
    sizes: (u32, u32, u32),
    name_len: u16,
    extra_len: u16,
) {
    write_u16(out, version);
    // No general purpose flags: paths are ASCII and entries are not encrypted.
    write_u16(out, 0);
    write_u16(out, method_id);
    // Time is midnight; the date is 1980-01-01.
    write_u16(out, 0);
    write_u16(out, DOS_DATE_1980);
    write_u32(out, sizes.0);
    write_u32(out, sizes.1);
    write_u32(out, sizes.2);
    write_u16(out, name_len);
    write_u16(out, extra_len);
}

/// Compress one entry, validating path, method, and byte cap up front.
pub(crate) fn compress_entry(
    path: String,
    data: &[u8],
    method: CompressionMethod,
    level: u32,
) -> Result<PreparedEntry, ReplayError> {
    contract::validate_entry_path(&path).map_err(ReplayError::Contract)?;
    method_code(method)?;
    if data.len() > MAX_ENTRY_BYTES {
        return Err(
            ArchiveError::new("ZIP entry", "exceeds the entry byte limit")
                .at(&path)
                .value(format!("{} bytes", data.len()))
                .max(MAX_ENTRY_BYTES as u64)
                .into(),
        );
    }
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(data);
    let crc = hasher.finalize();
    let compressed: Vec<u8> = if method == CompressionMethod::Stored {
        data.to_vec()
    } else {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(level));
        encoder
            .write_all(data)
            .expect("writing to memory cannot fail");
        encoder.finish().expect("writing to memory cannot fail")
    };
    Ok(PreparedEntry {
        path,
        method,
        compressed,
        crc,
        uncompressed_len: data.len() as u64,
    })
}

/// Minimal raw ZIP writer using stored sizes up front (no data descriptor).
pub(crate) struct RawZipWriter {
    /// Buffered output.
    out: BufWriter<File>,
    /// Current offset.
    offset: u64,
    /// Central directory records.
    central: Vec<CentralRecord>,
    /// Paths already written, used to reject duplicates.
    seen: FxHashSet<String>,
    /// Output path for IO failures.
    path: PathBuf,
}

impl RawZipWriter {
    /// Create a writer with a buffer of [`OUTPUT_BUFFER_BYTES`].
    pub(crate) fn create(file: File, path: PathBuf) -> Self {
        Self {
            out: BufWriter::with_capacity(OUTPUT_BUFFER_BYTES, file),
            offset: 0,
            central: Vec::new(),
            seen: FxHashSet::default(),
            path,
        }
    }

    /// Write one prepared entry and record central directory metadata.
    pub(crate) fn write_prepared(&mut self, entry: &PreparedEntry) -> Result<(), ReplayError> {
        contract::validate_entry_path(&entry.path).map_err(ReplayError::Contract)?;
        if entry.uncompressed_len > MAX_ENTRY_BYTES as u64 {
            return Err(
                ArchiveError::new("ZIP entry", "exceeds the entry byte limit")
                    .at(&entry.path)
                    .value(format!("{} bytes", entry.uncompressed_len))
                    .max(MAX_ENTRY_BYTES as u64)
                    .into(),
            );
        }
        if !self.seen.insert(entry.path.clone()) {
            return Err(ArchiveError::new("ZIP entry", "duplicate entry")
                .at(&entry.path)
                .into());
        }
        let name = entry.path.as_bytes();
        // The entry path cap and the decoded size cap keep both fields in range.
        let name_len =
            u16::try_from(name.len()).expect("archive entry paths are capped at 128 bytes");
        let method_id = method_code(entry.method)?;
        let comp_u32 = u32::try_from(entry.compressed.len())
            .expect("the entry size cap keeps the compressed size in 32 bits");
        let uncomp_u32 = u32::try_from(entry.uncompressed_len)
            .expect("the entry size cap keeps the decoded size in 32 bits");
        let header_offset = self.offset;
        // APPNOTE 4.4.3.2: an entry whose local-header offset needs the ZIP64
        // extra field needs version 4.5.
        let version = if header_offset >= u64::from(u32::MAX) {
            VERSION_ZIP64
        } else {
            VERSION_BASIC
        };
        let mut header = Vec::with_capacity(LOCAL_HEADER_FIXED_LEN + name.len());
        header.extend_from_slice(LOCAL_HEADER_SIG);
        write_common_fields(
            &mut header,
            version,
            method_id,
            (entry.crc, comp_u32, uncomp_u32),
            name_len,
            0,
        );
        header.extend_from_slice(name);
        self.out
            .write_all(&header)
            .map_err(|source| ReplayError::io(&self.path, source))?;
        self.out
            .write_all(&entry.compressed)
            .map_err(|source| ReplayError::io(&self.path, source))?;
        self.offset += header.len() as u64 + entry.compressed.len() as u64;
        self.central.push(CentralRecord {
            path: entry.path.clone(),
            method: entry.method,
            crc: entry.crc,
            comp: entry.compressed.len() as u64,
            uncomp: entry.uncompressed_len,
            header_offset,
        });
        Ok(())
    }

    /// Finish the archive: write the central directory and EOCD records, flush
    /// and sync the buffered output, and return the underlying file.
    pub(crate) fn finish(mut self) -> Result<File, ReplayError> {
        let central_start = self.offset;
        let central_size = self.write_central()?;
        let count = self.central.len() as u64;
        let any_zip64 = count >= u64::from(u16::MAX)
            || central_size >= u64::from(u32::MAX)
            || central_start >= u64::from(u32::MAX);
        if any_zip64 {
            self.write_zip64_eocd(count, central_size, central_start)?;
        }
        self.write_eocd(count, central_size, central_start)?;
        self.out
            .flush()
            .map_err(|source| ReplayError::io(&self.path, source))?;
        let file = self
            .out
            .into_inner()
            .map_err(|error| ReplayError::io(&self.path, error.into_error()))?;
        file.sync_all()
            .map_err(|source| ReplayError::io(&self.path, source))?;
        Ok(file)
    }

    fn write_central(&mut self) -> Result<u64, ReplayError> {
        let mut central_size: u64 = 0;
        for record in &self.central {
            let name = record.path.as_bytes();
            let name_len =
                u16::try_from(name.len()).expect("archive entry paths are capped at 128 bytes");
            let method_id = method_code(record.method)?;
            let comp_u32 = u32::try_from(record.comp)
                .expect("the entry size cap keeps the compressed size in 32 bits");
            let uncomp_u32 = u32::try_from(record.uncomp)
                .expect("the entry size cap keeps the decoded size in 32 bits");
            let zip64_offset = record.header_offset >= u64::from(u32::MAX);
            let version = if zip64_offset {
                VERSION_ZIP64
            } else {
                VERSION_BASIC
            };
            // APPNOTE 4.5.3: the extra field holds only the fields whose
            // 32-bit header slot is `0xFFFFFFFF`, in this order. Entry sizes
            // cannot overflow (they are capped at MAX_ENTRY_BYTES).
            let mut extra = Vec::new();
            if zip64_offset {
                write_u16(&mut extra, ZIP64_EXTRA_ID);
                write_u16(&mut extra, 8);
                write_u64(&mut extra, record.header_offset);
            }
            let extra_len = u16::try_from(extra.len()).expect("the ZIP64 extra field is 12 bytes");
            let mut header =
                Vec::with_capacity(CENTRAL_HEADER_FIXED_LEN + name.len() + extra.len());
            header.extend_from_slice(CENTRAL_HEADER_SIG);
            write_u16(&mut header, VERSION_MADE_BY);
            write_common_fields(
                &mut header,
                version,
                method_id,
                (record.crc, comp_u32, uncomp_u32),
                name_len,
                extra_len,
            );
            // Comment length, disk start, internal attributes, and external
            // attributes stay zero.
            write_u16(&mut header, 0);
            write_u16(&mut header, 0);
            write_u16(&mut header, 0);
            write_u32(&mut header, 0);
            write_u32(&mut header, u32_sat(record.header_offset));
            header.extend_from_slice(name);
            header.extend_from_slice(&extra);
            self.out
                .write_all(&header)
                .map_err(|source| ReplayError::io(&self.path, source))?;
            self.offset += header.len() as u64;
            central_size += header.len() as u64;
        }
        Ok(central_size)
    }

    fn write_zip64_eocd(
        &mut self,
        count: u64,
        central_size: u64,
        central_start: u64,
    ) -> Result<(), ReplayError> {
        let eocd_offset = self.offset;
        let mut eocd64 = Vec::new();
        eocd64.extend_from_slice(EOCD64_SIG);
        write_u64(&mut eocd64, EOCD64_RECORD_BODY_LEN);
        write_u16(&mut eocd64, VERSION_ZIP64);
        write_u16(&mut eocd64, VERSION_ZIP64);
        // This disk number and the central directory disk number are zero.
        write_u32(&mut eocd64, 0);
        write_u32(&mut eocd64, 0);
        write_u64(&mut eocd64, count);
        write_u64(&mut eocd64, count);
        write_u64(&mut eocd64, central_size);
        write_u64(&mut eocd64, central_start);
        self.out
            .write_all(&eocd64)
            .map_err(|source| ReplayError::io(&self.path, source))?;
        self.offset += eocd64.len() as u64;
        let mut locator = Vec::new();
        locator.extend_from_slice(EOCD64_LOCATOR_SIG);
        // Disk holding the ZIP64 EOCD is zero.
        write_u32(&mut locator, 0);
        write_u64(&mut locator, eocd_offset);
        // Total number of disks.
        write_u32(&mut locator, 1);
        self.out
            .write_all(&locator)
            .map_err(|source| ReplayError::io(&self.path, source))?;
        self.offset += locator.len() as u64;
        Ok(())
    }

    fn write_eocd(
        &mut self,
        count: u64,
        central_size: u64,
        central_start: u64,
    ) -> Result<(), ReplayError> {
        let mut eocd = Vec::new();
        eocd.extend_from_slice(EOCD_SIG);
        // Disk numbers are zero: the archive is a single disk.
        write_u16(&mut eocd, 0);
        write_u16(&mut eocd, 0);
        // u16::MAX marks an overflowed count; the ZIP64 record holds the exact count.
        let small_count = u16::try_from(count).unwrap_or(u16::MAX);
        write_u16(&mut eocd, small_count);
        write_u16(&mut eocd, small_count);
        write_u32(&mut eocd, u32_sat(central_size));
        write_u32(&mut eocd, u32_sat(central_start));
        // Comment length is zero.
        write_u16(&mut eocd, 0);
        self.out
            .write_all(&eocd)
            .map_err(|source| ReplayError::io(&self.path, source))?;
        self.offset += eocd.len() as u64;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use zip::ZipArchive;

    /// Parsed central-directory record from a read-back check.
    struct ParsedRecord {
        name: String,
        version_needed: u16,
        version_made_by: u16,
        flags: u16,
        method: u16,
        time: u16,
        date: u16,
        crc: u32,
        compressed: u32,
        uncompressed: u32,
        offset: u32,
        extra: Vec<u8>,
    }

    struct ParsedArchive {
        records: Vec<ParsedRecord>,
        central_offset: usize,
        central_size: usize,
    }

    /// End records parsed strictly from the file tail.
    struct ParsedEnd {
        count: usize,
        central_size: usize,
        central_offset: usize,
        zip64: Option<(u64, u64, u64)>,
    }

    fn read_u16(raw: &[u8], offset: usize) -> u16 {
        u16::from_le_bytes(raw[offset..offset + 2].try_into().expect("two bytes"))
    }

    fn read_u32(raw: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(raw[offset..offset + 4].try_into().expect("four bytes"))
    }

    fn read_u64(raw: &[u8], offset: usize) -> u64 {
        u64::from_le_bytes(raw[offset..offset + 8].try_into().expect("eight bytes"))
    }

    /// Parse the ZIP64 locator and end record that precede the EOCD.
    fn parse_zip64_end(raw: &[u8], eocd: usize) -> (u64, u64, u64) {
        let locator = eocd - 20;
        assert_eq!(&raw[locator..locator + 4], EOCD64_LOCATOR_SIG);
        assert_eq!(read_u32(raw, locator + 4), 0, "record disk is zero");
        assert_eq!(read_u32(raw, locator + 16), 1, "one disk");
        let record =
            usize::try_from(read_u64(raw, locator + 8)).expect("the record offset fits in usize");
        assert_eq!(&raw[record..record + 4], EOCD64_SIG);
        assert_eq!(read_u64(raw, record + 4), EOCD64_RECORD_BODY_LEN);
        assert_eq!(read_u16(raw, record + 12), VERSION_ZIP64);
        assert_eq!(read_u16(raw, record + 14), VERSION_ZIP64);
        assert_eq!(&raw[record + 16..record + 24], &[0; 8], "one disk");
        (
            read_u64(raw, record + 32),
            read_u64(raw, record + 40),
            read_u64(raw, record + 48),
        )
    }

    /// Parse the EOCD and, when its fields overflow, the ZIP64 end records.
    fn parse_end(raw: &[u8]) -> ParsedEnd {
        let eocd = raw
            .len()
            .checked_sub(22)
            .expect("EOCD is the last 22 bytes");
        assert_eq!(&raw[eocd..eocd + 4], EOCD_SIG);
        assert_eq!(read_u32(raw, eocd + 4), 0, "one disk");
        assert_eq!(read_u16(raw, eocd + 20), 0, "no archive comment");
        let mut count = u64::from(read_u16(raw, eocd + 10));
        let mut size = u64::from(read_u32(raw, eocd + 12));
        let mut offset = u64::from(read_u32(raw, eocd + 16));
        let overflowing = count == u64::from(u16::MAX)
            || size == u64::from(u32::MAX)
            || offset == u64::from(u32::MAX);
        let mut zip64 = None;
        if overflowing {
            let exact = parse_zip64_end(raw, eocd);
            count = exact.0;
            size = exact.1;
            offset = exact.2;
            zip64 = Some(exact);
        }
        ParsedEnd {
            count: usize::try_from(count).expect("entry count fits"),
            central_size: usize::try_from(size).expect("central size fits"),
            central_offset: usize::try_from(offset).expect("central offset fits"),
            zip64,
        }
    }

    /// Parse the central directory named by the strict end records.
    fn parse_central(raw: &[u8]) -> ParsedArchive {
        let end = parse_end(raw);
        let count = end.count;
        let central_size = end.central_size;
        let central_offset = end.central_offset;
        assert_eq!(
            central_offset + central_size + 22 + end.zip64.map_or(0, |_| 76),
            raw.len(),
            "no stray bytes between the central directory and the end records"
        );
        let mut records = Vec::with_capacity(count);
        let mut cursor = central_offset;
        for _ in 0..count {
            assert_eq!(&raw[cursor..cursor + 4], CENTRAL_HEADER_SIG);
            let name_len = usize::from(u16::from_le_bytes([raw[cursor + 28], raw[cursor + 29]]));
            let extra_len = usize::from(u16::from_le_bytes([raw[cursor + 30], raw[cursor + 31]]));
            let comment_len = usize::from(u16::from_le_bytes([raw[cursor + 32], raw[cursor + 33]]));
            let name_bytes = &raw
                [cursor + CENTRAL_HEADER_FIXED_LEN..cursor + CENTRAL_HEADER_FIXED_LEN + name_len];
            records.push(ParsedRecord {
                version_needed: u16::from_le_bytes([raw[cursor + 6], raw[cursor + 7]]),
                version_made_by: u16::from_le_bytes([raw[cursor + 4], raw[cursor + 5]]),
                flags: u16::from_le_bytes([raw[cursor + 8], raw[cursor + 9]]),
                method: u16::from_le_bytes([raw[cursor + 10], raw[cursor + 11]]),
                time: u16::from_le_bytes([raw[cursor + 12], raw[cursor + 13]]),
                date: u16::from_le_bytes([raw[cursor + 14], raw[cursor + 15]]),
                crc: u32::from_le_bytes([
                    raw[cursor + 16],
                    raw[cursor + 17],
                    raw[cursor + 18],
                    raw[cursor + 19],
                ]),
                compressed: u32::from_le_bytes([
                    raw[cursor + 20],
                    raw[cursor + 21],
                    raw[cursor + 22],
                    raw[cursor + 23],
                ]),
                uncompressed: u32::from_le_bytes([
                    raw[cursor + 24],
                    raw[cursor + 25],
                    raw[cursor + 26],
                    raw[cursor + 27],
                ]),
                offset: u32::from_le_bytes([
                    raw[cursor + 42],
                    raw[cursor + 43],
                    raw[cursor + 44],
                    raw[cursor + 45],
                ]),
                extra: raw[cursor + CENTRAL_HEADER_FIXED_LEN + name_len
                    ..cursor + CENTRAL_HEADER_FIXED_LEN + name_len + extra_len]
                    .to_vec(),
                name: String::from_utf8(name_bytes.to_vec()).expect("name is ASCII"),
            });
            cursor += CENTRAL_HEADER_FIXED_LEN + name_len + extra_len + comment_len;
        }
        ParsedArchive {
            records,
            central_offset,
            central_size,
        }
    }

    fn write_entries(entries: &[(&str, &[u8], CompressionMethod)]) -> Vec<u8> {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join("test.zip");
        let file = File::create(&path).expect("create works");
        let mut writer = RawZipWriter::create(file, path.clone());
        for (name, bytes, method) in entries {
            let prepared =
                compress_entry((*name).to_owned(), bytes, *method, 2).expect("compress works");
            writer.write_prepared(&prepared).expect("write works");
        }
        drop(writer.finish().expect("finish works"));
        std::fs::read(&path).expect("read works")
    }

    fn inflate(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        flate2::read::DeflateDecoder::new(data)
            .read_to_end(&mut out)
            .expect("deflate data decodes");
        out
    }

    #[test]
    fn raw_zip_round_trip_matches_every_header_field() {
        let stored = b"{}\n".to_vec();
        let deflated = br#"{"a":1}
"#
        .to_vec();
        let raw = write_entries(&[
            ("events/000000.jsonl", &stored, CompressionMethod::Stored),
            ("manifest.json", &deflated, CompressionMethod::Deflated),
        ]);
        let parsed = parse_central(&raw);
        assert_eq!(parsed.records.len(), 2);
        assert_eq!(
            parsed.records[0].offset, 0,
            "the first entry starts at offset zero"
        );
        let expected = [&stored, &deflated];
        for (record, want) in parsed.records.iter().zip(expected) {
            assert_eq!(record.version_made_by, VERSION_MADE_BY);
            assert_eq!(record.version_needed, VERSION_BASIC);
            assert_eq!(record.flags, 0, "ASCII paths set no flags");
            assert_eq!(record.time, 0);
            assert_eq!(record.date, DOS_DATE_1980);
            assert_eq!(record.crc, crc32fast::hash(want));
            assert_eq!(record.uncompressed as usize, want.len());
            assert!(record.extra.is_empty(), "no ZIP64 field is needed");
            let offset = record.offset as usize;
            assert_eq!(&raw[offset..offset + 4], LOCAL_HEADER_SIG);
            let name_len = usize::from(u16::from_le_bytes([raw[offset + 26], raw[offset + 27]]));
            let extra_len = usize::from(u16::from_le_bytes([raw[offset + 28], raw[offset + 29]]));
            assert_eq!(extra_len, 0, "local headers carry no extra field");
            let local =
                &raw[offset + LOCAL_HEADER_FIXED_LEN..offset + LOCAL_HEADER_FIXED_LEN + name_len];
            assert_eq!(local, record.name.as_bytes());
            let data_start = offset + LOCAL_HEADER_FIXED_LEN + name_len + extra_len;
            let data = &raw[data_start..data_start + record.compressed as usize];
            let contents = if record.method == METHOD_STORED {
                data.to_vec()
            } else {
                inflate(data)
            };
            assert_eq!(&contents, want);
        }
        // The `zip` crate reads the same bytes.
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join("read_back.zip");
        std::fs::write(&path, &raw).expect("write works");
        let file = File::open(&path).expect("open works");
        let mut archive = ZipArchive::new(file).expect("zip opens");
        assert_eq!(archive.len(), 2);
        let mut item = archive.by_name("events/000000.jsonl").expect("entry opens");
        let mut out = Vec::new();
        item.read_to_end(&mut out).expect("read works");
        assert_eq!(out, stored);
        drop(item);
        let mut item = archive.by_name("manifest.json").expect("entry opens");
        out.clear();
        item.read_to_end(&mut out).expect("read works");
        assert_eq!(out, deflated);
        drop(item);
        assert_eq!(parsed.central_size + parsed.central_offset + 22, raw.len());
    }

    #[test]
    fn zip64_extra_field_holds_only_the_offset() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join("central.bin");
        let file = File::create(&path).expect("create works");
        let mut writer = RawZipWriter::create(file, path.clone());
        writer.central.push(CentralRecord {
            path: "events/000000.jsonl".to_owned(),
            method: CompressionMethod::Deflated,
            crc: 0x1234_5678,
            comp: 10,
            uncomp: 20,
            header_offset: 0x1_0000_0000,
        });
        let size = writer.write_central().expect("central writes");
        writer.out.flush().expect("flush works");
        drop(writer);
        let raw = std::fs::read(&path).expect("read works");
        assert_eq!(usize::try_from(size).expect("size fits"), raw.len());
        let header = &raw[..CENTRAL_HEADER_FIXED_LEN];
        assert_eq!(&header[..4], CENTRAL_HEADER_SIG);
        assert_eq!(u16::from_le_bytes([header[6], header[7]]), VERSION_ZIP64);
        assert_eq!(
            u32::from_le_bytes([header[24], header[25], header[26], header[27]]),
            20,
            "the uncompressed size fits in the header slot"
        );
        assert_eq!(
            u32::from_le_bytes([header[20], header[21], header[22], header[23]]),
            10
        );
        assert_eq!(
            u32::from_le_bytes([header[42], header[43], header[44], header[45]]),
            u32::MAX,
            "the overflowing offset uses the sentinel"
        );
        let name_len = usize::from(u16::from_le_bytes([header[28], header[29]]));
        let extra_len = usize::from(u16::from_le_bytes([header[30], header[31]]));
        assert_eq!(
            extra_len, 12,
            "only the offset is stored, with its field header"
        );
        let extra = &raw[CENTRAL_HEADER_FIXED_LEN + name_len..][..extra_len];
        assert_eq!(u16::from_le_bytes([extra[0], extra[1]]), ZIP64_EXTRA_ID);
        assert_eq!(u16::from_le_bytes([extra[2], extra[3]]), 8);
        assert_eq!(
            u64::from_le_bytes([
                extra[4], extra[5], extra[6], extra[7], extra[8], extra[9], extra[10], extra[11]
            ]),
            0x1_0000_0000
        );
    }

    #[test]
    fn zip64_end_records_hold_the_exact_values() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join("end.bin");
        let file = File::create(&path).expect("create works");
        let mut writer = RawZipWriter::create(file, path.clone());
        writer
            .write_zip64_eocd(7, 1234, 4096)
            .expect("ZIP64 end writes");
        writer.out.flush().expect("flush works");
        let raw = std::fs::read(&path).expect("read works");
        assert_eq!(
            raw.len(),
            usize::try_from(EOCD64_RECORD_BODY_LEN).expect("fits") + 32,
            "record, size field, and locator"
        );
        assert_eq!(&raw[..4], EOCD64_SIG);
        assert_eq!(
            u64::from_le_bytes(raw[4..12].try_into().expect("size field")),
            EOCD64_RECORD_BODY_LEN
        );
        assert_eq!(u16::from_le_bytes([raw[12], raw[13]]), VERSION_ZIP64);
        assert_eq!(u16::from_le_bytes([raw[14], raw[15]]), VERSION_ZIP64);
        assert_eq!(&raw[16..24], &[0; 8], "one disk");
        assert_eq!(
            u64::from_le_bytes(raw[24..32].try_into().expect("count")),
            7
        );
        assert_eq!(
            u64::from_le_bytes(raw[32..40].try_into().expect("count copy")),
            7
        );
        assert_eq!(
            u64::from_le_bytes(raw[40..48].try_into().expect("central size")),
            1234
        );
        assert_eq!(
            u64::from_le_bytes(raw[48..56].try_into().expect("central offset")),
            4096
        );
        assert_eq!(&raw[56..60], EOCD64_LOCATOR_SIG);
        assert_eq!(&raw[60..64], &[0; 4], "record disk is zero");
        assert_eq!(
            u64::from_le_bytes(raw[64..72].try_into().expect("record offset")),
            0
        );
        assert_eq!(
            u32::from_le_bytes(raw[72..76].try_into().expect("disk count")),
            1
        );
    }

    #[test]
    fn local_header_uses_the_zip64_version_at_the_offset_threshold() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join("local.bin");
        let file = File::create(&path).expect("create works");
        let mut writer = RawZipWriter::create(file, path.clone());
        let prepared = compress_entry(
            "events/000000.jsonl".to_owned(),
            b"{}\n",
            CompressionMethod::Stored,
            0,
        )
        .expect("compress works");
        // The central record needs the ZIP64 offset field from this offset.
        writer.offset = u64::from(u32::MAX);
        writer.write_prepared(&prepared).expect("write works");
        writer.out.flush().expect("flush works");
        drop(writer);
        let raw = std::fs::read(&path).expect("read works");
        assert_eq!(&raw[..4], LOCAL_HEADER_SIG);
        assert_eq!(
            read_u16(&raw, 4),
            VERSION_ZIP64,
            "a ZIP64 offset needs version 4.5 in the local header"
        );
    }

    #[test]
    fn write_rejects_duplicate_paths() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join("duplicate.zip");
        let file = File::create(&path).expect("create works");
        let mut writer = RawZipWriter::create(file, path.clone());
        let first = compress_entry(
            "events/000000.jsonl".to_owned(),
            b"{}\n",
            CompressionMethod::Stored,
            0,
        )
        .expect("compress works");
        writer.write_prepared(&first).expect("write works");
        let error = writer
            .write_prepared(&first)
            .expect_err("a repeated path must fail");
        let text = error.to_string();
        assert!(
            text.contains("duplicate entry") && text.contains("events/000000.jsonl"),
            "the error names the rule and the path: {text}"
        );
    }

    /// A prepared entry with the given declared decoded size and no payload.
    fn declared_entry(uncompressed_len: u64) -> PreparedEntry {
        PreparedEntry {
            path: "events/000000.jsonl".to_owned(),
            method: CompressionMethod::Stored,
            compressed: Vec::new(),
            crc: 0,
            uncompressed_len,
        }
    }

    #[test]
    fn write_accepts_the_decoded_size_at_the_entry_limit() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join("limit.zip");
        let file = File::create(&path).expect("create works");
        let mut writer = RawZipWriter::create(file, path.clone());
        writer
            .write_prepared(&declared_entry(MAX_ENTRY_BYTES as u64))
            .expect("the limit is inclusive");
        assert_eq!(writer.central.len(), 1, "the entry is indexed");
        assert_eq!(
            writer.offset,
            (LOCAL_HEADER_FIXED_LEN + "events/000000.jsonl".len()) as u64,
            "header and empty payload"
        );
    }

    #[test]
    fn write_rejects_a_decoded_size_above_the_entry_limit() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join("over.zip");
        let file = File::create(&path).expect("create works");
        let mut writer = RawZipWriter::create(file, path.clone());
        let error = writer
            .write_prepared(&declared_entry(MAX_ENTRY_BYTES as u64 + 1))
            .expect_err("one byte over the limit must fail");
        let text = error.to_string();
        assert!(
            text.contains("entry byte limit")
                && text.contains("events/000000.jsonl")
                && text.contains(&(MAX_ENTRY_BYTES + 1).to_string()),
            "the error names the rule, path, and size: {text}"
        );
        assert_eq!(writer.central.len(), 0, "a rejected entry is not indexed");
    }
}
