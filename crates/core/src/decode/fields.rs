//! Shared wire field readers for component decoders.
//!
//! The helpers read a float, a length-prefixed UTF-8 string, a vector, or the
//! presence-tracked `Supplied` state. `SeenFields` rejects a repeated singular
//! field, and `SmallSet` holds small sets of non-scalar keys.
use super::diagnostics::{DecoderSession, GapKind};
use crate::contract::{F32, F64InF32Range};
use crate::limits::{MAX_COLLECTION, MAX_STRING_BYTES};
use crate::wire::{WireError, WireReader, WireType};
use rustc_hash::FxHashSet;

/// Reject one more member of a repeated field that becomes an archive array.
///
/// `len` is the current length. The check allows exactly [`MAX_COLLECTION`]
/// members and rejects the next one.
pub(crate) fn check_collection_len(
    reader: &WireReader<'_>,
    len: usize,
    label: &str,
) -> Result<(), WireError> {
    if len >= MAX_COLLECTION {
        return Err(reader.fail(format!("{label} exceeds {MAX_COLLECTION} entries")));
    }
    Ok(())
}

/// Absent, null, or valued wire field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum Supplied<T> {
    /// Field was not supplied.
    #[default]
    Absent,
    /// Field was supplied as null.
    Null,
    /// Field was supplied with a value.
    Value(T),
}

impl<T> Supplied<T> {
    /// True when the field was not supplied.
    #[must_use]
    pub(crate) fn is_absent(&self) -> bool {
        matches!(self, Self::Absent)
    }

    /// Present value, or `None` for absent and null.
    #[must_use]
    pub(crate) fn value(self) -> Option<T> {
        match self {
            Self::Value(inner) => Some(inner),
            Self::Absent | Self::Null => None,
        }
    }
}

/// Wire bit pattern of the positive-infinity health sentinel.
pub(crate) const SENTINEL_HEALTH: u32 = 0x7F80_0000;

/// Number of values held inline by [`SmallSet`] before it spills to a hash set.
const SMALL_SET_INLINE: usize = 32;

/// Read a wire float32 as a finite [`F32`].
///
/// # Errors
///
/// Returns [`WireError`] when the field is missing or not finite.
pub(crate) fn read_f32r(reader: &mut WireReader<'_>, label: &str) -> Result<F32, WireError> {
    let value = reader
        .read_float32()
        .map_err(|e| reader.fail_at(format!("{label}: {}", e.reason), e.offset))?;
    Ok(F32::new(value).expect("read_float32 rejects non-finite values"))
}

/// Length prefix encoding of a string field.
#[derive(Debug, Clone, Copy)]
enum LengthPrefix {
    Varint,
    Fixed32,
}

/// Read a length-prefixed strict UTF-8 string bounded by `max` bytes.
///
/// Returns the text and the byte offset of its first byte. `exact` requires the
/// string to fill the rest of the reader.
fn read_utf8(
    reader: &mut WireReader<'_>,
    label: &str,
    prefix: LengthPrefix,
    max: usize,
    exact: bool,
) -> Result<(String, u64), WireError> {
    let size = match prefix {
        LengthPrefix::Varint => reader.read_uint32()?,
        LengthPrefix::Fixed32 => reader.read_fixed32()?,
    };
    let len = usize::try_from(size).map_err(|_| reader.fail("length out of range"))?;
    let start = reader.offset();
    if len > max {
        return Err(reader.fail_at(format!("{label} exceeds {max} UTF-8 bytes"), start));
    }
    if exact && len != reader.remaining() {
        return Err(reader.fail_at(format!("{label} length must fill the record body"), start));
    }
    let bytes = reader.read_slice(len)?;
    let text = std::str::from_utf8(bytes)
        .map_err(|e| {
            reader.fail_at(
                format!("invalid {label} UTF-8"),
                start + e.valid_up_to() as u64,
            )
        })?
        .to_owned();
    Ok((text, start))
}

/// Read a `uint32`-length-prefixed strict UTF-8 string bounded by [`MAX_STRING_BYTES`].
pub(crate) fn read_text(reader: &mut WireReader<'_>, label: &str) -> Result<String, WireError> {
    read_utf8(reader, label, LengthPrefix::Varint, MAX_STRING_BYTES, false).map(|(text, _)| text)
}

