//! Compact row encoding for live playback.
//!
//! A chunk holds the same values as the JSON records of a `.rustreplay` entry,
//! in a form that is smaller and that the viewer decodes faster than JSON. Any
//! [`Serialize`] type can be a row, so the field names and value rules stay
//! defined in `contract` only. `docs/live-playback.md` describes the layout.

use std::fmt;

use rustc_hash::FxHashMap;
use serde::ser::{self, Serialize};

/// Bytes of the chunk header: total length, row count, and two table offsets.
pub(super) const HEADER_BYTES: usize = 16;

pub(super) const TAG_NULL: u8 = 0;
pub(super) const TAG_FALSE: u8 = 1;
pub(super) const TAG_TRUE: u8 = 2;
pub(super) const TAG_UINT: u8 = 3;
pub(super) const TAG_NEGATIVE: u8 = 4;
pub(super) const TAG_F64: u8 = 5;
pub(super) const TAG_STRING: u8 = 6;
pub(super) const TAG_ARRAY: u8 = 7;
pub(super) const TAG_OBJECT: u8 = 8;
pub(super) const TAG_TRIPLE: u8 = 9;
/// First of 23 decimal tags; the tag adds the power of ten.
pub(super) const TAG_DECIMAL: u8 = 0x10;
/// First of 64 tags that hold a string index.
pub(super) const TAG_SMALL_STRING: u8 = 0x40;
/// First of 128 tags that hold a small unsigned integer.
pub(super) const TAG_SMALL_UINT: u8 = 0x80;

/// Powers of ten that an `f64` holds exactly.
pub(super) const POW10: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
    1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
];

/// Row that the chunk format cannot hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PackError(String);

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PackError {}

impl ser::Error for PackError {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self(message.to_string())
    }
}

/// Strings of one chunk, each stored once.
#[derive(Default)]
struct StringTable {
    list: Vec<Box<str>>,
    by_text: FxHashMap<Box<str>, u32>,
}

impl StringTable {
    fn index(&mut self, text: &str) -> Result<u32, PackError> {
        if let Some(index) = self.by_text.get(text) {
            return Ok(*index);
        }
        let index = count_u32(self.list.len())?;
        self.list.push(text.into());
        self.by_text.insert(text.into(), index);
        Ok(index)
    }
}

/// One step from an object shape to the shape with one more field.
#[derive(PartialEq, Eq, Hash, Clone, Copy)]
struct Step {
    from: u32,
    key: Key,
}

/// Field name identity. A static name compares by address, which is cheaper
/// than its text; two addresses for one name only add an equal shape.
#[derive(PartialEq, Eq, Hash, Clone, Copy)]
enum Key {
    Static(usize, usize),
    Dynamic(u32),
}

/// One prefix of field names.
struct ShapeNode {
    parent: u32,
    name: Box<str>,
    /// Shape number, set when an object ends at this node.
    shape: Option<u16>,
}

/// Object shapes of one chunk: the field names in order, stored once.
struct ShapeTable {
    nodes: Vec<ShapeNode>,
    steps: FxHashMap<Step, u32>,
    shapes: Vec<u32>,
}

impl ShapeTable {
    fn new() -> Self {
        Self {
            nodes: vec![ShapeNode {
                parent: 0,
                name: "".into(),
                shape: None,
            }],
            steps: FxHashMap::default(),
            shapes: Vec::new(),
        }
    }

    fn step(&mut self, from: u32, key: Key, name: &str) -> Result<u32, PackError> {
        let step = Step { from, key };
        if let Some(node) = self.steps.get(&step) {
            return Ok(*node);
        }
        let node = count_u32(self.nodes.len())?;
        self.nodes.push(ShapeNode {
            parent: from,
            name: name.into(),
            shape: None,
        });
        self.steps.insert(step, node);
        Ok(node)
    }

    fn shape(&mut self, node: u32) -> Result<u16, PackError> {
        let count = self.shapes.len();
        let entry = &mut self.nodes[node as usize];
        if let Some(shape) = entry.shape {
            return Ok(shape);
        }
        let shape = u16::try_from(count)
            .map_err(|_| PackError("a chunk has too many object shapes".to_owned()))?;
        entry.shape = Some(shape);
        self.shapes.push(node);
        Ok(shape)
    }

