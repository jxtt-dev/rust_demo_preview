use super::encode_varint as varint;
use super::*;

fn reader(data: &[u8]) -> WireReader<'_> {
    WireReader::new(data)
}

/// Reason text of a read that must fail.
fn reason<T: std::fmt::Debug>(result: Result<T, WireError>) -> String {
    result.expect_err("read must fail").reason
}

#[test]
fn uint_boundaries_round_trip() {
    for value in [0_u64, 1, (1 << 53) + 1, u64::MAX] {
        let bytes = varint(value);
        let mut r = reader(&bytes);
        assert_eq!(r.read_uint64().expect("valid varint"), value);
        r.finish().expect("exact consumption");
    }
    let bytes = varint(u64::from(u32::MAX));
    let mut r = reader(&bytes);
    assert_eq!(r.read_uint32().expect("u32 max"), u32::MAX);
}

#[test]
fn varint_overflow_and_truncation() {
    let truncated = [0x80_u8];
    assert_eq!(
        reason(reader(&truncated).read_uint32()),
        "need 1 bytes, only 0 remain"
    );
    assert_eq!(
        reason(reader(&truncated).read_uint64()),
        "need 1 bytes, only 0 remain"
    );
    for data in [
        vec![0x80_u8; 5],
        vec![0x80, 0x80, 0x80, 0x80, 16],
        vec![0xff; 10],
    ] {
        assert_eq!(
            reason(reader(&data).read_uint32()),
            "uint32 varint overflow",
            "{data:?}"
        );
    }
    for data in [
        vec![0x80_u8; 10],
        vec![0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 2],
        vec![0xff; 10],
    ] {
        assert_eq!(
            reason(reader(&data).read_uint64()),
            "uint64 varint overflow",
            "{data:?}"
        );
    }
    assert_eq!(
        reason(reader(&[0xff; 10]).skip(WireType::Varint)),
        "uint64 varint overflow"
    );
    let bytes = [0x80, 0x00];
    let mut r = reader(&bytes);
    assert_eq!(r.read_uint32().expect("wide zero ok"), 0);
}

#[test]
fn negative_int32_uses_ten_bytes() {
    let bytes = varint(u64::MAX);
    let mut r = reader(&bytes);
    assert_eq!(r.read_int32().expect("negative one"), -1);
    let bytes = varint(1 << 31);
    let mut r = reader(&bytes);
    assert_eq!(r.read_int32().expect("i32 min"), i32::MIN);
    let bytes = varint(1 << 63);
    let mut r = reader(&bytes);
    assert_eq!(r.read_int64().expect("i64 min"), i64::MIN);
}

#[test]
fn floats_reject_nonfinite() {
    for value in [0.0_f32, -1.25, 3.5] {
        let bytes = value.to_le_bytes();
        let mut r = reader(&bytes);
        assert_eq!(r.read_float32().expect("finite f32"), value);
    }
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let bytes = value.to_le_bytes();
        assert_eq!(
            reason(reader(&bytes).read_float32()),
            "non-finite floating-point value"
        );
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let bytes = value.to_le_bytes();
        assert_eq!(
            reason(reader(&bytes).read_float64()),
            "non-finite floating-point value"
        );
    }
    let bytes = (-2.5_f64).to_le_bytes();
    let mut r = reader(&bytes);
    assert_eq!(r.read_float64().expect("finite f64"), -2.5);
    for length in 0..4 {
        let data = vec![0; length];
        assert_eq!(
            reason(reader(&data).read_float32()),
            format!("need 4 bytes, only {length} remain")
        );
    }
    for length in 0..8 {
        let data = vec![0; length];
        assert_eq!(
            reason(reader(&data).read_float64()),
            format!("need 8 bytes, only {length} remain")
        );
    }
}

#[test]
fn bool_accepts_only_zero_or_one() {
    let byte = [0];
    assert!(!reader(&byte).read_bool().expect("false"));
    let byte = [1];
    assert!(reader(&byte).read_bool().expect("true"));
    let byte = [2];
    assert_eq!(reason(reader(&byte).read_bool()), "invalid boolean value");
    let bytes = [0x80, 0x00];
    assert_eq!(reason(reader(&bytes).read_bool()), "invalid boolean value");
    let empty: [u8; 0] = [];
    assert_eq!(
        reason(reader(&empty).read_bool()),
        "need 1 bytes, only 0 remain"
    );
}

