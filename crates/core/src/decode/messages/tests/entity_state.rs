use super::*;
use crate::contract::SyncValue;

#[test]
fn flags_decode_a_target_and_a_raw_mask() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = le_words(&[9, 0, 0xFF]);
    let obs = decode_one(&mut decoder, &body, 163);
    match &obs[0].body {
        ObservationBody::Flags(flags) => {
            assert_eq!(flags.target_id, 9);
            assert_eq!(flags.flags, 0xFF);
        }
        other => panic!("expected flags, got {other:?}"),
    }
}

#[test]
fn flags_reject_a_bad_length_and_a_nonzero_reserved_word() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    decode_err(
        &mut decoder,
        &le_words(&[9, 0]),
        163,
        "EntityFlags body must have exactly 12 bytes",
    );
    decode_err(
        &mut decoder,
        &le_words(&[9, 1, 0]),
        163,
        "EntityFlags reserved bytes must be zero",
    );
}

#[test]
fn group_decodes_a_target_and_a_token() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = le_words(&[9, 0, 7]);
    let obs = decode_one(&mut decoder, &body, 147);
    match &obs[0].body {
        ObservationBody::Group(group) => {
            assert_eq!(group.target_id, 9);
            assert_eq!(group.token, 7);
        }
        other => panic!("expected group, got {other:?}"),
    }
}

#[test]
fn group_rejects_a_bad_length_and_a_nonzero_reserved_word() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    decode_err(
        &mut decoder,
        &le_words(&[9, 0]),
        147,
        "GroupToken body must have exactly 12 bytes",
    );
    decode_err(
        &mut decoder,
        &le_words(&[9, 1, 0]),
        147,
        "GroupToken reserved bytes must be zero",
    );
}

#[test]
fn token_decodes_a_word() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    for raw in [148, 159, 160] {
        let obs = decode_one(&mut decoder, &le_words(&[0xDEAD_BEEF]), raw);
        match &obs[0].body {
            ObservationBody::Token(token) => assert_eq!(token.token, 0xDEAD_BEEF),
            other => panic!("expected token for raw {raw}, got {other:?}"),
        }
    }
    decode_err(
        &mut decoder,
        &le_words(&[1, 2]),
        148,
        "ConnectionToken body must have exactly 4 bytes",
    );
}

#[test]
fn sync_values_stay_verbatim() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let mut body = le_words(&[7, 0, 2]);
    body.extend_from_slice(&0.5_f32.to_le_bytes());
    let obs = decode_one(&mut decoder, &body, 168);
    match &obs[0].body {
        ObservationBody::Sync(sync) => {
            assert_eq!(sync.target_id, 7);
            assert_eq!(sync.sync_kind, 2);
            match sync.value {
                SyncValue::Float { value } => assert_eq!(value.get(), 0.5),
                SyncValue::Raw { value } => panic!("kind 2 keeps float, got raw {value}"),
            }
        }
        other => panic!("expected sync, got {other:?}"),
    }
    for (bad, reason) in [
        (le_words(&[7, 0, 1]), "body must be at least 16 bytes"),
        (le_words(&[7, 1, 1, 42, 0]), "reserved bytes must be zero"),
        (
            le_words(&[7, 0, 3, 9]),
            "16-byte form requires syncKind 1, 2, or 128",
        ),
        (le_words(&[7, 0, 1, 42, 1]), "trailing bytes must be zero"),
    ] {
        decode_err(&mut decoder, &bad, 168, reason);
    }
}

#[test]
fn sync_paired_and_named_forms_decode() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    // Paired form, kind 1: the first word is the secondary id and the second must be zero.
    let obs = decode_one(&mut decoder, &le_words(&[7, 0, 1, 42, 0]), 168);
    match &obs[0].body {
        ObservationBody::Sync(sync) => {
            assert_eq!(sync.sync_kind, 1);
            assert_eq!(sync.value, SyncValue::Raw { value: 0 });
            assert_eq!(sync.secondary_id, Some(42));
        }
        other => panic!("expected sync, got {other:?}"),
    }
    // Paired form, kind 128: two raw words.
    let obs = decode_one(&mut decoder, &le_words(&[7, 0, 128, 5, 9]), 168);
    match &obs[0].body {
        ObservationBody::Sync(sync) => {
            assert_eq!(sync.value, SyncValue::Raw { value: 5 });
            assert_eq!(sync.secondary_id, Some(9));
        }
        other => panic!("expected sync, got {other:?}"),
    }
    // Paired form with an unchecked kind: the kind is not validated.
    let obs = decode_one(&mut decoder, &le_words(&[7, 0, 99, 5, 9]), 168);
    match &obs[0].body {
        ObservationBody::Sync(sync) => {
            assert_eq!(sync.sync_kind, 99);
            assert_eq!(sync.value, SyncValue::Raw { value: 5 });
            assert_eq!(sync.secondary_id, Some(9));
        }
        other => panic!("expected sync, got {other:?}"),
    }
    // Named form, kind 3: first word plus a length-prefixed UTF-8 string.
    let mut named = le_words(&[7, 0, 3, 1, 3]);
    named.extend_from_slice(b"abc");
    let obs = decode_one(&mut decoder, &named, 168);
    match &obs[0].body {
        ObservationBody::Sync(sync) => {
            assert_eq!(sync.sync_kind, 3);
            assert_eq!(sync.value, SyncValue::Raw { value: 1 });
            assert_eq!(sync.secondary_id, None);
        }
        other => panic!("expected sync, got {other:?}"),
    }
    assert!(
        decoder
            .coverage()
            .unsupported_fields
            .iter()
            .any(|name| name == "EntitySync.namedValue"),
        "the named value is recorded as unsupported"
    );
    // Kind 7 needs a presence byte after the name.
    let mut with_presence = le_words(&[7, 0, 7, 1, 2]);
    with_presence.extend_from_slice(b"ab");
    with_presence.push(1);
    let obs = decode_one(&mut decoder, &with_presence, 168);
    match &obs[0].body {
        ObservationBody::Sync(sync) => {
            assert_eq!(sync.sync_kind, 7);
            assert_eq!(sync.value, SyncValue::Raw { value: 1 });
            assert_eq!(sync.secondary_id, None);
        }
        other => panic!("expected sync, got {other:?}"),
    }
    assert!(
        decoder
            .coverage()
            .unsupported_fields
            .iter()
            .any(|name| name == "EntitySync.presenceByte"),
        "the presence byte is recorded as unsupported"
    );
    // Kind 15 adds a presence byte and a secondary id after the name.
    let mut with_secondary = le_words(&[7, 0, 15, 42, 2]);
    with_secondary.extend_from_slice(b"ab");
    with_secondary.push(1);
    with_secondary.extend_from_slice(&9_u32.to_le_bytes());
    let obs = decode_one(&mut decoder, &with_secondary, 168);
    match &obs[0].body {
        ObservationBody::Sync(sync) => {
            assert_eq!(sync.sync_kind, 15);
            assert_eq!(sync.value, SyncValue::Raw { value: 42 });
            assert_eq!(sync.secondary_id, Some(9));
        }
        other => panic!("expected sync, got {other:?}"),
    }
    // The declared name length exceeds the body.
    let mut truncated_name = le_words(&[7, 0, 3, 1, 4]);
    truncated_name.extend_from_slice(b"abc");
    decode_err(
        &mut decoder,
        &truncated_name,
        168,
        "named form length does not match the encoded string",
    );
    decode_err(
        &mut decoder,
        &le_words(&[7, 0, 5, 1, 0, 0]),
        168,
        "named form requires kind 3, 7, 11, or 15",
    );
}
