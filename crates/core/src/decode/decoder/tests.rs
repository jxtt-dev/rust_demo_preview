use super::super::test_helpers::*;
use super::*;
use crate::limits::{MAX_COLLECTION, MAX_DIAGNOSTIC_FIELDS};
use crate::test_fixtures::*;
use std::num::NonZeroU64;

fn sequential_decode(
    data: &[u8],
    slices: &[RecordSlice],
) -> (Vec<Observation>, crate::decode::DecodeCoverage) {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let mut out = Vec::new();
    for slice in slices {
        let body = slice_body(data, slice).expect("slice");
        let view = RecordRef {
            ordinal: slice.ordinal,
            offset: slice.offset,
            t_ms: slice.t_ms,
            raw_type: slice.raw_type,
            body,
        };
        out.extend(decoder.decode_record(&view).expect("seq"));
    }
    (out, decoder.coverage())
}

#[test]
fn entity_network_unknown_prefab_tracked() {
    let mut d = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let net = [scalar(1, 7), scalar(2, 0), scalar(3, 111)].concat();
    let obs = decode_one(&mut d, &entities(&net, &[]), 145);
    let ObservationBody::Entity(update) = &obs[0].body else {
        panic!("expected entity");
    };
    assert_eq!(update.network, NonZeroU64::new(7).expect("nonzero"));
    let cov = d.coverage();
    assert!(cov.unknown_prefab_ids.contains(&111));
}

#[test]
fn voice_counts_without_export() {
    let mut d = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let mut body = Vec::new();
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&2_u32.to_le_bytes());
    body.extend_from_slice(&[9, 9]);
    let obs = decode_one(&mut d, &body, 161);
    let ObservationBody::Voice(voice) = &obs[0].body else {
        panic!("expected voice");
    };
    assert_eq!(voice.speaker_id, 1);
    assert_eq!(voice.bytes, u32::try_from(body.len()).expect("body fits"));
    assert_eq!(voice.file, None);
    assert_eq!(voice.offset, None);
}

#[test]
fn unknown_packet_is_empty() {
    let mut d = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let obs = decode_one(&mut d, &[1, 2, 3], 200);
    assert_eq!(obs.len(), 0);
}

#[test]
fn slices_match_sequential() {
    let net1 = [scalar(1, 7), scalar(2, 0), scalar(3, 0)].concat();
    let net2 = [scalar(1, 9), scalar(2, 1), scalar(3, 0)].concat();
    let b1 = entities(&net1, &[]);
    let b2 = entities(&net2, &[]);
    let mut data = Vec::new();
    let mut slices = Vec::new();
    for (index, b) in [b1, b2].iter().enumerate() {
        let ordinal = u64::try_from(index).expect("test ordinal fits in u64");
        let start = data.len();
        data.extend_from_slice(b);
        let end = data.len();
        slices.push(RecordSlice {
            ordinal,
            offset: 100 + ordinal,
            body_start: start,
            body_end: end,
            t_ms: 10,
            raw_type: 145,
        });
    }
    let (expected, expected_cov) = sequential_decode(&data, &slices);
    let mut par = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let chunks = par.decode_slices_chunked(&data, &slices).expect("par");
    let got: Vec<Observation> = chunks.into_iter().flatten().collect();
    assert_eq!(got, expected);
    assert_eq!(par.coverage(), expected_cov);
}