#[test]
fn zero_terminated_mode() {
    let data = [0x08, 0x00, 0x00];
    let mut r = reader(&data).with_zero_terminated(true);
    assert_eq!(r.read_key().expect("key"), Some((1, WireType::Varint)));
    assert_eq!(r.read_uint32().expect("zero value"), 0);
    assert_eq!(r.read_key().expect("terminator"), None);
    assert_eq!(r.offset(), 3);
    r.finish().expect("exact end");
    assert_eq!(r.read_key().expect("sticky end"), None);
    assert_eq!(reason(r.read_uint32()), "read after message end");

    let data = [0x00];
    assert_eq!(
        reason(reader(&data).read_key()),
        "invalid field number zero"
    );
    let data = [0x00, 0x08, 0x01];
    let mut r = reader(&data).with_zero_terminated(true);
    assert_eq!(r.read_key().expect("early end"), None);
    assert_eq!(reason(r.finish()), "2 unread message bytes");
    let data = [0x80, 0x00];
    assert_eq!(
        reason(reader(&data).with_zero_terminated(true).read_key()),
        "invalid field number zero"
    );
}

#[test]
fn submessage_bounds_and_context() {
    let data = [0x02, 0x08, 0x07, 0x08, 0x09];
    let mut r = reader(&data).with_offset(100).with_raw_type(145);
    let mut child = r.submessage(false).expect("child");
    assert_eq!(child.offset(), 101);
    assert_eq!(child.read_key().expect("key"), Some((1, WireType::Varint)));
    assert_eq!(child.read_uint32().expect("value"), 7);
    assert_eq!(child.read_key().expect("child end"), None);
    child.finish().expect("child exact");
    assert_eq!(r.offset(), 103);
    assert_eq!(
        r.read_key().expect("parent key"),
        Some((1, WireType::Varint))
    );

    let data = [0x01, 0x80, 0x00];
    let mut r = reader(&data).with_offset(10).with_raw_type(150);
    let mut child = r.submessage(false).expect("child");
    let err = child.read_uint64().expect_err("truncated");
    assert_eq!(err.reason, "need 1 bytes, only 0 remain");
    assert_eq!(err.offset, 12);
    assert_eq!(err.raw_type, Some(150));
    assert!(err.to_string().contains("type 0x96"));

    let data = [0x01, 0x08];
    let mut r = reader(&data);
    let mut child = r.submessage(false).expect("short child");
    assert_eq!(reason(child.finish()), "1 unread message bytes");
    let data = [0x01, 0x00];
    assert_eq!(
        reason(reader(&data).submessage(false).expect("child").read_key()),
        "invalid field number zero"
    );
    let mut child = reader(&data).submessage(true).expect("zero child");
    assert_eq!(child.read_key().expect("zero end"), None);

    let mut r = reader(&[0x03, b'a', b'b', b'c']);
    let mut child = r.submessage(false).expect("explicit");
    assert_eq!(child.read_raw(3).expect("raw"), b"abc");
    child.finish().expect("child done");
    r.finish().expect("parent done");
}

#[test]
fn work_budget_shared_with_children() {
    let data = [0x00, 0x00];
    let mut r = reader(&data).with_max_work(1);
    assert_eq!(r.read_uint32().expect("first"), 0);
    assert_eq!(reason(r.read_uint32()), "wire work limit exceeded");

    let data = [0x01, 0x00, 0x00];
    let mut r = reader(&data).with_max_work(3);
    let mut child = r.submessage(false).expect("child");
    assert_eq!(child.read_uint32().expect("child value"), 0);
    assert_eq!(reason(r.read_uint32()), "wire work limit exceeded");

    let empty: [u8; 0] = [];
    let mut r = reader(&empty).with_max_work(0);
    assert_eq!(r.read_key().expect("end costs nothing"), None);
}

#[test]
fn depth_limit() {
    let mut data = Vec::new();
    for _ in 0..=MAX_SUBMESSAGE_DEPTH {
        let mut outer = varint(data.len() as u64);
        outer.extend_from_slice(&data);
        data = outer;
    }
    let mut reader = reader(&data);
    for _ in 0..MAX_SUBMESSAGE_DEPTH {
        reader = reader.submessage(false).expect("within depth limit");
    }
    assert_eq!(
        reason(reader.submessage(false)),
        "wire depth limit exceeded"
    );
}

#[test]
fn utf8_and_strings() {
    let text = "猫".as_bytes();
    let mut payload = varint(text.len() as u64);
    payload.extend_from_slice(text);
    let mut r = reader(&payload);
    assert_eq!(r.read_string().expect("utf-8"), "猫");
    let data = [0x01, 0xff];
    let err = reader(&data).read_string().expect_err("bad utf-8");
    assert_eq!(err.reason, "invalid UTF-8");
    assert_eq!(err.offset, 1);
}