/// Read a `fixed32`-length-prefixed strict UTF-8 string bounded by `max` bytes.
pub(crate) fn read_text_fixed(
    reader: &mut WireReader<'_>,
    label: &str,
    max: usize,
    exact: bool,
) -> Result<String, WireError> {
    read_utf8(reader, label, LengthPrefix::Fixed32, max, exact).map(|(text, _)| text)
}

/// Read a fixed32 reserved word and reject a nonzero value.
///
/// # Errors
///
/// Returns [`WireError`] when the word is nonzero.
pub(crate) fn read_reserved_zero(
    reader: &mut WireReader<'_>,
    message: &str,
) -> Result<(), WireError> {
    let offset = reader.offset();
    if reader.read_fixed32()? != 0 {
        return Err(reader.fail_at(message, offset));
    }
    Ok(())
}

/// Read a health word; the positive-infinity sentinel becomes `None`.
///
/// # Errors
///
/// Returns [`WireError`] when the value is not finite and not the sentinel.
pub(crate) fn read_health(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
    label: &str,
) -> Result<Option<F32>, WireError> {
    let start = reader.offset();
    let bits = reader.read_fixed32()?;
    if bits == SENTINEL_HEALTH {
        session.gap_with_detail(
            t_ms,
            GapKind::HealthSentinel,
            format!("{label} positive-infinity sentinel recorded; represented as unknown"),
        );
        return Ok(None);
    }
    let value = f32::from_bits(bits);
    F32::new(value)
        .map(Some)
        .ok_or_else(|| reader.fail_at(format!("{label}: non-finite floating-point value"), start))
}

/// Read one member of a consecutive run of varint link fields that starts at 1.
///
/// `links[0]` holds field 1, `links[1]` field 2, and so on. A field outside the
/// run is a wire error.
pub(crate) fn read_link_fields<const N: usize>(
    reader: &mut WireReader<'_>,
    field: u32,
    wire: WireType,
    links: &mut [Option<u64>; N],
) -> Result<(), WireError> {
    reader.expect_wire(field, wire, WireType::Varint)?;
    let index = usize::try_from(field)
        .ok()
        .and_then(|field| field.checked_sub(1))
        .filter(|index| *index < N)
        .ok_or_else(|| reader.fail(format!("unexpected link field {field}")))?;
    links[index] = Some(reader.read_uint64()?);
    Ok(())
}

