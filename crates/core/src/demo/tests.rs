use super::frame::{PREFIX_LEN, check_file_size, check_record_count};
use super::stream::Record;
use super::*;
use crate::limits::{MAX_DURATION_MS, MAX_HEADER_BYTES, MAX_INPUT_BYTES, MAX_PACKET_BYTES};
use std::io::Write;

use crate::wire::encode_varint;

use crate::test_fixtures::{demo_bytes, frame, header_payload};

fn write_temp(data: &[u8]) -> (tempfile::NamedTempFile, std::path::PathBuf) {
    let mut file = tempfile::NamedTempFile::new().expect("temp file");
    file.write_all(data).expect("write temp");
    let path = file.path().to_path_buf();
    (file, path)
}

fn reject(data: &[u8], reason: Option<&str>) -> DemoError {
    let (_guard, path) = write_temp(data);
    let mut reader = DemoReader::open(&path).expect("open ok for reject");
    let error = loop {
        match reader.next_record() {
            Ok(None) => panic!("expected rejection"),
            Ok(Some(_)) => {}
            Err(error) => break error,
        }
    };
    if let Some(reason) = reason {
        assert!(
            error.to_string().contains(reason),
            "error {error} missing {reason}"
        );
    }
    assert!(error.to_string().contains("offset"));
    error
}

fn open_bytes(data: &[u8]) -> (tempfile::NamedTempFile, DemoReader) {
    let (guard, path) = write_temp(data);
    let reader = DemoReader::open(&path).expect("open");
    (guard, reader)
}