#[test]
fn keys_and_skip() {
    let field = (1 << 29) - 1;
    let mut key = varint(u64::from(field) << 3);
    key.push(0x00);
    let mut r = reader(&key);
    assert_eq!(
        r.read_key().expect("max field"),
        Some((field, WireType::Varint))
    );
    r.skip(WireType::Varint).expect("skip zero");
    assert_eq!(r.read_key().expect("end"), None);

    for (wire, value) in [
        (WireType::Varint, vec![0x80, 0x01]),
        (WireType::Fixed64, vec![b'0'; 8]),
        (WireType::LengthDelimited, vec![0x03, b'a', b'b', b'c']),
        (WireType::Fixed32, vec![b'0'; 4]),
    ] {
        let mut payload = varint((100_u64 << 3) | u64::from(wire.value()));
        payload.extend_from_slice(&value);
        let mut r = reader(&payload);
        assert_eq!(r.read_key().expect("key"), Some((100, wire)));
        r.skip(wire).expect("skip");
        r.finish().expect("consumed");
    }
    for (data, expected) in [
        (vec![0x00], "invalid field number zero"),
        (vec![0x01], "invalid field number zero"),
        (vec![0x0b], "unsupported wire type 3"),
        (vec![0x0c], "unsupported wire type 4"),
        (vec![0x0e], "unsupported wire type 6"),
        (vec![0x0f], "unsupported wire type 7"),
    ] {
        assert_eq!(reason(reader(&data).read_key()), expected, "data={data:?}");
    }
    let key = varint(1 << 32);
    assert_eq!(reason(reader(&key).read_key()), "uint32 varint overflow");
    let empty: [u8; 0] = [];
    assert_eq!(
        reason(reader(&empty).skip(WireType::Varint)),
        "need 1 bytes, only 0 remain"
    );
}

#[test]
fn expect_wire_reports_the_field_and_type() {
    let data: [u8; 0] = [];
    let r = reader(&data);
    let err = r
        .expect_wire(7, WireType::Varint, WireType::Fixed32)
        .expect_err("mismatch");
    assert_eq!(err.reason(), "field 7 requires wire type 5");
    r.expect_wire(7, WireType::Fixed32, WireType::Fixed32)
        .expect("match");
}

#[test]
fn skip_raw_advances_the_cursor() {
    let data = *b"abc";
    let mut r = reader(&data);
    r.skip_raw(2).expect("skip two bytes");
    assert_eq!(r.offset(), 2);
    assert_eq!(r.read_u8().expect("last byte"), b'c');
    assert_eq!(
        reason(reader(&data).skip_raw(4)),
        "need 4 bytes, only 3 remain"
    );
    let mut r = reader(&data).with_max_work(0);
    assert_eq!(reason(r.skip_raw(1)), "wire work limit exceeded");
}

#[test]
fn fixed_and_skip_bounds() {
    let uid = u64::MAX;
    let mut data = Vec::new();
    data.extend_from_slice(&0_u32.to_le_bytes());
    data.extend_from_slice(&uid.to_le_bytes());
    data.extend_from_slice(&0.0_f32.to_le_bytes());
    data.extend_from_slice(&(-2.5_f64).to_le_bytes());
    data.extend_from_slice(&[0x00, 0x03]);
    data.extend_from_slice("猫".as_bytes());
    data.extend_from_slice(&[0x00, 0x01]);
    let mut r = reader(&data);
    assert_eq!(r.read_fixed32().expect("fixed32"), 0);
    assert_eq!(r.read_fixed64().expect("fixed64"), uid);
    assert_eq!(r.read_float32().expect("f32"), 0.0);
    assert_eq!(r.read_float64().expect("f64"), -2.5);
    assert_eq!(r.read_bytes().expect("empty"), b"");
    assert_eq!(r.read_string().expect("text"), "猫");
    assert!(!r.read_bool().expect("false"));
    assert!(r.read_bool().expect("true"));
    r.finish().expect("done");

    let overlong = [0x05, b'a', b'b'];
    assert_eq!(
        reason(reader(&overlong).read_bytes()),
        "need 5 bytes, only 2 remain"
    );
    let short = [0x80];
    assert_eq!(
        reason(reader(&short).skip(WireType::Varint)),
        "need 1 bytes, only 0 remain"
    );
    let fixed7 = b"0123456";
    assert_eq!(
        reason(reader(fixed7).skip(WireType::Fixed64)),
        "need 8 bytes, only 7 remain"
    );
}

#[test]
fn finish_rejects_trailing_bytes() {
    let data = [0x08, 0x01, 0x09];
    let mut r = reader(&data);
    assert_eq!(r.read_key().expect("key"), Some((1, WireType::Varint)));
    assert_eq!(r.read_uint32().expect("value"), 1);
    assert_eq!(reason(r.finish()), "1 unread message bytes");
}