#[test]
fn malformed_record_between_valid_records_is_skipped() {
    let good1 = entities(&network_bytes(1), &[]);
    let bad = vec![0_u8; 3];
    let good2 = entities(&network_bytes(2), &[]);
    let records: [(u8, &[u8]); 3] = [(145, &good1), (146, &bad), (145, &good2)];
    let mut data = Vec::new();
    let mut slices = Vec::new();
    for (index, (raw, body)) in records.iter().enumerate() {
        let ordinal = u64::try_from(index).expect("test ordinal fits in u64");
        let start = data.len();
        data.extend_from_slice(body);
        slices.push(RecordSlice {
            ordinal,
            offset: 100 + ordinal,
            body_start: start,
            body_end: data.len(),
            t_ms: 10,
            raw_type: *raw,
        });
    }
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let chunks = decoder
        .decode_slices_chunked(&data, &slices)
        .expect("decode");
    let got: Vec<Observation> = chunks.into_iter().flatten().collect();
    assert_eq!(got.len(), 2, "the valid records stay");
    let networks: Vec<u64> = got
        .iter()
        .map(|obs| match &obs.body {
            ObservationBody::Entity(update) => update.network.get(),
            other => panic!("expected entity, got {other:?}"),
        })
        .collect();
    assert_eq!(networks, [1, 2]);
    let coverage = decoder.coverage();
    let gap = coverage
        .gaps
        .iter()
        .find(|gap| gap.kind == crate::contract::CoverageGapKind::DecodeFailure)
        .expect("decode failure gap");
    assert_eq!((gap.from_ms, gap.to_ms), (10, 10));
    assert!(
        coverage.warnings.iter().any(|warning| warning
            .contains("Record type 146 at offset 101 (10 ms) failed to decode at offset 115")
            && warning.contains("Entity removal body must have exactly 9 bytes")),
        "the warning names the record type, record offset, failure offset, and reason: {:?}",
        coverage.warnings
    );

    let mut strict = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    strict
        .decode_record(&RecordRef {
            ordinal: 0,
            offset: 100,
            t_ms: 10,
            raw_type: 146,
            body: &bad,
        })
        .expect_err("decode_record stays strict for trim");
}

#[test]
fn health_sentinel_records_the_gap() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let mut combat = encode_varint((2_u64 << 3) | 5);
    combat.extend_from_slice(&f32::INFINITY.to_le_bytes());
    let body = entities(&network_bytes(1), &msg(24, &combat));
    let obs = decode_one(&mut decoder, &body, 145);
    assert!(matches!(obs[0].body, ObservationBody::Entity(_)));
    let gap = decoder
        .coverage()
        .gaps
        .into_iter()
        .find(|gap| gap.kind == crate::contract::CoverageGapKind::HealthSentinel)
        .expect("health sentinel gap");
    assert_eq!((gap.from_ms, gap.to_ms), (10, 10));
    assert!(
        gap.detail.starts_with("BaseCombat.health "),
        "the gap names the source field: {}",
        gap.detail
    );
    assert!(gap.detail.contains("positive-infinity sentinel"));
}

#[test]
fn item_collection_limit_is_enforced() {
    let entity_with_items = |uid: u64, count: usize| {
        let items = vec![Vec::new(); count];
        let belt = container_bytes(7, count as u64, &items);
        entities(&network_bytes(uid), &msg(3, &msg(3, &msg(2, &belt))))
    };
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entity_with_items(1, MAX_COLLECTION);
    let obs = decode_one(&mut decoder, &body, 145);
    let ObservationBody::Entity(update) = &obs[0].body else {
        panic!("expected entity");
    };
    let belt = update
        .components
        .as_ref()
        .expect("parts")
        .inventory
        .as_ref()
        .expect("inventory")
        .belt
        .as_ref()
        .expect("belt");
    assert_eq!(belt.items.len(), MAX_COLLECTION, "the limit is accepted");

    let valid1 = entity_with_items(2, 0);
    let oversized = entity_with_items(3, MAX_COLLECTION + 1);
    let valid2 = entity_with_items(4, 0);
    let records: [(u8, &[u8]); 3] = [(145, &valid1), (145, &oversized), (145, &valid2)];
    let mut data = Vec::new();
    let mut slices = Vec::new();
    for (index, (raw, body)) in records.iter().enumerate() {
        let ordinal = u64::try_from(index).expect("ordinal fits");
        let start = data.len();
        data.extend_from_slice(body);
        slices.push(RecordSlice {
            ordinal,
            offset: 100 + ordinal,
            body_start: start,
            body_end: data.len(),
            t_ms: 10,
            raw_type: *raw,
        });
    }
    let mut batch = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let chunks = batch
        .decode_slices_chunked(&data, &slices)
        .expect("a rejected count is one record failure");
    let got: Vec<Observation> = chunks.into_iter().flatten().collect();
    assert_eq!(got.len(), 2, "the records around the failure stay");
    let coverage = batch.coverage();
    assert!(
        coverage
            .gaps
            .iter()
            .any(|gap| gap.kind == crate::contract::CoverageGapKind::DecodeFailure)
    );
    assert!(
        coverage
            .warnings
            .iter()
            .any(|warning| warning.contains(&format!(
                "ItemContainer.items exceeds {MAX_COLLECTION} entries"
            ))),
        "the warning names the limit: {:?}",
        coverage.warnings
    );
}