/// Read a singular field into `slot` after the wire-type and repeat checks.
///
/// The closure reads the value. This keeps one outer match arm per field, so no
/// inner catch-all arm can hide an impossible field number.
pub(crate) fn read_singular<T>(
    reader: &mut WireReader<'_>,
    field: u32,
    wire: WireType,
    expected: WireType,
    seen: &mut SeenFields,
    slot: &mut Option<T>,
    read: impl FnOnce(&mut WireReader<'_>) -> Result<T, WireError>,
) -> Result<(), WireError> {
    reader.expect_wire(field, wire, expected)?;
    seen.check(field, reader)?;
    *slot = Some(read(reader)?);
    Ok(())
}

/// Read one `uint64` varint field into `slot` after the wire-type and repeat checks.
pub(crate) fn read_uint64_field(
    reader: &mut WireReader<'_>,
    field: u32,
    wire: WireType,
    seen: &mut SeenFields,
    slot: &mut Option<u64>,
) -> Result<(), WireError> {
    reader.expect_wire(field, wire, WireType::Varint)?;
    seen.check(field, reader)?;
    *slot = Some(reader.read_uint64()?);
    Ok(())
}

/// Read one `uint32` varint field into `slot` after the wire-type and repeat checks.
pub(crate) fn read_uint32_field(
    reader: &mut WireReader<'_>,
    field: u32,
    wire: WireType,
    seen: &mut SeenFields,
    slot: &mut Option<u32>,
) -> Result<(), WireError> {
    reader.expect_wire(field, wire, WireType::Varint)?;
    seen.check(field, reader)?;
    *slot = Some(reader.read_uint32()?);
    Ok(())
}

/// Read one `int32` varint field into `slot` after the wire-type and repeat checks.
pub(crate) fn read_int32_field(
    reader: &mut WireReader<'_>,
    field: u32,
    wire: WireType,
    seen: &mut SeenFields,
    slot: &mut Option<i32>,
) -> Result<(), WireError> {
    reader.expect_wire(field, wire, WireType::Varint)?;
    seen.check(field, reader)?;
    *slot = Some(reader.read_int32()?);
    Ok(())
}

/// Read one boolean varint field into `slot` after the wire-type and repeat checks.
pub(crate) fn read_bool_field(
    reader: &mut WireReader<'_>,
    field: u32,
    wire: WireType,
    seen: &mut SeenFields,
    slot: &mut Option<bool>,
) -> Result<(), WireError> {
    reader.expect_wire(field, wire, WireType::Varint)?;
    seen.check(field, reader)?;
    *slot = Some(reader.read_bool()?);
    Ok(())
}

/// Read a vector sub-message. The game's serializer leaves out a zero float, so an
/// omitted component is the zero default, not an unknown value.
fn read_vector<const N: usize>(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    label: &'static str,
) -> Result<[Option<F32>; N], WireError> {
    let mut values = [Some(F32::ZERO); N];
    let mut seen = 0_u32;
    let mut child = reader.submessage(false)?;
    while let Some((field, wire)) = child.read_key()? {
        let index = usize::try_from(field)
            .ok()
            .and_then(|field| field.checked_sub(1))
            .filter(|index| *index < N);
        let Some(index) = index else {
            session.skip_unsupported_component(&mut child, label, field, wire)?;
            continue;
        };
        child.expect_wire(field, wire, WireType::Fixed32)?;
        if seen & (1 << index) != 0 {
            return Err(child.fail(format!("{label}: duplicate component {field}")));
        }
        seen |= 1 << index;
        let start = child.offset();
        let value = child.read_float32().map_err(|e| {
            child.fail_at(format!("{label} component {field}: {}", e.reason), start)
        })?;
        values[index] = Some(F32::new(value).expect("read_float32 rejects non-finite values"));
    }
    child.finish()?;
    Ok(values)
}

/// Read a three-component vector; omitted components are zero.
pub(crate) fn read_vector3(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    label: &'static str,
) -> Result<[Option<F32>; 3], WireError> {
    read_vector(session, reader, label)
}

/// Read a four-component vector; omitted components are zero.
pub(crate) fn read_vector4(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    label: &'static str,
) -> Result<[Option<F32>; 4], WireError> {
    read_vector(session, reader, label)
}

/// Stack-allocated set: linear scan for up to [`SMALL_SET_INLINE`] entries, then a hash set.
#[derive(Debug, Default)]
pub(crate) struct SmallSet<T> {
    /// Inline buffer.
    inline: [T; SMALL_SET_INLINE],
    /// Number of inline entries.
    len: usize,
    /// Overflow entries beyond the inline buffer.
    spill: FxHashSet<T>,
}

impl<T: Copy + Eq + std::hash::Hash + Default> SmallSet<T> {
    /// Insert `value`; returns false when it was already present.
    pub(crate) fn insert(&mut self, value: T) -> bool {
        if self.inline[..self.len].contains(&value) {
            return false;
        }
        if self.len < SMALL_SET_INLINE {
            self.inline[self.len] = value;
            self.len += 1;
            true
        } else {
            self.spill.insert(value)
        }
    }
}

/// Tracks the singular fields already decoded from one message.
///
/// A repeated supported singular field is a wire error.
#[derive(Debug, Default)]
pub(crate) struct SeenFields {
    low: u64,
    high: Option<FxHashSet<u32>>,
}

impl SeenFields {
    /// Record `field`; fails when the field was already decoded.
    ///
    /// # Errors
    ///
    /// Returns [`WireError`] when `field` repeats.
    pub(crate) fn check(&mut self, field: u32, reader: &WireReader<'_>) -> Result<(), WireError> {
        if field < 64 {
            let bit = 1_u64 << field;
            if (self.low & bit) != 0 {
                return Err(reader.fail(format!("duplicate supported singular field {field}")));
            }
            self.low |= bit;
            Ok(())
        } else if !self
            .high
            .get_or_insert_with(FxHashSet::default)
            .insert(field)
        {
            Err(reader.fail(format!("duplicate supported singular field {field}")))
        } else {
            Ok(())
        }
    }
}

/// Read a wire float64 as a range-checked contract float.
///
/// # Errors
///
/// Returns [`WireError`] when the value is outside float32 range.
pub(crate) fn read_f64r(
    reader: &mut WireReader<'_>,
    label: &str,
) -> Result<F64InF32Range, WireError> {
    let value = reader.read_float64()?;
    F64InF32Range::new(value)
        .ok_or_else(|| reader.fail(format!("{label}: expected finite float32-range number")))
}
