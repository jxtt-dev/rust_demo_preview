//! Bounded wire primitives for demo payloads.
//!
//! A wire reader is a cursor over immutable bytes with absolute source
//! offsets, a shared work budget, and a child depth limit. Keys are
//! `(field_number, wire_type)` pairs; field order is not significant, and
//! unknown fields skip by type.

use std::cell::Cell;
use std::fmt;
use std::rc::Rc;

use thiserror::Error;

use crate::limits::MAX_SUBMESSAGE_DEPTH;

/// Work budget of one reader tree: the root reader and all its children.
pub(crate) const DEFAULT_WORK_BUDGET: u32 = 100_000;

/// Encode one unsigned LEB128 varint into a new buffer.
///
/// Demo headers, map bodies, trim, and test fixtures share this encoding.
#[must_use]
pub(crate) fn encode_varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value > 127 {
        out.push(u8::try_from(value & 0x7f).expect("low seven bits fit in u8") | 128);
        value >>= 7;
    }
    out.push(u8::try_from(value).expect("final byte fits in u8"));
    out
}

/// Protobuf wire type for one field value.
///
/// Only the four types that occur in demo payloads are represented.
/// Unknown values fail at `read_key` with the raw wire type in the error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum WireType {
    /// Varint (`0`).
    Varint,
    /// Little-endian 64-bit (`1`).
    Fixed64,
    /// Length-delimited (`2`).
    LengthDelimited,
    /// Little-endian 32-bit (`5`).
    Fixed32,
}

impl WireType {
    /// Numeric value on the wire.
    #[must_use]
    pub(crate) fn value(self) -> u8 {
        match self {
            Self::Varint => 0,
            Self::Fixed64 => 1,
            Self::LengthDelimited => 2,
            Self::Fixed32 => 5,
        }
    }
}

impl TryFrom<u8> for WireType {
    type Error = u8;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Varint),
            1 => Ok(Self::Fixed64),
            2 => Ok(Self::LengthDelimited),
            5 => Ok(Self::Fixed32),
            other => Err(other),
        }
    }
}

/// Invalid payload, with an absolute source offset and optional raw packet type.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub struct WireError {
    /// Human-readable cause.
    pub(crate) reason: String,
    /// Absolute source byte offset of the failure.
    pub(crate) offset: u64,
    /// Raw packet type of the enclosing record, if known.
    pub(crate) raw_type: Option<u8>,
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at offset {}", self.reason, self.offset)?;
        if let Some(raw) = self.raw_type {
            write!(f, ", type 0x{raw:02x}")?;
        }
        Ok(())
    }
}

impl WireError {
    /// Human-readable cause.
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// Absolute source byte offset of the failure.
    #[must_use]
    pub const fn offset(&self) -> u64 {
        self.offset
    }

    /// Raw packet type of the enclosing record, if known.
    #[must_use]
    pub const fn raw_type(&self) -> Option<u8> {
        self.raw_type
    }

    /// Build an error with the reader's current offset and raw packet type.
    fn at(reader: &WireReader<'_>, reason: impl Into<String>, offset: u64) -> Self {
        Self {
            reason: reason.into(),
            offset,
            raw_type: reader.raw_type,
        }
    }
}

/// Cursor over immutable bytes with a shared work budget and depth limit.
///
/// The default mode ends only at the byte limit. In zero-terminated mode a
/// literal zero key also ends the message and is consumed. Child readers from
/// [`WireReader::submessage`] share the work budget but have their own cursor
/// and byte limit.
#[derive(Debug, Clone)]
pub(crate) struct WireReader<'a> {
    data: &'a [u8],
    pos: usize,
    base_offset: u64,
    raw_type: Option<u8>,
    zero_terminated: bool,
    ended: bool,
    depth: usize,
    max_depth: usize,
    local_budget: Cell<u32>,
    // Promoted to shared ownership on the first submessage so nested readers draw from one work limit.
    // Decode runs on one thread, so Rc<Cell> needs no thread safety.
    shared_budget: Option<Rc<Cell<u32>>>,
}