#[test]
fn coverage_is_isolated_per_decoder() {
    let mut first = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let second = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entities(&network_bytes(1), &scalar(100, 0));
    decode_one(&mut first, &body, 145);
    let first_cov = first.coverage();
    let second_cov = second.coverage();
    assert!(first_cov.packets.iter().any(|p| p.raw_type == 145));
    assert!(second_cov.packets.is_empty(), "sessions stay isolated");
    assert!(
        first_cov
            .unsupported_fields
            .iter()
            .any(|n| n == "Entity.field100")
    );
}

#[test]
fn diagnostics_are_bounded_and_snapshot_is_independent() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    for index in 0..MAX_DIAGNOSTIC_FIELDS + 20 {
        let field = u32::try_from(index).expect("field fits");
        let body = entities(&network_bytes(1), &scalar(1000 + field, 0));
        decode_one(&mut decoder, &body, 145);
    }
    let coverage = decoder.coverage();
    let dynamic = coverage
        .unsupported_fields
        .iter()
        .filter(|name| name.contains("Entity.field"))
        .count();
    assert!(
        dynamic <= MAX_DIAGNOSTIC_FIELDS,
        "unsupported names stay bounded"
    );
    assert!(
        coverage
            .warnings
            .iter()
            .any(|w| w.contains("further names are not retained")),
        "overflow warning stays visible"
    );
    let mut edited = coverage.clone();
    edited.packets.clear();
    assert_ne!(edited, coverage, "the edit is observable");
    assert_eq!(
        decoder.coverage(),
        coverage,
        "mutating a snapshot does not change the decoder"
    );
}

#[test]
fn parallel_chunks_merge_across_workers() {
    let count = RECORDS_PER_CHUNK * 2 + 1;
    let mut data = Vec::new();
    let mut slices = Vec::new();
    for index in 0..count {
        let uid = u64::try_from(index).expect("index fits") + 1;
        let prefab = u32::try_from(index).expect("index fits");
        let body = entities(
            &[scalar(1, uid), scalar(3, u64::from(prefab))].concat(),
            &[],
        );
        let start = data.len();
        data.extend_from_slice(&body);
        slices.push(RecordSlice {
            ordinal: u64::try_from(index).expect("index fits"),
            offset: 0,
            body_start: start,
            body_end: data.len(),
            t_ms: 1,
            raw_type: 145,
        });
    }
    let (expected, expected_cov) = sequential_decode(&data, &slices);
    let mut parallel = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let chunks = parallel.decode_slices_chunked(&data, &slices).expect("par");
    assert!(
        chunks.len() > 1,
        "decoding spans more than one worker chunk"
    );
    let got: Vec<Observation> = chunks.into_iter().flatten().collect();
    assert_eq!(got, expected);
    assert_eq!(parallel.coverage(), expected_cov);
}