    /// Field names of every shape, in shape order.
    fn names(&self) -> Vec<Vec<&str>> {
        self.shapes
            .iter()
            .map(|end| {
                let mut names = Vec::new();
                let mut node = *end;
                while node != 0 {
                    let entry = &self.nodes[node as usize];
                    names.push(&*entry.name);
                    node = entry.parent;
                }
                names.reverse();
                names
            })
            .collect()
    }
}

/// Builds one chunk from serializable rows.
pub(super) struct ChunkPacker {
    body: Vec<u8>,
    rows: u32,
    strings: StringTable,
    shapes: ShapeTable,
    depth: u32,
}

impl ChunkPacker {
    pub(super) fn new() -> Self {
        Self {
            body: vec![0; HEADER_BYTES],
            rows: 0,
            strings: StringTable::default(),
            shapes: ShapeTable::new(),
            depth: 0,
        }
    }

    /// Append one row.
    pub(super) fn push<T: Serialize + ?Sized>(&mut self, row: &T) -> Result<(), PackError> {
        row.serialize(&mut *self)?;
        self.rows += 1;
        Ok(())
    }

    /// Append the string and shape tables and fill the header.
    pub(super) fn finish(self) -> Result<Vec<u8>, PackError> {
        let Self {
            mut body,
            rows,
            strings,
            shapes,
            ..
        } = self;
        let json = |error: serde_json::Error| PackError(error.to_string());
        let strings_at = count_u32(body.len())?;
        serde_json::to_writer(&mut body, &strings.list).map_err(json)?;
        let shapes_at = count_u32(body.len())?;
        serde_json::to_writer(&mut body, &shapes.names()).map_err(json)?;
        let total = count_u32(body.len())?;
        for (slot, value) in [total, rows, strings_at, shapes_at].into_iter().enumerate() {
            body[slot * 4..slot * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        body.shrink_to_fit();
        Ok(body)
    }

    fn varint(&mut self, mut value: u64) {
        while value > 0x7f {
            self.body.push((value & 0x7f) as u8 | 0x80);
            value >>= 7;
        }
        self.body.push((value & 0x7f) as u8);
    }

    fn unsigned(&mut self, value: u64) {
        if value < 128 {
            self.body.push(TAG_SMALL_UINT | (value & 0x7f) as u8);
        } else {
            self.body.push(TAG_UINT);
            self.varint(value);
        }
    }

    fn signed(&mut self, value: i64) {
        if value < 0 {
            self.body.push(TAG_NEGATIVE);
            self.varint(value.unsigned_abs());
        } else {
            self.unsigned(value.unsigned_abs());
        }
    }

    fn double(&mut self, value: f64) {
        self.body.push(TAG_F64);
        self.body.extend_from_slice(&value.to_le_bytes());
    }

    /// Write the value that a JSON reader gets for `value`.
    ///
    /// JSON carries the shortest decimal text of a float32, and a reader parses
    /// it as a float64, so the bits of the float32 are not the same number.
    fn float(&mut self, value: f32) {
        if !value.is_finite() {
            self.body.push(TAG_NULL);
        } else if let Some((digits, power)) = short_decimal(value) {
            if power == 0 && (0..128).contains(&digits) {
                self.unsigned(u64::from(digits.unsigned_abs()));
            } else {
                self.body.push(TAG_DECIMAL + power);
                self.body.extend_from_slice(&digits.to_le_bytes());
            }
        } else {
            let text = format!("{value:e}");
            self.double(text.parse().unwrap_or_else(|_| f64::from(value)));
        }
    }

    fn string(&mut self, text: &str) -> Result<(), PackError> {
        let index = self.strings.index(text)?;
        if index < 64 {
            self.body.push(TAG_SMALL_STRING | (index & 0x3f) as u8);
        } else {
            self.body.push(TAG_STRING);
            self.varint(u64::from(index));
        }
        Ok(())
    }

    fn array(&mut self, len: Option<usize>) -> Result<ArrayPacker<'_>, PackError> {
        let len = len.ok_or_else(|| PackError("a list has no known length".to_owned()))?;
        if len == 3 {
            self.body.push(TAG_TRIPLE);
        } else {
            self.body.push(TAG_ARRAY);
            self.varint(len as u64);
        }
        self.depth += 1;
        Ok(ArrayPacker { packer: self })
    }

    fn object(&mut self) -> ObjectPacker<'_> {
        self.body.push(TAG_OBJECT);
        let shape_at = self.body.len();
        self.body.extend_from_slice(&[0, 0]);
        let top = self.depth == 0;
        self.depth += 1;
        ObjectPacker {
            packer: self,
            shape_at,
            node: 0,
            top,
        }
    }
}