impl<'a> WireReader<'a> {
    /// Create a reader over `data` with default limits (depth 64, work 100,000).
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self::new_with_budget(data, None)
    }

    /// Set the absolute source offset of the first byte.
    #[must_use]
    pub(crate) fn with_offset(mut self, offset: u64) -> Self {
        self.base_offset = offset;
        self
    }

    /// Set the raw packet type carried into errors.
    #[must_use]
    pub(crate) fn with_raw_type(mut self, raw_type: u8) -> Self {
        self.raw_type = Some(raw_type);
        self
    }

    /// Enable zero-terminated mode, where a literal zero key ends the message.
    #[must_use]
    pub(crate) fn with_zero_terminated(mut self, zero_terminated: bool) -> Self {
        self.zero_terminated = zero_terminated;
        self
    }

    /// Set the total work operations allowed for the root and its children.
    #[must_use]
    pub(crate) fn with_max_work(self, max_work: u32) -> Self {
        self.budget().set(max_work);
        self
    }

    /// Absolute source offset of the cursor.
    pub(crate) fn offset(&self) -> u64 {
        self.base_offset + self.pos as u64
    }

    /// Bytes of this reader's data that remain unread.
    pub(crate) fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    /// Build a contextual error at the current offset.
    pub(crate) fn fail(&self, reason: impl Into<String>) -> WireError {
        WireError::at(self, reason, self.offset())
    }

    /// Build a contextual error at an explicit absolute offset.
    pub(crate) fn fail_at(&self, reason: impl Into<String>, offset: u64) -> WireError {
        WireError::at(self, reason, offset)
    }

    fn new_with_budget(data: &'a [u8], budget: Option<Rc<Cell<u32>>>) -> Self {
        Self {
            data,
            pos: 0,
            base_offset: 0,
            raw_type: None,
            zero_terminated: false,
            ended: false,
            depth: 0,
            max_depth: MAX_SUBMESSAGE_DEPTH,
            local_budget: Cell::new(DEFAULT_WORK_BUDGET),
            shared_budget: budget,
        }
    }

    fn budget(&self) -> &Cell<u32> {
        self.shared_budget.as_deref().unwrap_or(&self.local_budget)
    }

    fn shared_or_promote(&mut self) -> Rc<Cell<u32>> {
        if let Some(rc) = self.shared_budget.clone() {
            rc
        } else {
            let rc = Rc::new(Cell::new(self.local_budget.get()));
            self.shared_budget = Some(Rc::clone(&rc));
            rc
        }
    }

    fn consume_work(&self) -> Result<(), WireError> {
        if self.ended {
            return Err(self.fail("read after message end"));
        }
        let b = self.budget();
        let left = b.get();
        if left == 0 {
            return Err(self.fail("wire work limit exceeded"));
        }
        b.set(left - 1);
        Ok(())
    }

    fn require(&self, size: usize) -> Result<(), WireError> {
        if size > self.remaining() {
            return Err(self.fail(format!(
                "need {size} bytes, only {} remain",
                self.remaining()
            )));
        }
        Ok(())
    }

    fn byte_at(&self, index: usize) -> Result<u8, WireError> {
        self.data
            .get(index)
            .copied()
            .ok_or_else(|| self.fail("truncated varint"))
    }

    fn varint(&mut self, bits: u32) -> Result<u64, WireError> {
        let start = self.offset();
        self.require(1)?;
        let mut byte = self.byte_at(self.pos)?;
        self.pos += 1;
        if byte < 128 {
            return Ok(u64::from(byte));
        }
        let mut value = u64::from(byte & 127);
        let mut shift = 7_u32;
        while shift < bits {
            self.require(1)?;
            byte = self.byte_at(self.pos)?;
            self.pos += 1;
            if bits - shift <= 7 && u32::from(byte) >= 1_u32 << core::cmp::min(7, bits - shift) {
                return Err(self.fail_at(format!("uint{bits} varint overflow"), start));
            }
            value |= u64::from(byte & 127) << shift;
            if byte & 128 == 0 {
                return Ok(value);
            }
            shift += 7;
        }
        Err(self.fail_at(format!("uint{bits} varint overflow"), start))
    }

    /// Read the next `(field_number, wire_type)` key, or `None` at the end.
    pub(crate) fn read_key(&mut self) -> Result<Option<(u32, WireType)>, WireError> {
        if self.ended {
            return Ok(None);
        }
        if self.remaining() == 0 {
            self.ended = true;
            return Ok(None);
        }
        self.consume_work()?;
        let start = self.offset();
        if self.zero_terminated && self.byte_at(self.pos)? == 0 {
            self.pos += 1;
            self.ended = true;
            return Ok(None);
        }
        let key = self.varint(32)?;
        // `varint(32)` bounds `key` to 32 bits, so both casts always fit.
        let field = u32::try_from(key >> 3).expect("32-bit key high bits fit in u32");
        let raw = u8::try_from(key & 7).expect("three low key bits fit in u8");
        if field == 0 {
            return Err(self.fail_at("invalid field number zero", start));
        }
        match WireType::try_from(raw) {
            Ok(wire) => Ok(Some((field, wire))),
            Err(other) => Err(self.fail_at(format!("unsupported wire type {other}"), start)),
        }
    }

    /// Check that `actual` equals `expected` for `field`.
    ///
    /// # Errors
    ///
    /// Returns [`WireError`] that names `field` and `expected` when the types
    /// differ.
    pub(crate) fn expect_wire(
        &self,
        field: u32,
        actual: WireType,
        expected: WireType,
    ) -> Result<(), WireError> {
        if actual == expected {
            Ok(())
        } else {
            Err(self.fail(format!(
                "field {field} requires wire type {}",
                expected.value()
            )))
        }
    }

    /// Read a `uint32` varint.
    pub(crate) fn read_uint32(&mut self) -> Result<u32, WireError> {
        self.consume_work()?;
        let value = self.varint(32)?;
        Ok(u32::try_from(value).expect("varint(32) bounds the value to 32 bits"))
    }

    /// Read a `uint64` varint.
    pub(crate) fn read_uint64(&mut self) -> Result<u64, WireError> {
        self.consume_work()?;
        self.varint(64)
    }

    /// Read an `int32` with two's-complement casts; negatives may use ten bytes.
    pub(crate) fn read_int32(&mut self) -> Result<i32, WireError> {
        let value = self.read_uint64()?;
        let low =
            u32::try_from(value & u64::from(u32::MAX)).expect("value is masked to the low 32 bits");
        Ok(i32::from_ne_bytes(low.to_ne_bytes()))
    }

    /// Read an `int64` with a two's-complement cast.
    pub(crate) fn read_int64(&mut self) -> Result<i64, WireError> {
        let value = self.read_uint64()?;
        Ok(i64::from_ne_bytes(value.to_ne_bytes()))
    }

    /// Read exactly `size` bytes without a length prefix; returns owned bytes.
    pub(crate) fn read_raw(&mut self, size: usize) -> Result<Vec<u8>, WireError> {
        self.read_slice(size).map(<[u8]>::to_vec)
    }

    /// Read exactly `size` bytes without a length prefix as a borrow without copying.
    pub(crate) fn read_slice(&mut self, size: usize) -> Result<&'a [u8], WireError> {
        self.consume_work()?;
        self.require(size)?;
        let end = self.pos + size;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| self.fail("truncated raw bytes"))?;
        self.pos = end;
        Ok(slice)
    }

    /// Read a single byte.
    pub(crate) fn read_u8(&mut self) -> Result<u8, WireError> {
        Ok(self.fixed_bytes::<1>()?[0])
    }

    /// Read a boolean from one byte; only 0 and 1 are accepted.
    ///
    /// A protobuf `bool` is a varint, but a demo writes the single bytes 0 and
    /// 1, and any other encoding is out of contract.
    pub(crate) fn read_bool(&mut self) -> Result<bool, WireError> {
        let start = self.offset();
        let value = self.read_u8()?;
        match value {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(self.fail_at("invalid boolean value", start)),
        }
    }

    fn fixed_bytes<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        self.consume_work()?;
        self.require(N)?;
        let end = self.pos + N;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| self.fail("truncated fixed value"))?;
        let mut out = [0_u8; N];
        out.copy_from_slice(slice);
        self.pos = end;
        Ok(out)
    }

    /// Read an unsigned little-endian 32-bit fixed integer.
    pub(crate) fn read_fixed32(&mut self) -> Result<u32, WireError> {
        Ok(u32::from_le_bytes(self.fixed_bytes::<4>()?))
    }

    /// Read an unsigned little-endian 64-bit fixed integer.
    pub(crate) fn read_fixed64(&mut self) -> Result<u64, WireError> {
        Ok(u64::from_le_bytes(self.fixed_bytes::<8>()?))
    }

    /// Read a little-endian 32-bit float; NaN and infinity are rejected.
    pub(crate) fn read_float32(&mut self) -> Result<f32, WireError> {
        let start = self.offset();
        let value = f32::from_le_bytes(self.fixed_bytes::<4>()?);
        if !value.is_finite() {
            return Err(self.fail_at("non-finite floating-point value", start));
        }
        Ok(value)
    }

    /// Read a little-endian 64-bit float; NaN and infinity are rejected.
    pub(crate) fn read_float64(&mut self) -> Result<f64, WireError> {
        let start = self.offset();
        let value = f64::from_le_bytes(self.fixed_bytes::<8>()?);
        if !value.is_finite() {
            return Err(self.fail_at("non-finite floating-point value", start));
        }
        Ok(value)
    }

    /// Read `uint32`-length-prefixed bytes, bounded before the copy.
    pub(crate) fn read_bytes(&mut self) -> Result<Vec<u8>, WireError> {
        let size = self.read_uint32()?;
        let len = usize::try_from(size).expect("a u32 length fits in usize");
        self.read_raw(len)
    }

    /// Read `uint32`-length-prefixed strict UTF-8, with no replacement bytes.
    pub(crate) fn read_string(&mut self) -> Result<String, WireError> {
        self.read_str_ref().map(str::to_owned)
    }

    /// Read `uint32`-length-prefixed strict UTF-8 as a borrow without copying.
    pub(crate) fn read_str_ref(&mut self) -> Result<&'a str, WireError> {
        let size = self.read_uint32()?;
        let len = usize::try_from(size).expect("a u32 length fits in usize");
        let start = self.offset();
        let bytes = self.read_slice(len)?;
        std::str::from_utf8(bytes).map_err(|error| {
            let bad = start + error.valid_up_to() as u64;
            self.fail_at("invalid UTF-8", bad)
        })
    }

    /// Enter a length-prefixed submessage sharing bytes and the work budget.
    ///
    /// `zero_terminated` makes a literal zero key end the child message. The
    /// read charges two work units: one for the length varint and one for the
    /// submessage itself.
    pub(crate) fn submessage(
        &mut self,
        zero_terminated: bool,
    ) -> Result<WireReader<'a>, WireError> {
        let size = self.read_uint32()?;
        let length = usize::try_from(size).expect("a u32 length fits in usize");
        self.consume_work()?;
        self.submessage_body(length, zero_terminated)
    }

    fn submessage_body(
        &mut self,
        length: usize,
        zero_terminated: bool,
    ) -> Result<WireReader<'a>, WireError> {
        if self.depth >= self.max_depth {
            return Err(self.fail("wire depth limit exceeded"));
        }
        self.require(length)?;
        let end = self.pos + length;
        let bytes = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| self.fail("truncated submessage"))?;
        let mut child = WireReader::new_with_budget(bytes, Some(self.shared_or_promote()));
        child.base_offset = self.offset();
        child.raw_type = self.raw_type;
        child.zero_terminated = zero_terminated;
        child.depth = self.depth + 1;
        child.max_depth = self.max_depth;
        self.pos = end;
        Ok(child)
    }

    /// Skip exactly `size` bytes without a length prefix or a copy.
    pub(crate) fn skip_raw(&mut self, size: usize) -> Result<(), WireError> {
        self.consume_work()?;
        self.require(size)?;
        self.pos += size;
        Ok(())
    }

    /// Skip one unknown value without copying a length-delimited payload.
    pub(crate) fn skip(&mut self, wire_type: WireType) -> Result<(), WireError> {
        self.consume_work()?;
        let size = match wire_type {
            WireType::Varint => {
                self.varint(64)?;
                return Ok(());
            }
            WireType::LengthDelimited => {
                let size = self.varint(32)?;
                usize::try_from(size).expect("a u32 length fits in usize")
            }
            WireType::Fixed64 => 8,
            WireType::Fixed32 => 4,
        };
        self.require(size)?;
        self.pos += size;
        Ok(())
    }

    /// Require exact consumption; never accepts or skips trailing data.
    pub(crate) fn finish(&mut self) -> Result<(), WireError> {
        if self.remaining() != 0 {
            return Err(self.fail(format!("{} unread message bytes", self.remaining())));
        }
        self.ended = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