#[test]
fn slice_body_rejects_an_out_of_range_slice() {
    let slice = RecordSlice {
        ordinal: 0,
        offset: 100,
        body_start: 4,
        body_end: 8,
        t_ms: 0,
        raw_type: 145,
    };
    let Err(DecodeError::Wire(error)) = slice_body(&[0; 4], &slice) else {
        panic!("expected an out-of-range wire error");
    };
    assert_eq!(error.offset, 100);
    assert!(error.reason.contains("out of bounds"), "{error}");
}

fn voice_body(speaker: u32, payload: &[u8]) -> Vec<u8> {
    let mut body = speaker.to_le_bytes().to_vec();
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(
        &u32::try_from(payload.len())
            .expect("payload fits")
            .to_le_bytes(),
    );
    body.extend_from_slice(payload);
    body
}

#[test]
fn voice_export_splits_speakers_and_tracks_offsets() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut decoder = Decoder::new(test_header(100, Some(1)), Some(dir.path())).expect("decoder");
    let bodies = [
        voice_body(7, &[9, 9]),
        voice_body(7, &[8]),
        voice_body(8, &[1, 2, 3]),
    ];
    let mut data = Vec::new();
    let mut slices = Vec::new();
    for (index, body) in bodies.iter().enumerate() {
        let ordinal = u64::try_from(index).expect("ordinal fits");
        let start = data.len();
        data.extend_from_slice(body);
        slices.push(RecordSlice {
            ordinal,
            offset: 100 + ordinal,
            body_start: start,
            body_end: data.len(),
            t_ms: 10 + ordinal,
            raw_type: 161,
        });
    }
    let chunks = decoder
        .decode_slices_chunked(&data, &slices)
        .expect("decode");
    let obs: Vec<Observation> = chunks.into_iter().flatten().collect();
    let offsets: Vec<Option<u32>> = obs
        .iter()
        .map(|obs| match &obs.body {
            ObservationBody::Voice(voice) => voice.offset,
            other => panic!("expected voice, got {other:?}"),
        })
        .collect();
    assert_eq!(
        offsets,
        [
            Some(0),
            Some(u32::try_from(bodies[0].len()).expect("body fits")),
            Some(0)
        ]
    );
    let first = std::fs::read(dir.path().join("7.bin")).expect("speaker file");
    assert_eq!(first, [bodies[0].clone(), bodies[1].clone()].concat());
    let second = std::fs::read(dir.path().join("8.bin")).expect("speaker file");
    assert_eq!(second, bodies[2]);
    let index = std::fs::read_to_string(dir.path().join("index.jsonl")).expect("index");
    assert_eq!(index.lines().count(), 3);
    assert!(index.contains("\"file\":\"7.bin\""));
    assert!(index.contains("\"file\":\"8.bin\""));
}

#[test]
fn voice_export_skips_a_malformed_record_between_valid_records() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut decoder = Decoder::new(test_header(100, Some(1)), Some(dir.path())).expect("decoder");
    let good1 = voice_body(7, &[9, 9]);
    let bad = vec![0_u8; 3];
    let good2 = voice_body(7, &[8]);
    let records: [(u8, &[u8]); 3] = [(161, &good1), (146, &bad), (161, &good2)];
    let mut data = Vec::new();
    let mut slices = Vec::new();
    for (index, (raw, body)) in records.iter().enumerate() {
        let ordinal = u64::try_from(index).expect("ordinal fits");
        let start = data.len();
        data.extend_from_slice(body);
        slices.push(RecordSlice {
            ordinal,
            offset: 100 + ordinal,
            body_start: start,
            body_end: data.len(),
            t_ms: 10 + ordinal,
            raw_type: *raw,
        });
    }
    let chunks = decoder
        .decode_slices_chunked(&data, &slices)
        .expect("the serial voice path skips one bad record");
    let obs: Vec<Observation> = chunks.into_iter().flatten().collect();
    assert_eq!(obs.len(), 2, "the two valid voice records stay");
    assert!(
        obs.iter()
            .all(|obs| matches!(obs.body, ObservationBody::Voice(_)))
    );
    let coverage = decoder.coverage();
    let gap = coverage
        .gaps
        .iter()
        .find(|gap| gap.kind == crate::contract::CoverageGapKind::DecodeFailure)
        .expect("decode failure gap");
    assert_eq!((gap.from_ms, gap.to_ms), (11, 11));
    assert!(
        coverage.warnings.iter().any(|warning| warning
            .contains("Record type 146 at offset 101 (11 ms) failed to decode at offset 115")),
        "the serial path warns with the record and failure offsets: {:?}",
        coverage.warnings
    );
    let speaker = std::fs::read(dir.path().join("7.bin")).expect("speaker file");
    assert_eq!(speaker, [good1, good2].concat());
}