/// Convert a table size to its stored width.
fn count_u32(count: usize) -> Result<u32, PackError> {
    u32::try_from(count).map_err(|_| PackError("a chunk exceeds 4 GiB".to_owned()))
}

/// Shortest decimal `digits / 10^power` that reads back as `value`.
///
/// `None` when the decimal does not fit, and for a negative zero, which the
/// integer digits cannot hold.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the range check keeps the digits inside i32, and rounding to f32 is the test itself"
)]
fn short_decimal(value: f32) -> Option<(i32, u8)> {
    if value == 0.0 {
        return value.is_sign_positive().then_some((0, 0));
    }
    let wide = f64::from(value);
    // Above 2^24 the shortest text can round an integer digit.
    if wide.abs() >= 16_777_216.0 {
        return None;
    }
    for (power, scale) in (0_u8..).zip(POW10) {
        // JSON writers break a tie between two decimals to the even digit.
        let digits = (wide * scale).round_ties_even();
        if digits.abs() > f64::from(i32::MAX) {
            return None;
        }
        #[expect(
            clippy::float_cmp,
            reason = "the decimal must read back as the same float32"
        )]
        if (digits / scale) as f32 == value {
            return Some((digits as i32, power));
        }
    }
    None
}

/// Writes list items.
pub(super) struct ArrayPacker<'a> {
    packer: &'a mut ChunkPacker,
}

impl ArrayPacker<'_> {
    fn item<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), PackError> {
        value.serialize(&mut *self.packer)
    }

    fn close(self) {
        self.packer.depth -= 1;
    }
}

/// Writes object fields and the shape number.
pub(super) struct ObjectPacker<'a> {
    packer: &'a mut ChunkPacker,
    shape_at: usize,
    node: u32,
    /// True for the row object itself.
    top: bool,
}

impl ObjectPacker<'_> {
    fn field<T: Serialize + ?Sized>(
        &mut self,
        name: &'static str,
        value: &T,
    ) -> Result<(), PackError> {
        // The demo record that made an event is a diagnostic for archives; the
        // viewer never reads it, and it would be a fifth of the timeline.
        if self.top && name == "source" {
            return Ok(());
        }
        let key = Key::Static(name.as_ptr() as usize, name.len());
        self.node = self.packer.shapes.step(self.node, key, name)?;
        value.serialize(&mut *self.packer)
    }

    fn close(self) -> Result<(), PackError> {
        let shape = self.packer.shapes.shape(self.node)?;
        self.packer.body[self.shape_at..self.shape_at + 2].copy_from_slice(&shape.to_le_bytes());
        self.packer.depth -= 1;
        Ok(())
    }
}

impl<'a> ser::Serializer for &'a mut ChunkPacker {
    type Ok = ();
    type Error = PackError;
    type SerializeSeq = ArrayPacker<'a>;
    type SerializeTuple = ArrayPacker<'a>;
    type SerializeTupleStruct = ArrayPacker<'a>;
    type SerializeTupleVariant = ser::Impossible<(), PackError>;
    type SerializeMap = ObjectPacker<'a>;
    type SerializeStruct = ObjectPacker<'a>;
    type SerializeStructVariant = ser::Impossible<(), PackError>;

