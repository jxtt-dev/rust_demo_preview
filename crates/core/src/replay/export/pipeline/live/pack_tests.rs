//! Chunk layout tests, with a reader that rebuilds the JSON value.

use super::*;
use serde_json::{Map, Number, Value, json};

/// Chunk that the viewer tests decode as well.
const FIXTURE: &str = include_str!("../../../../../tests/fixtures/live-chunk.json");

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    strings: Vec<String>,
    shapes: Vec<Vec<String>>,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let part = self.bytes[self.at..self.at + N].try_into().expect("size");
        self.at += N;
        part
    }

    fn varint(&mut self) -> u64 {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let [byte] = self.take();
            value |= u64::from(byte & 0x7f) << shift;
            if byte < 128 {
                break;
            }
        }
        value
    }

    fn text(&self, index: u64) -> Value {
        Value::from(self.strings[usize::try_from(index).expect("index")].as_str())
    }

    fn list(&mut self, len: u64) -> Value {
        (0..len).map(|_| self.value()).collect()
    }

    fn value(&mut self) -> Value {
        let [tag] = self.take();
        match tag {
            TAG_NULL => Value::Null,
            TAG_FALSE => Value::Bool(false),
            TAG_TRUE => Value::Bool(true),
            TAG_UINT => self.varint().into(),
            TAG_NEGATIVE => json!(-i64::try_from(self.varint()).expect("fits")),
            TAG_F64 => number(f64::from_le_bytes(self.take())),
            TAG_STRING => {
                let index = self.varint();
                self.text(index)
            }
            TAG_ARRAY => {
                let len = self.varint();
                self.list(len)
            }
            TAG_TRIPLE => self.list(3),
            TAG_OBJECT => {
                let shape = usize::from(u16::from_le_bytes(self.take()));
                let names = self.shapes[shape].clone();
                let fields: Map<String, Value> =
                    names.into_iter().map(|name| (name, self.value())).collect();
                fields.into()
            }
            TAG_DECIMAL..TAG_SMALL_STRING => {
                let digits = f64::from(i32::from_le_bytes(self.take()));
                number(digits / POW10[usize::from(tag - TAG_DECIMAL)])
            }
            TAG_SMALL_STRING..TAG_SMALL_UINT => self.text(u64::from(tag & 0x3f)),
            _ => u64::from(tag & 0x7f).into(),
        }
    }
}

fn number(value: f64) -> Value {
    Number::from_f64(value).expect("finite").into()
}

/// Decode a chunk into the rows a viewer would see.
pub(in super::super) fn unpack(bytes: &[u8]) -> Vec<Value> {
    let head = |slot: usize| {
        let field = bytes[slot * 4..slot * 4 + 4].try_into().expect("size");
        usize::try_from(u32::from_le_bytes(field)).expect("fits")
    };
    let (total, rows, strings, shapes) = (head(0), head(1), head(2), head(3));
    assert_eq!(total, bytes.len(), "the header holds the chunk size");
    let mut reader = Reader {
        bytes: &bytes[..strings],
        at: HEADER_BYTES,
        strings: serde_json::from_slice(&bytes[strings..shapes]).expect("strings"),
        shapes: serde_json::from_slice(&bytes[shapes..]).expect("shapes"),
    };
    let out = (0..rows).map(|_| reader.value()).collect();
    assert_eq!(reader.at, strings, "the rows end at the string table");
    out
}

/// Compare JSON values as a JavaScript reader sees them: every number is f64.
pub(in super::super) fn as_doubles(value: Value) -> Value {
    match value {
        Value::Number(number) => json!(number.as_f64().expect("f64")),
        Value::Array(items) => items.into_iter().map(as_doubles).collect(),
        Value::Object(fields) => {
            let fields: Map<String, Value> = fields
                .into_iter()
                .map(|(name, value)| (name, as_doubles(value)))
                .collect();
            fields.into()
        }
        other => other,
    }
}

fn pack<T: Serialize>(rows: &[T]) -> Vec<u8> {
    let mut packer = ChunkPacker::new();
    for row in rows {
        packer.push(row).expect("row packs");
    }
    packer.finish().expect("chunk finishes")
}

