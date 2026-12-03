use super::decoder::Decoder;
use super::observation::Observation;
use crate::test_fixtures::{msg, record_ref, scalar};

/// Item definitions store signed IDs; the wire carries the two's-complement `u64`.
pub(crate) fn item_id(value: i32) -> u64 {
    u64::from(value.cast_unsigned())
}

pub(crate) fn entities(network: &[u8], extra: &[u8]) -> Vec<u8> {
    let mut out = 0_u32.to_le_bytes().to_vec();
    out.extend(msg(1, network));
    out.extend(extra);
    out
}

pub(crate) fn item_bytes(uid: u64, item_id: u64, slot: u64, amount: u64) -> Vec<u8> {
    [
        scalar(1, uid),
        scalar(2, item_id),
        scalar(3, slot),
        scalar(4, amount),
    ]
    .concat()
}

pub(crate) fn container_bytes(uid: u64, slots: u64, items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = [scalar(1, uid), scalar(2, slots)].concat();
    for item in items {
        out.extend(msg(100, item));
    }
    out
}

pub(crate) fn ownership_bytes(reason: &str, amount: u64, username: &str) -> Vec<u8> {
    [
        msg(1, reason.as_bytes()),
        scalar(2, amount),
        msg(3, username.as_bytes()),
    ]
    .concat()
}

pub(crate) fn owned_item(
    uid: u64,
    item_id: u64,
    slot: u64,
    amount: u64,
    reason: &str,
    oamount: u64,
    name: &str,
) -> Vec<u8> {
    [
        item_bytes(uid, item_id, slot, amount),
        msg(20, &ownership_bytes(reason, oamount, name)),
    ]
    .concat()
}

pub(crate) fn decode_one(decoder: &mut Decoder, body: &[u8], raw: u8) -> Vec<Observation> {
    decoder
        .decode_record(&record_ref(raw, body))
        .expect("decode")
}

/// Decode one record that must fail with a wire error whose reason contains `reason`.
pub(crate) fn decode_err(decoder: &mut Decoder, body: &[u8], raw: u8, reason: &str) {
    let Err(super::decoder::DecodeError::Wire(error)) =
        decoder.decode_record(&record_ref(raw, body))
    else {
        panic!("expected a wire error containing {reason:?}");
    };
    assert!(error.reason.contains(reason), "{error} (wanted {reason})");
}