    fn serialize_bool(self, value: bool) -> Result<(), PackError> {
        self.body.push(if value { TAG_TRUE } else { TAG_FALSE });
        Ok(())
    }
    fn serialize_i8(self, value: i8) -> Result<(), PackError> {
        self.serialize_i64(i64::from(value))
    }
    fn serialize_i16(self, value: i16) -> Result<(), PackError> {
        self.serialize_i64(i64::from(value))
    }
    fn serialize_i32(self, value: i32) -> Result<(), PackError> {
        self.serialize_i64(i64::from(value))
    }
    fn serialize_i64(self, value: i64) -> Result<(), PackError> {
        self.signed(value);
        Ok(())
    }
    fn serialize_u8(self, value: u8) -> Result<(), PackError> {
        self.serialize_u64(u64::from(value))
    }
    fn serialize_u16(self, value: u16) -> Result<(), PackError> {
        self.serialize_u64(u64::from(value))
    }
    fn serialize_u32(self, value: u32) -> Result<(), PackError> {
        self.serialize_u64(u64::from(value))
    }
    fn serialize_u64(self, value: u64) -> Result<(), PackError> {
        self.unsigned(value);
        Ok(())
    }
    fn serialize_f32(self, value: f32) -> Result<(), PackError> {
        self.float(value);
        Ok(())
    }
    fn serialize_f64(self, value: f64) -> Result<(), PackError> {
        if value.is_finite() {
            self.double(value);
        } else {
            self.body.push(TAG_NULL);
        }
        Ok(())
    }
    fn serialize_char(self, value: char) -> Result<(), PackError> {
        self.string(value.encode_utf8(&mut [0; 4]))
    }
    fn serialize_str(self, value: &str) -> Result<(), PackError> {
        self.string(value)
    }
    fn serialize_bytes(self, value: &[u8]) -> Result<(), PackError> {
        self.collect_seq(value)
    }
    fn serialize_none(self) -> Result<(), PackError> {
        self.serialize_unit()
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), PackError> {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<(), PackError> {
        self.body.push(TAG_NULL);
        Ok(())
    }
    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), PackError> {
        self.serialize_unit()
    }
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<(), PackError> {
        self.string(variant)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), PackError> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        _index: u32,
        _variant: &'static str,
        _value: &T,
    ) -> Result<(), PackError> {
        Err(untagged(name))
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<ArrayPacker<'a>, PackError> {
        self.array(len)
    }
    fn serialize_tuple(self, len: usize) -> Result<ArrayPacker<'a>, PackError> {
        self.array(Some(len))
    }
    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        len: usize,
    ) -> Result<ArrayPacker<'a>, PackError> {
        self.array(Some(len))
    }
    fn serialize_tuple_variant(
        self,
        name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, PackError> {
        Err(untagged(name))
    }
    fn serialize_map(self, _len: Option<usize>) -> Result<ObjectPacker<'a>, PackError> {
        Ok(self.object())
    }
    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<ObjectPacker<'a>, PackError> {
        Ok(self.object())
    }
    fn serialize_struct_variant(
        self,
        name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, PackError> {
        Err(untagged(name))
    }
}

/// The contract types tag every enum internally, so no row needs this form.
fn untagged(name: &str) -> PackError {
    PackError(format!("{name} has an externally tagged variant"))
}

impl ser::SerializeSeq for ArrayPacker<'_> {
    type Ok = ();
    type Error = PackError;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), PackError> {
        self.item(value)
    }
    fn end(self) -> Result<(), PackError> {
        self.close();
        Ok(())
    }
}

impl ser::SerializeTuple for ArrayPacker<'_> {
    type Ok = ();
    type Error = PackError;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), PackError> {
        self.item(value)
    }
    fn end(self) -> Result<(), PackError> {
        self.close();
        Ok(())
    }
}

impl ser::SerializeTupleStruct for ArrayPacker<'_> {
    type Ok = ();
    type Error = PackError;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), PackError> {
        self.item(value)
    }
    fn end(self) -> Result<(), PackError> {
        self.close();
        Ok(())
    }
}

impl ser::SerializeStruct for ObjectPacker<'_> {
    type Ok = ();
    type Error = PackError;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), PackError> {
        self.field(key, value)
    }
    fn end(self) -> Result<(), PackError> {
        self.close()
    }
}

impl ser::SerializeMap for ObjectPacker<'_> {
    type Ok = ();
    type Error = PackError;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), PackError> {
        let value = serde_json::to_value(key).map_err(ser::Error::custom)?;
        let name = value
            .as_str()
            .ok_or_else(|| PackError("a map key is not text".to_owned()))?;
        let key = Key::Dynamic(self.packer.strings.index(name)?);
        self.node = self.packer.shapes.step(self.node, key, name)?;
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), PackError> {
        value.serialize(&mut *self.packer)
    }
    fn end(self) -> Result<(), PackError> {
        self.close()
    }
}

#[cfg(test)]
#[path = "pack_tests.rs"]
pub(super) mod tests;