/// Cheap reproducible bit patterns (`SplitMix64`).
fn bits(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[test]
fn floats_decode_to_the_value_of_their_json_text() {
    let mut state = 7;
    let mut values: Vec<f32> = vec![0.0, -0.0, 0.1, -12.375, 1e-30, 3.4e38, 16_777_216.0, 1e10];
    for _ in 0..200_000 {
        let raw = bits(&mut state);
        // Any bit pattern, and the coordinate range that demos really hold.
        values.push(f32::from_bits(u32::try_from(raw >> 32).expect("32 bits")));
        let step = f32::from(u16::try_from(raw & 0xffff).expect("16 bits"));
        values.push((step - 32_768.0) / 7.3);
    }
    values.retain(|value| value.is_finite());
    let expected: Vec<f64> = values
        .iter()
        .map(|value| {
            let text = serde_json::to_string(value).expect("json");
            text.parse().expect("number")
        })
        .collect();
    let rows = unpack(&pack(&values));
    assert_eq!(rows.len(), expected.len());
    for (row, expected) in rows.iter().zip(expected) {
        let value = row.as_f64().expect("number");
        assert_eq!(value.to_bits(), expected.to_bits(), "{expected:e}");
    }
}

#[test]
fn rows_keep_values_shapes_and_repeated_strings() {
    let rows = [
        json!({ "kind": "a", "n": 127, "list": [1, 2, 3], "inner": { "x": null } }),
        json!({ "kind": "a", "n": 128, "list": [], "inner": { "x": true } }),
        json!({ "kind": "b", "n": -5, "big": 9_007_199_254_740_991_u64, "half": 0.5 }),
        json!({}),
    ];
    let bytes = pack(&rows);
    assert_eq!(unpack(&bytes), rows);
    // Rows of one shape share its field names. A map key is also a string.
    let text = String::from_utf8_lossy(&bytes);
    assert_eq!(text.matches("inner").count(), 2);

    let many: Vec<String> = (0..200)
        .map(|index| format!("text {}", index % 100))
        .collect();
    assert_eq!(unpack(&pack(&many)), many);
}

#[test]
fn the_top_level_source_is_left_out() {
    #[derive(serde::Serialize)]
    struct Row {
        kind: &'static str,
        source: u32,
        inner: Inner,
    }
    #[derive(serde::Serialize)]
    struct Inner {
        source: u32,
    }
    let row = Row {
        kind: "a",
        source: 1,
        inner: Inner { source: 2 },
    };
    assert_eq!(
        unpack(&pack(&[row])),
        [json!({ "kind": "a", "inner": { "source": 2 } })]
    );
}

/// The viewer decodes the same bytes in `tests/unit/packedRows.test.ts`.
#[test]
fn the_shared_fixture_matches_the_encoder() {
    #[derive(serde::Serialize)]
    struct Row<'a> {
        t: Option<u64>,
        f: [f32; 4],
        d: f64,
        s: &'a str,
        list: Vec<Value>,
    }
    let long = "\u{fc}ber \"quoted\" \u{1f600}";
    let mut rows = vec![
        Row {
            t: Some(1_800_000),
            f: [0.1, -2048.337, 1e-7, -0.0],
            d: -123.456,
            s: long,
            list: vec![json!(-7), json!(false), Value::Null, json!({ "k": 300 })],
        },
        Row {
            t: None,
            f: [5.0, 16_777_216.0, 0.333_333_34, 200.0],
            d: 0.0,
            s: "",
            list: vec![json!([1, 2, 3]), json!(true)],
        },
    ];
    let names: Vec<String> = (0..70).map(|index| format!("s{index}")).collect();
    rows.extend(names.iter().map(|name| Row {
        t: Some(1),
        f: [0.0; 4],
        d: 1.5,
        s: name,
        list: Vec::new(),
    }));
    let bytes = pack(&rows);
    let hex = bytes.iter().fold(String::new(), |mut out, byte| {
        use std::fmt::Write;
        write!(out, "{byte:02x}").expect("text");
        out
    });
    let json_rows: Vec<Value> = rows
        .iter()
        .map(|row| {
            let text = serde_json::to_string(row).expect("json");
            serde_json::from_str(&text).expect("value")
        })
        .collect();
    let fixture: Value = serde_json::from_str(FIXTURE).expect("fixture");
    assert_eq!(fixture["hex"], hex.as_str(), "chunk bytes changed");
    let expected: Vec<Value> = json_rows.into_iter().map(as_doubles).collect();
    let decoded: Vec<Value> = unpack(&bytes).into_iter().map(as_doubles).collect();
    assert_eq!(decoded, expected);
    assert_eq!(as_doubles(fixture["rows"].clone()), Value::from(expected));
}