#[test]
fn stream_accepts_equal_times_and_unknown_types() {
    let mut records = frame(15, 3, b"\0\x91\0");
    records.extend(frame(15, 255, b""));
    records.extend(frame(100, 145, b""));
    let (_guard, mut reader) = open_bytes(&demo_bytes(None, &records));
    assert_eq!(reader.header().duration_ms, 100);
    let first = reader.next_record().expect("first").expect("some");
    assert_eq!((first.ordinal, first.offset, first.t_ms, first.raw_type), {
        let payload = header_payload(100, b"", 3);
        (0, PREFIX_LEN as u64 + payload.len() as u64, 15, 3)
    });
    assert_eq!(first.body, b"\0\x91\0");
    let rest: Vec<Record> = reader.by_ref().map(|r| r.expect("ok")).collect();
    assert_eq!(
        rest.iter().map(|r| r.ordinal).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert!(reader.next_record().expect("end").is_none());
    assert!(reader.next_record().expect("end stays sticky").is_none());
    assert_eq!(first.body, b"\0\x91\0");
}

#[test]
fn header_reads_ids_strings_and_skips_vectors() {
    let uid = u64::MAX;
    let mut extra = vec![0x12, 0x03];
    extra.extend_from_slice("猫".as_bytes());
    extra.extend_from_slice(&[0x18, 0x00, 0x20, 0x00, 0x2a, 0x00, 0x30]);
    extra.extend(encode_varint(uid));
    extra.extend_from_slice(&[0x3a, 0x05, 0x15]);
    extra.extend_from_slice(&(-1.25_f32).to_le_bytes());
    extra.extend_from_slice(&[0x42, 0x00, 0x4a, 0x00, 0x50]);
    extra.extend(encode_varint(uid));
    extra.extend_from_slice(&[0x62, 0x00, 0x68, 0x00, 0x70, 0x00]);
    extra.extend(encode_varint(100 << 3));
    extra.push(0x00);
    let (_guard, reader) = open_bytes(&demo_bytes(Some(header_payload(100, &extra, 3)), b""));
    let header = reader.header().clone();
    assert_eq!(header.local_client_id, Some(uid));
    assert_eq!(header.recorded_time, Some(-1));
    assert_eq!(header.level.as_deref(), Some("猫"));
    assert_eq!(header.checksum.as_deref(), Some(""));
    let (_guard, reader) = open_bytes(&demo_bytes(None, b""));
    assert_eq!(reader.header().local_client_id, None);
}

#[test]
fn empty_demo_and_inclusive_duration_cap() {
    for duration in [0_u64, MAX_DURATION_MS] {
        let (_guard, mut reader) =
            open_bytes(&demo_bytes(Some(header_payload(duration, b"", 3)), b""));
        assert_eq!(reader.header().duration_ms, duration);
        assert!(reader.next_record().expect("end").is_none());
    }
    let (_guard, mut reader) = open_bytes(&demo_bytes(
        Some(header_payload(MAX_DURATION_MS, b"", 3)),
        &frame(i64::try_from(MAX_DURATION_MS).expect("fits"), 145, b""),
    ));
    let record = reader.next_record().expect("record").expect("some");
    assert_eq!(record.t_ms, MAX_DURATION_MS);
    assert!(reader.next_record().expect("end").is_none());
}

#[test]
fn duration_outside_cap() {
    for value in [MAX_DURATION_MS + 1, u64::MAX] {
        let (_guard, path) = write_temp(&demo_bytes(Some(header_payload(value, b"", 3)), b""));
        let error = DemoReader::open(&path).expect_err("bad duration");
        assert!(error.to_string().contains("duration"), "got {error}");
    }
}

#[test]
fn file_cap_checked_before_reading() {
    assert_eq!(MAX_INPUT_BYTES, 2_500_000_000);
    let error = check_file_size(MAX_INPUT_BYTES + 1).expect_err("oversized file rejected");
    assert!(
        matches!(error, DemoError::FileTooLarge { size } if size == MAX_INPUT_BYTES + 1),
        "got {error}"
    );
    // A small file below the cap reaches the container checks, not the size cap.
    let (_guard, path) = write_temp(&[b'x'; 32]);
    let error = DemoReader::open(&path).expect_err("bad magic");
    assert!(error.to_string().contains("magic"), "got {error}");
}

#[test]
fn header_cap_before_allocation() {
    let mut data = Vec::new();
    data.extend_from_slice(MAGIC);
    data.extend_from_slice(&(u32::try_from(MAX_HEADER_BYTES).expect("fits") + 1).to_le_bytes());
    let (_guard, path) = write_temp(&data);
    let error = DemoReader::open(&path).expect_err("header too long");
    assert!(error.to_string().contains("header length"), "got {error}");
    let payload = header_payload(100, b"", 3);
    let (_guard, mut reader) = open_bytes(&demo_bytes(Some(payload), b""));
    assert!(reader.next_record().expect("end").is_none());
}

#[test]
fn bad_magic_header_length_version_required_fields() {
    let mut bad = demo_bytes(None, b"");
    bad[0] = b'!';
    let (_guard, path) = write_temp(&bad);
    let error = DemoReader::open(&path).expect_err("magic");
    assert!(error.to_string().contains("magic"), "got {error}");

    let mut data = Vec::new();
    data.extend_from_slice(MAGIC);
    data.extend_from_slice(&0_u32.to_le_bytes());
    data.push(0);
    let (_guard, path) = write_temp(&data);
    assert!(
        DemoReader::open(&path)
            .expect_err("zero len")
            .to_string()
            .contains("header length")
    );

    let mut data = Vec::new();
    data.extend_from_slice(MAGIC);
    data.extend_from_slice(&100_u32.to_le_bytes());
    data.push(0);
    let (_guard, path) = write_temp(&data);
    assert!(
        DemoReader::open(&path)
            .expect_err("short")
            .to_string()
            .contains("truncated header")
    );

    let (_guard, path) = write_temp(&demo_bytes(Some(header_payload(100, b"", 4)), b""));
    assert!(
        DemoReader::open(&path)
            .expect_err("version")
            .to_string()
            .contains("version")
    );

    let mut only_version = vec![0x08, 0x03];
    let (_guard, path) = write_temp(&demo_bytes(Some(only_version.clone()), b""));
    assert!(
        DemoReader::open(&path)
            .expect_err("missing")
            .to_string()
            .contains("requires version and duration")
    );
    only_version = vec![0x58, 0x00];
    let (_guard, path) = write_temp(&demo_bytes(Some(only_version), b""));
    assert!(
        DemoReader::open(&path)
            .expect_err("missing")
            .to_string()
            .contains("requires version and duration")
    );
}

#[test]
fn header_malformed_wire() {
    let mut float_bytes = vec![0x35];
    float_bytes.extend_from_slice(&[0, 0, 0, 0]);
    for extra in [
        vec![0x00],
        vec![0x30, 0x80],
        vec![0x12, 0x01, 0xff],
        float_bytes,
        vec![0x38, 0x00],
        vec![0x40, 0x00],
        vec![0x68, 0x02],
    ] {
        let (_guard, path) = write_temp(&demo_bytes(Some(header_payload(100, &extra, 3)), b""));
        let error = DemoReader::open(&path).expect_err("malformed");
        assert!(error.to_string().contains("invalid header"), "got {error}");
    }
}

#[test]
fn all_small_truncation_points() {
    let data = demo_bytes(None, &frame(10, 145, b"abc"));
    let payload = header_payload(100, b"", 3);
    let empty_end = PREFIX_LEN + payload.len() + 1;
    for end in 0..data.len() {
        if end == empty_end {
            continue;
        }
        let part = &data[..end];
        let (_guard, path) = write_temp(part);
        // Any truncation point other than the valid empty demo must fail either
        // at open or while streaming, and the failure must not lie past the cut.
        let error = match DemoReader::open(&path) {
            Err(error) => error,
            Ok(mut reader) => loop {
                match reader.next_record() {
                    Err(error) => break error,
                    Ok(None) => panic!("truncation at {end} read as a complete demo"),
                    Ok(Some(_)) => {}
                }
            },
        };
        assert!(error.offset() <= end as u64, "end={end}: {error}");
    }
}

#[test]
fn bad_lengths_and_bounds() {
    for size in [
        0_u32,
        u32::try_from(MAX_PACKET_BYTES).expect("fits") + 1,
        u32::MAX,
    ] {
        let mut records = vec![0];
        records.extend_from_slice(&size.to_le_bytes());
        records.extend_from_slice(&0_i64.to_le_bytes());
        records.extend_from_slice(&[0x91, 0x00]);
        let error = reject(&demo_bytes(None, &records), Some("packet length"));
        assert_eq!(
            error.offset(),
            PREFIX_LEN as u64 + header_payload(100, b"", 3).len() as u64 + 1
        );
    }
    let mut records = vec![0];
    records.extend_from_slice(&20_u32.to_le_bytes());
    records.extend_from_slice(&0_i64.to_le_bytes());
    records.extend_from_slice(&[0x91, 0x00]);
    reject(&demo_bytes(None, &records), Some("file bounds"));
}

#[test]
fn timestamps_and_error_context() {
    for t_ms in [-1_i64, 101] {
        let error = reject(&demo_bytes(None, &frame(t_ms, 155, b"")), Some("timestamp"));
        assert_eq!(error.raw_type(), Some(155));
        assert_eq!(
            error.offset(),
            PREFIX_LEN as u64 + header_payload(100, b"", 3).len() as u64 + 5
        );
    }
    let mut records = frame(20, 145, b"");
    records.extend(frame(19, 150, b""));
    let error = reject(&demo_bytes(None, &records), Some("regression"));
    assert_eq!(error.raw_type(), Some(150));
    assert!(error.to_string().contains("type 0x96"), "got {error}");
}

#[test]
fn boundary_eof_and_no_recovery() {
    let data = demo_bytes(None, &frame(0, 145, b"\0\x91\0"));
    let payload = header_payload(100, b"", 3);
    let start = PREFIX_LEN + payload.len();
    let mut bad = data.clone();
    bad[start] = b'!';
    reject(&bad, Some("zero boundary"));
    let mut bad = data.clone();
    let len = bad.len();
    bad[len - 2] = b'!';
    reject(&bad, Some("trailing zero"));
    let mut bad = data.clone();
    let len = bad.len();
    bad[len - 1] = b'!';
    reject(&bad, Some("zero boundary"));
    let mut grown = data.clone();
    grown.push(0);
    reject(&grown, Some("truncated"));
    let mut grown = data.clone();
    grown.extend_from_slice(b"junk");
    reject(&grown, Some("truncated"));
    let mut bad = data.clone();
    bad[start] = 1;
    let (_guard, path) = write_temp(&bad);
    let mut reader = DemoReader::open(&path).expect("open");
    let error = reader.next_record().expect_err("must fail");
    assert!(error.to_string().contains("zero boundary"));
}

#[test]
fn stream_counts_all_records() {
    let mut records = Vec::new();
    for _ in 0..1000 {
        records.extend(frame(0, 145, b""));
    }
    let (_guard, mut reader) = open_bytes(&demo_bytes(None, &records));
    let mut count = 0_u64;
    let mut body = Vec::new();
    while reader.next_record_into(&mut body).expect("ok").is_some() {
        count += 1;
    }
    assert_eq!(count, 1000);
}

#[test]
fn next_record_into_reuses_body_buffer() {
    let mut records = frame(1, 145, b"abc");
    records.extend(frame(2, 146, b"xy"));
    let (_guard, mut reader) = open_bytes(&demo_bytes(None, &records));
    let mut body = Vec::new();
    let first_ptr: *const u8;
    {
        let view = reader
            .next_record_into(&mut body)
            .expect("first")
            .expect("some");
        assert_eq!(view.body, b"abc");
        assert_eq!(view.ordinal, 0);
        first_ptr = view.body.as_ptr();
    }
    {
        let view = reader
            .next_record_into(&mut body)
            .expect("second")
            .expect("some");
        assert_eq!(view.body, b"xy");
        assert_eq!(view.ordinal, 1);
        assert_eq!(view.body.as_ptr(), first_ptr);
    }
    let mut seen = Vec::new();
    let (_guard, mut reader) = open_bytes(&demo_bytes(None, &records));
    let mut body = Vec::new();
    while let Some(record) = reader.next_record_into(&mut body).expect("visit") {
        seen.push((record.ordinal, record.t_ms, record.raw_type));
    }
    assert_eq!(seen, vec![(0, 1, 145), (1, 2, 146)]);
}

#[test]
fn failed_read_returns_reader_failed_on_later_reads() {
    let mut records = frame(1, 145, b"abc");
    records.extend(frame(2, 146, b"xy"));
    let mut data = demo_bytes(None, &records);
    let boundary = PREFIX_LEN + header_payload(100, b"", 3).len() + frame(1, 145, b"abc").len();
    data[boundary] = 1;
    let (_guard, mut reader) = open_bytes(&data);
    let mut body = Vec::new();
    assert!(reader.next_record_into(&mut body).expect("first").is_some());
    let error = reader
        .next_record_into(&mut body)
        .expect_err("corrupt boundary");
    assert!(
        matches!(error, DemoError::ExpectedZero { offset } if offset == boundary as u64),
        "unexpected error {error}"
    );
    for _ in 0..2 {
        let error = reader
            .next_record_into(&mut body)
            .expect_err("failed reader must not end cleanly");
        assert!(
            matches!(error, DemoError::ReaderFailed { offset } if offset == boundary as u64),
            "unexpected error {error}"
        );
    }
}

#[test]
fn read_header_helper() {
    let (_guard, path) = write_temp(&demo_bytes(None, &frame(5, 145, b"")));
    let header = read_header(&path).expect("header");
    assert_eq!(header.version, 3);
    assert_eq!(header.duration_ms, 100);
}

#[test]
fn error_accessors() {
    let error = DemoError::BadTimestamp {
        offset: 7,
        raw_type: 0x96,
    };
    assert_eq!(error.offset(), 7);
    assert_eq!(error.raw_type(), Some(0x96));
    assert!(error.to_string().contains("type 0x96"));
    let plain = DemoError::ExpectedZero { offset: 3 };
    assert_eq!(plain.raw_type(), None);
}

fn stream_all(data: &[u8]) -> Result<(Header, Vec<Record>), DemoError> {
    let (_guard, path) = write_temp(data);
    let mut reader = DemoReader::open(&path)?;
    let header = reader.header().clone();
    let mut records = Vec::new();
    loop {
        match reader.next_record() {
            Ok(None) => return Ok((header, records)),
            Ok(Some(record)) => records.push(record),
            Err(error) => return Err(error),
        }
    }
}

/// Variant identity of an error, for comparison without its payload.
fn error_kind(error: &DemoError) -> std::mem::Discriminant<DemoError> {
    std::mem::discriminant(error)
}

#[test]
fn scan_matches_streaming_records() {
    let mut records = frame(0, 145, b"abc");
    records.extend(frame(0, 200, b""));
    records.extend(frame(100, 146, &[b'x'; 64]));
    let data = demo_bytes(None, &records);
    let (stream_header, stream_records) = stream_all(&data).expect("stream ok");
    let (scan_header, slices) = scan_demo_bytes(&data).expect("scan ok");
    assert_eq!(scan_header, stream_header);
    assert_eq!(slices.len(), stream_records.len());
    for (slice, record) in slices.iter().zip(stream_records.iter()) {
        assert_eq!(slice.ordinal, record.ordinal);
        assert_eq!(slice.offset, record.offset);
        assert_eq!(slice.t_ms, record.t_ms);
        assert_eq!(slice.raw_type, record.raw_type);
        assert_eq!(
            data.get(slice.body_start..slice.body_end),
            Some(record.body.as_slice())
        );
    }
    let empty = demo_bytes(None, b"");
    let (stream_header, stream_records) = stream_all(&empty).expect("stream ok");
    let (scan_header, slices) = scan_demo_bytes(&empty).expect("scan ok");
    assert_eq!(scan_header, stream_header);
    assert_eq!(stream_records.len(), 0);
    assert_eq!(slices.len(), 0);
}

#[test]
fn scan_matches_streaming_errors() {
    let payload = header_payload(100, b"", 3);
    let start = PREFIX_LEN + payload.len();
    let valid = demo_bytes(None, &frame(10, 145, b"abc"));
    let cases = corrupt_demo_cases(&valid, start);
    for data in cases {
        let stream = stream_all(&data);
        let scan = scan_demo_bytes(&data);
        match (stream, scan) {
            (Ok((stream_header, stream_records)), Ok((scan_header, slices))) => {
                assert_eq!(scan_header, stream_header);
                assert_eq!(slices.len(), stream_records.len());
            }
            (Err(stream_error), Err(scan_error)) => {
                assert_eq!(
                    error_kind(&scan_error),
                    error_kind(&stream_error),
                    "kind mismatch for len {}: scan {scan_error} vs stream {stream_error}",
                    data.len()
                );
                assert_eq!(
                    scan_error.offset(),
                    stream_error.offset(),
                    "offset mismatch for len {}",
                    data.len()
                );
                assert_eq!(
                    scan_error.raw_type(),
                    stream_error.raw_type(),
                    "raw_type mismatch for len {}",
                    data.len()
                );
                assert_eq!(
                    scan_error.to_string(),
                    stream_error.to_string(),
                    "message mismatch for len {}",
                    data.len()
                );
            }
            (stream, scan) => {
                panic!(
                    "ok/err mismatch for len {}: stream {}, scan {}",
                    data.len(),
                    stream.map_or("err", |_| "ok"),
                    scan.map_or("err", |_| "ok")
                );
            }
        }
    }
}

#[test]
fn record_cap_rejects_the_next_index() {
    check_record_count(0, 0).expect("first record");
    let last = crate::limits::MAX_RECORDS as u64 - 1;
    check_record_count(last, 0).expect("last accepted record");
    let error = check_record_count(last + 1, 7).expect_err("record one past the cap is rejected");
    assert!(
        matches!(error, DemoError::TooManyRecords { offset: 7, limit } if limit == crate::limits::MAX_RECORDS),
        "got {error}"
    );
}

#[test]
fn missing_file_reports_io_with_path() {
    let error = DemoReader::open(std::path::Path::new("no-such-demo-file.dem"))
        .expect_err("missing file is an i/o error");
    assert!(matches!(error, DemoError::Io { .. }), "got {error}");
    assert!(
        error.to_string().contains("no-such-demo-file.dem"),
        "got {error}"
    );
}

#[test]
fn directory_is_not_a_regular_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let error = DemoReader::open(dir.path()).expect_err("directory is not a regular file");
    assert!(matches!(error, DemoError::NotRegularFile), "got {error}");
}

