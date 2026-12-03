use super::*;
use crate::contract::F32;
use crate::demo::RecordRef;

fn tick_body(fields: &[u8]) -> Vec<u8> {
    fields.to_vec()
}

#[test]
fn position_parent_and_finite_values() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let mut body = 42_u64.to_le_bytes().to_vec();
    for value in [1.0_f32, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    let obs = decode_one(&mut decoder, &body, 150);
    match &obs[0].body {
        ObservationBody::Position { network, sample } => {
            assert_eq!(network.get(), 42);
            assert_eq!(sample.position.map(F32::get), [1.0, 2.0, 3.0]);
            assert_eq!(sample.rotation.map(F32::get), [4.0, 5.0, 6.0]);
            assert_eq!(sample.parent_id, None);
        }
        other => panic!("expected position, got {other:?}"),
    }
    let mut with_parent = body.clone();
    with_parent.extend_from_slice(&9_u64.to_le_bytes());
    let obs = decode_one(&mut decoder, &with_parent, 150);
    match &obs[0].body {
        ObservationBody::Position { sample, .. } => assert_eq!(sample.parent_id, Some(9)),
        other => panic!("expected position, got {other:?}"),
    }
    let mut zero_parent = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let mut with_zero = body.clone();
    with_zero.extend_from_slice(&0_u64.to_le_bytes());
    let obs = decode_one(&mut zero_parent, &with_zero, 150);
    match &obs[0].body {
        ObservationBody::Position { sample, .. } => assert_eq!(sample.parent_id, Some(0)),
        other => panic!("expected position, got {other:?}"),
    }
    assert!(
        zero_parent
            .coverage()
            .gaps
            .iter()
            .all(|gap| gap.kind != crate::contract::CoverageGapKind::PositionWithParent),
        "a zero parent is a parent clear and records no gap"
    );
}

#[test]
fn position_parent_records_the_gap_bounds() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let mut body = 42_u64.to_le_bytes().to_vec();
    for value in [1.0_f32, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    body.extend_from_slice(&9_u64.to_le_bytes());
    for t_ms in [7, 19] {
        decoder
            .decode_record(&RecordRef {
                ordinal: 0,
                offset: 100,
                t_ms,
                raw_type: 150,
                body: &body,
            })
            .expect("position");
    }
    let gap = decoder
        .coverage()
        .gaps
        .into_iter()
        .find(|gap| gap.kind == crate::contract::CoverageGapKind::PositionWithParent)
        .expect("position parent gap");
    assert_eq!((gap.from_ms, gap.to_ms), (7, 19));
}

#[test]
fn tick_without_a_recorder_records_the_gap_bounds() {
    let mut decoder = Decoder::new(test_header(100, None), None).expect("decoder");
    let body = scalar(7, 0);
    for t_ms in [11, 21] {
        decoder
            .decode_record(&RecordRef {
                ordinal: 0,
                offset: 100,
                t_ms,
                raw_type: 155,
                body: &body,
            })
            .expect("tick");
    }
    let gap = decoder
        .coverage()
        .gaps
        .into_iter()
        .find(|gap| gap.kind == crate::contract::CoverageGapKind::TickParent)
        .expect("tick parent gap");
    assert_eq!((gap.from_ms, gap.to_ms), (11, 21));
}

#[test]
fn removal_modes_are_raw() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    for mode in [0_u8, 255] {
        let mut body = 42_u64.to_le_bytes().to_vec();
        body.push(mode);
        let obs = decode_one(&mut decoder, &body, 146);
        match &obs[0].body {
            ObservationBody::Remove { network, mode: got } => {
                assert_eq!(network.get(), 42);
                assert_eq!(*got, mode);
            }
            other => panic!("expected remove, got {other:?}"),
        }
    }
    for body in [vec![], vec![0; 8], vec![0; 10]] {
        decode_err(
            &mut decoder,
            &body,
            146,
            "Entity removal body must have exactly 9 bytes",
        );
    }
}

#[test]
fn tick_with_only_a_parent_is_emitted() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let obs = decode_one(&mut decoder, &tick_body(&scalar(7, 0)), 155);
    assert_eq!(obs.len(), 1, "a parent clear alone is an observation");
    match &obs[0].body {
        ObservationBody::Tick(tick) => {
            assert_eq!(tick.parent, Some(0));
            assert_eq!(tick.position, None);
            assert_eq!(tick.model_state, None);
        }
        other => panic!("expected tick, got {other:?}"),
    }
    let obs = decode_one(&mut decoder, &tick_body(&scalar(7, 5)), 155);
    match &obs[0].body {
        ObservationBody::Tick(tick) => assert_eq!(tick.parent, Some(5)),
        other => panic!("expected tick, got {other:?}"),
    }
}

#[test]
fn tick_omitted_parent_is_not_zero() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let obs = decode_one(&mut decoder, &tick_body(&[]), 155);
    assert!(obs.is_empty(), "an empty tick carries no observation");
    let vector = [
        fixed32_field(1, 1.0),
        fixed32_field(2, 2.0),
        fixed32_field(3, 3.0),
    ]
    .concat();
    let obs = decode_one(&mut decoder, &tick_body(&msg(2, &vector)), 155);
    match &obs[0].body {
        ObservationBody::Tick(tick) => {
            assert_eq!(tick.parent, None, "an omitted parent stays absent");
            assert!(tick.position.is_some());
        }
        other => panic!("expected tick, got {other:?}"),
    }
}

#[test]
fn tick_rejects_a_repeated_parent() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = tick_body(&[scalar(7, 0), scalar(7, 0)].concat());
    decode_err(
        &mut decoder,
        &body,
        155,
        "duplicate supported singular field 7",
    );
}