#[test]
fn voice_export_writes_body_and_index() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut decoder = Decoder::new(test_header(100, Some(1)), Some(dir.path())).expect("decoder");
    let mut body = Vec::new();
    body.extend_from_slice(&7_u32.to_le_bytes());
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&2_u32.to_le_bytes());
    body.extend_from_slice(&[9, 9]);
    let obs = decode_one(&mut decoder, &body, 161);
    let ObservationBody::Voice(voice) = &obs[0].body else {
        panic!("expected voice, got {:?}", obs[0].body);
    };
    assert_eq!(voice.file.as_deref(), Some("7.bin"));
    assert_eq!(voice.offset, Some(0));
    assert_eq!(voice.bytes, u32::try_from(body.len()).expect("body fits"));
    let written = std::fs::read(dir.path().join("7.bin")).expect("body file");
    assert_eq!(written, body, "export writes the complete record body");
    let index = std::fs::read_to_string(dir.path().join("index.jsonl")).expect("index");
    assert!(index.contains("\"length\":14"), "length matches the file");
    assert!(
        index.contains("\"speakerId\":7"),
        "speaker id stays a number"
    );
}

#[test]
fn voice_export_keeps_an_empty_batch_empty() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut decoder = Decoder::new(test_header(100, Some(1)), Some(dir.path())).expect("decoder");
    let chunks = decoder
        .decode_slices_chunked(&[], &[])
        .expect("empty batch");
    assert_eq!(chunks, Vec::<Vec<Observation>>::new());
}

#[test]
fn voice_rejects_a_bad_body() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    decode_err(
        &mut decoder,
        &[1, 2, 3],
        161,
        "Voice body must have [u32 speaker][4 zero][u32 payloadLen][payload]",
    );
    let mut reserved = Vec::new();
    reserved.extend_from_slice(&7_u32.to_le_bytes());
    reserved.extend_from_slice(&1_u32.to_le_bytes());
    reserved.extend_from_slice(&0_u32.to_le_bytes());
    decode_err(
        &mut decoder,
        &reserved,
        161,
        "Voice reserved bytes must be zero",
    );
    let mut wrong_length = Vec::new();
    wrong_length.extend_from_slice(&7_u32.to_le_bytes());
    wrong_length.extend_from_slice(&0_u32.to_le_bytes());
    wrong_length.extend_from_slice(&3_u32.to_le_bytes());
    wrong_length.extend_from_slice(&[9, 9]);
    decode_err(
        &mut decoder,
        &wrong_length,
        161,
        "Voice payload length must equal the payload bytes after the 12-byte header",
    );
}

#[test]
fn decoder_new_reports_a_bad_voice_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let occupied = dir.path().join("occupied");
    std::fs::write(&occupied, b"x").expect("write");
    let Err(error) = Decoder::new(test_header(100, Some(1)), Some(&occupied)) else {
        panic!("expected a voice directory error");
    };
    assert!(matches!(error, DecodeError::VoiceDir { .. }), "{error}");
}