#[test]
fn input_growth_after_open_is_detected() {
    let data = demo_bytes(None, b"");
    let (_guard, path) = write_temp(&data);
    let mut reader = DemoReader::open(&path).expect("open");
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .expect("append open");
    file.write_all(&[0]).expect("append");
    let error = reader.next_record().expect_err("growth is detected");
    assert!(matches!(error, DemoError::InputGrew { .. }), "got {error}");
}

#[test]
fn iterator_stops_after_the_first_error() {
    let mut data = demo_bytes(None, &frame(1, 145, b"abc"));
    let start = PREFIX_LEN + header_payload(100, b"", 3).len();
    data[start] = 1;
    let (_guard, reader) = open_bytes(&data);
    let items: Vec<_> = reader.collect();
    assert_eq!(items.len(), 1);
    assert!(items[0].is_err());
}

fn corrupt_demo_cases(valid: &[u8], start: usize) -> Vec<Vec<u8>> {
    let bad_lengths = [0_u32, u32::try_from(MAX_PACKET_BYTES).expect("fits") + 1];
    let mut cases: Vec<Vec<u8>> = Vec::new();
    for end in [
        0_usize,
        1,
        MAGIC.len(),
        PREFIX_LEN - 1,
        PREFIX_LEN,
        PREFIX_LEN + 1,
    ] {
        cases.push(valid[..end].to_vec());
    }
    let truncated_header: Vec<u8> = valid[..start.saturating_sub(1)].to_vec();
    cases.push(truncated_header);
    let mut bad_magic = valid.to_vec();
    if let Some(first) = bad_magic.get_mut(0) {
        *first = b'!';
    }
    cases.push(bad_magic);
    let mut zero_len = Vec::new();
    zero_len.extend_from_slice(MAGIC);
    zero_len.extend_from_slice(&0_u32.to_le_bytes());
    zero_len.push(0);
    cases.push(zero_len);
    for size in bad_lengths {
        let mut rec = vec![0];
        rec.extend_from_slice(&size.to_le_bytes());
        rec.extend_from_slice(&0_i64.to_le_bytes());
        rec.extend_from_slice(&[0x91, 0x00]);
        cases.push(demo_bytes(None, &rec));
    }
    let mut overrun = vec![0];
    overrun.extend_from_slice(&20_u32.to_le_bytes());
    overrun.extend_from_slice(&0_i64.to_le_bytes());
    overrun.extend_from_slice(&[0x91, 0x00]);
    cases.push(demo_bytes(None, &overrun));
    cases.push(demo_bytes(None, &frame(-1, 155, b"")));
    cases.push(demo_bytes(None, &frame(101, 155, b"")));
    let mut regression = frame(20, 145, b"");
    regression.extend(frame(19, 150, b""));
    cases.push(demo_bytes(None, &regression));
    let mut bad_leading = valid.to_vec();
    if let Some(byte) = bad_leading.get_mut(start) {
        *byte = b'!';
    }
    cases.push(bad_leading);
    let mut bad_trailing = valid.to_vec();
    // The record trailing zero sits just before the final boundary byte.
    let trailing_at = valid.len().saturating_sub(2);
    if let Some(byte) = bad_trailing.get_mut(trailing_at) {
        *byte = b'!';
    }
    cases.push(bad_trailing);
    let mut bad_final = valid.to_vec();
    if let Some(last) = bad_final.last_mut() {
        *last = b'!';
    }
    cases.push(bad_final);
    for end in [start, start.saturating_add(1), start.saturating_add(7)] {
        if end < valid.len() {
            cases.push(valid[..end].to_vec());
        }
    }
    cases
}
