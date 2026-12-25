//! Scalar contract types: canonical decimal IDs, lifetime keys, and finite floats.
//!
//! Parsing rejects non-canonical text and out-of-range values at the boundary.

use core::cmp::Ordering;
use core::fmt;
use core::str::FromStr;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::ContractError;
use crate::limits::{ENTITY_KEY_ASCII_BYTES, MAX_SAFE_INTEGER};

/// True when `value` is finite and rounds to a finite `f32`.
///
/// The largest `f32` serializes as `3.4028235e38`, which parses as an `f64`
/// above `f32::MAX`. This rule accepts it because the float32 round trip is
/// finite.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the check is about the float32 rounding result; truncation is the defined conversion"
)]
pub(crate) fn fits_f32(value: f64) -> bool {
    value.is_finite() && (value as f32).is_finite()
}

/// True when `text` is a canonical unsigned decimal string (`"0"` or `[1-9][0-9]*`).
fn is_canonical_unsigned(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let bytes = text.as_bytes();
    if bytes.len() == 1 {
        return bytes[0].is_ascii_digit();
    }
    bytes[0] != b'0' && bytes.iter().all(u8::is_ascii_digit)
}

/// True when `text` is a canonical signed decimal string.
fn is_canonical_signed(text: &str) -> bool {
    if let Some(rest) = text.strip_prefix('-') {
        return is_canonical_unsigned(rest) && rest != "0";
    }
    is_canonical_unsigned(text)
}

pub(crate) fn parse_unsigned(text: &str, path: &str) -> Result<u64, ContractError> {
    if !is_canonical_unsigned(text) {
        return Err(ContractError::syntax(
            path,
            "expected canonical decimal string",
        ));
    }
    if text.len() > 20 {
        return Err(ContractError::range(path, "64-bit identifier out of range"));
    }
    text.parse::<u64>()
        .map_err(|_| ContractError::range(path, "64-bit identifier out of range"))
}

pub(crate) fn parse_u32(text: &str, path: &str) -> Result<u32, ContractError> {
    if !is_canonical_unsigned(text) {
        return Err(ContractError::syntax(
            path,
            "expected canonical decimal string",
        ));
    }
    if text.len() > 10 {
        return Err(ContractError::range(path, "32-bit identifier out of range"));
    }
    text.parse::<u32>()
        .map_err(|_| ContractError::range(path, "32-bit identifier out of range"))
}

pub(crate) fn parse_signed(text: &str, path: &str) -> Result<i64, ContractError> {
    if !is_canonical_signed(text) {
        return Err(ContractError::syntax(
            path,
            "expected canonical decimal string",
        ));
    }
    if text.len() > 20 {
        return Err(ContractError::range(path, "64-bit identifier out of range"));
    }
    text.parse::<i64>()
        .map_err(|_| ContractError::range(path, "64-bit identifier out of range"))
}

fn emit_u64<S: Serializer>(value: u64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(itoa::Buffer::new().format(value))
}

fn emit_u32<S: Serializer>(value: u32, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(itoa::Buffer::new().format(value))
}

struct DecU32Visitor;

impl Visitor<'_> for DecU32Visitor {
    type Value = u32;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("canonical unsigned 32-bit decimal string")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<u32, E> {
        parse_u32(value, "value").map_err(|error| E::custom(error.to_string()))
    }
}

fn emit_i64<S: Serializer>(value: i64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(itoa::Buffer::new().format(value))
}

struct DecU64Visitor;

impl Visitor<'_> for DecU64Visitor {
    type Value = u64;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("canonical unsigned 64-bit decimal string")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<u64, E> {
        parse_unsigned(value, "value").map_err(|error| E::custom(error.to_string()))
    }
}

struct DecI64Visitor;

impl Visitor<'_> for DecI64Visitor {
    type Value = i64;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("canonical signed 64-bit decimal string")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<i64, E> {
        parse_signed(value, "value").map_err(|error| E::custom(error.to_string()))
    }
}

fn de_u64_str<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    deserializer.deserialize_str(DecU64Visitor)
}

fn de_u32_str<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    deserializer.deserialize_str(DecU32Visitor)
}

fn de_i64_str<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    deserializer.deserialize_str(DecI64Visitor)
}

macro_rules! decimal_id {
    ($vis:vis $name:ident, $parse:ident, $inner:ty, $emit:ident, $de:ident, $doc:expr) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        $vis struct $name(pub(crate) $inner);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", itoa::Buffer::new().format(self.0))
            }
        }

        impl FromStr for $name {
            type Err = ContractError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                $parse(s, "id").map(Self)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                $emit(self.0, serializer)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                $de(deserializer).map(Self)
            }
        }
    };
}

decimal_id!(
    pub(crate) SteamId,
    parse_unsigned,
    u64,
    emit_u64,
    de_u64_str,
    "Steam identifier, serialized as a canonical decimal string."
);
decimal_id!(
    pub(crate) ItemUid,
    parse_unsigned,
    u64,
    emit_u64,
    de_u64_str,
    "Item unique identifier, serialized as a canonical decimal string."
);
decimal_id!(
    pub(crate) U32Str,
    parse_u32,
    u32,
    emit_u32,
    de_u32_str,
    "Generic unsigned 32-bit identifier, serialized as a canonical decimal string."
);
decimal_id!(
    pub(crate) U64Str,
    parse_unsigned,
    u64,
    emit_u64,
    de_u64_str,
    "Generic unsigned 64-bit identifier, serialized as a canonical decimal string."
);
decimal_id!(
    pub(crate) I64Str,
    parse_signed,
    i64,
    emit_i64,
    de_i64_str,
    "Generic signed 64-bit identifier, serialized as a canonical decimal string."
);

/// Lifetime key combining a network ID and a generation.
///
/// [`Ord`] compares the canonical ASCII text, so `"102547:0"` sorts before
/// `"10254:0"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntityKey {
    network: u64,
    generation: u64,
}

impl EntityKey {
    /// Build a key, rejecting a zero network ID or an oversized generation.
    ///
    /// # Errors
    ///
    /// Returns [`ContractError`] when `network` is zero or `generation` exceeds the safe-integer bound.
    pub fn new(network: u64, generation: u64) -> Result<Self, ContractError> {
        if network == 0 {
            return Err(ContractError::syntax("entity", "invalid lifetime key"));
        }
        if generation > MAX_SAFE_INTEGER {
            return Err(ContractError::range("entity", "generation out of range"));
        }
        Ok(Self {
            network,
            generation,
        })
    }

    /// Network identifier; never zero.
    #[must_use]
    pub fn network(self) -> u64 {
        self.network
    }

    /// Generation; 0 through the safe-integer bound (9,007,199,254,740,991).
    #[must_use]
    pub fn generation(self) -> u64 {
        self.generation
    }

    /// Encode `network:generation` ASCII into `buf`, returning the written text.
    pub(crate) fn encode_ascii<'a>(&self, buf: &'a mut [u8; ENTITY_KEY_ASCII_BYTES]) -> &'a str {
        let mut network_buf = itoa::Buffer::new();
        let mut generation_buf = itoa::Buffer::new();
        let network = network_buf.format(self.network);
        let generation = generation_buf.format(self.generation);
        let length = network.len() + 1 + generation.len();
        buf[..network.len()].copy_from_slice(network.as_bytes());
        buf[network.len()] = b':';
        buf[network.len() + 1..length].copy_from_slice(generation.as_bytes());
        core::str::from_utf8(&buf[..length]).expect("itoa digits and colon are ASCII")
    }
}

impl Ord for EntityKey {
    fn cmp(&self, other: &Self) -> Ordering {
        let mut own = [0u8; ENTITY_KEY_ASCII_BYTES];
        let mut peer = [0u8; ENTITY_KEY_ASCII_BYTES];
        self.encode_ascii(&mut own)
            .cmp(other.encode_ascii(&mut peer))
    }
}

impl PartialOrd for EntityKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for EntityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut buf = [0u8; ENTITY_KEY_ASCII_BYTES];
        write!(f, "{}", self.encode_ascii(&mut buf))
    }
}

impl FromStr for EntityKey {
    type Err = ContractError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (network_text, generation_text) = s
            .split_once(':')
            .ok_or_else(|| ContractError::syntax("entity", "expected networkId:generation"))?;
        let network = parse_unsigned(network_text, "entity")?;
        let generation = parse_unsigned(generation_text, "entity")?;
        Self::new(network, generation)
    }
}

impl Serialize for EntityKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut buf = [0u8; ENTITY_KEY_ASCII_BYTES];
        serializer.serialize_str(self.encode_ascii(&mut buf))
    }
}

impl<'de> Deserialize<'de> for EntityKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KeyVisitor;

        impl Visitor<'_> for KeyVisitor {
            type Value = EntityKey;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("lifetime key networkId:generation")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<EntityKey, E> {
                value.parse::<EntityKey>().map_err(de::Error::custom)
            }
        }

        deserializer.deserialize_str(KeyVisitor)
    }
}

/// A field that must be present but may be JSON null.
///
/// Plain `Option<T>` silently accepts an absent field, which would hide a
/// contract violation. `Req<T>` fails deserialization when the key is missing
/// while still accepting an explicit null as `Req(None)`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Req<T>(pub(crate) Option<T>);

impl<T> Req<T> {
    /// Explicit null.
    pub(crate) fn null() -> Self {
        Self(None)
    }
}

impl<T: Serialize> Serialize for Req<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

/// Requests the value through `deserialize_newtype_struct`. Serde's missing-field
/// stand-in rejects that call, so an absent key fails, while a present key
/// reaches `Option<T>` unchanged and accepts null.
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Req<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ReqVisitor<T>(core::marker::PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for ReqVisitor<T> {
            type Value = Req<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a value or null")
            }

            fn visit_newtype_struct<D: Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Self::Value, D::Error> {
                Option::<T>::deserialize(deserializer).map(Req)
            }
        }

        deserializer.deserialize_newtype_struct("Req", ReqVisitor(core::marker::PhantomData))
    }
}

/// Finite float32 value; rejects non-finite numbers at the boundary.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct F32(f32);

impl F32 {
    /// Additive identity for array initializers.
    pub(crate) const ZERO: Self = Self(0.0);

    /// Build a finite value, rejecting non-finite inputs.
    #[must_use]
    pub(crate) fn new(value: f32) -> Option<Self> {
        if value.is_finite() {
            Some(Self(value))
        } else {
            None
        }
    }

    /// Numeric value.
    #[cfg(test)]
    pub(crate) fn get(self) -> f32 {
        self.0
    }

    /// Little-endian bytes of the value.
    pub(crate) fn to_le_bytes(self) -> [u8; 4] {
        self.0.to_le_bytes()
    }
}

impl Default for F32 {
    fn default() -> Self {
        Self::ZERO
    }
}

impl Serialize for F32 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f32(self.0)
    }
}

impl<'de> Deserialize<'de> for F32 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FiniteVisitor;

        impl Visitor<'_> for FiniteVisitor {
            type Value = f32;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("finite float32-range number")
            }

            #[expect(
                clippy::cast_precision_loss,
                reason = "i64 values stay below the f32 range bound; rounding is the defined conversion"
            )]
            fn visit_i64<E: de::Error>(self, value: i64) -> Result<f32, E> {
                Ok(value as f32)
            }

            #[expect(
                clippy::cast_precision_loss,
                reason = "u64 values stay below the f32 range bound; rounding is the defined conversion"
            )]
            fn visit_u64<E: de::Error>(self, value: u64) -> Result<f32, E> {
                Ok(value as f32)
            }

            #[expect(
                clippy::cast_possible_truncation,
                reason = "the check accepts only values that round to a finite f32; rounding is the defined conversion"
            )]
            fn visit_f64<E: de::Error>(self, value: f64) -> Result<f32, E> {
                if !fits_f32(value) {
                    return Err(E::custom("expected finite float32-range number"));
                }
                Ok(value as f32)
            }
        }

        deserializer.deserialize_any(FiniteVisitor).map(Self)
    }
}

/// Finite float64 value that rounds to a finite float32.
///
/// Used for raw demo float64 values and for terrain metadata vectors; both must
/// fit the float32 range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct F64InF32Range(f64);

impl F64InF32Range {
    /// Additive identity for array initializers.
    pub(crate) const ZERO: Self = Self(0.0);

    /// Build a finite value that rounds to a finite float32, rejecting other inputs.
    #[must_use]
    pub(crate) fn new(value: f64) -> Option<Self> {
        fits_f32(value).then_some(Self(value))
    }

    /// Numeric value.
    #[cfg(test)]
    pub(crate) fn get(self) -> f64 {
        self.0
    }
}

impl Default for F64InF32Range {
    fn default() -> Self {
        Self::ZERO
    }
}

impl Serialize for F64InF32Range {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.0)
    }
}

impl<'de> Deserialize<'de> for F64InF32Range {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FiniteVisitor;

        impl Visitor<'_> for FiniteVisitor {
            type Value = f64;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("finite float32-range number")
            }

            #[expect(
                clippy::cast_precision_loss,
                reason = "F64InF32Range accepts finite f32-range values; JSON integers inside the f32 range convert without overflow"
            )]
            fn visit_i64<E: de::Error>(self, value: i64) -> Result<f64, E> {
                Ok(value as f64)
            }

            #[expect(
                clippy::cast_precision_loss,
                reason = "F64InF32Range accepts finite f32-range values; JSON integers inside the f32 range convert without overflow"
            )]
            fn visit_u64<E: de::Error>(self, value: u64) -> Result<f64, E> {
                Ok(value as f64)
            }

            fn visit_f64<E: de::Error>(self, value: f64) -> Result<f64, E> {
                if !fits_f32(value) {
                    return Err(E::custom("expected finite float32-range number"));
                }
                Ok(value)
            }
        }

        deserializer.deserialize_any(FiniteVisitor).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_key_ordering_and_display() {
        let first: EntityKey = "9007199254740993:0".parse().expect("parses");
        let second: EntityKey = "9007199254740993:1".parse().expect("parses");
        assert_eq!(first.to_string(), "9007199254740993:0");
        assert_eq!(first.cmp(&second), Ordering::Less);
        assert_eq!(second.cmp(&first), Ordering::Greater);
        assert_eq!(first.cmp(&first), Ordering::Equal);
    }

    #[test]
    fn u32_str_accepts_only_the_32_bit_range() {
        let max: U32Str = serde_json::from_str("\"4294967295\"").expect("max u32");
        assert_eq!(max.0, u32::MAX);
        assert_eq!(
            serde_json::to_string(&max).expect("serializes"),
            "\"4294967295\""
        );
        for (bad, rule) in [
            ("\"4294967296\"", "32-bit identifier out of range"),
            ("\"01\"", "expected canonical decimal string"),
            ("\"\"", "expected canonical decimal string"),
            ("\"-1\"", "expected canonical decimal string"),
        ] {
            let error = serde_json::from_str::<U32Str>(bad).expect_err("rejected");
            assert!(error.to_string().contains(rule), "{bad}: {error}");
        }
    }

    #[test]
    fn entity_key_ascii_ordering_prefix_colon() {
        let longer = EntityKey::new(102_547, 0).expect("parses");
        let prefix = EntityKey::new(10_254, 0).expect("parses");
        assert_eq!(longer.cmp(&prefix), Ordering::Less);
        assert_eq!(prefix.cmp(&longer), Ordering::Greater);
    }

    #[derive(Debug, Deserialize)]
    struct ReqHolder {
        value: Req<u32>,
    }

    #[test]
    fn req_rejects_an_absent_key_in_text_and_value_input() {
        let text = serde_json::from_str::<ReqHolder>("{}").expect_err("absent key");
        assert!(text.to_string().contains("missing field `value`"), "{text}");
        let value = serde_json::from_value::<ReqHolder>(serde_json::json!({}))
            .expect_err("absent key in value");
        assert!(
            value.to_string().contains("missing field `value`"),
            "{value}"
        );
    }

    #[test]
    fn req_accepts_present_null_and_present_value() {
        let null: ReqHolder = serde_json::from_str(r#"{"value": null}"#).expect("null");
        assert_eq!(null.value, Req(None));
        let value: ReqHolder = serde_json::from_str(r#"{"value": 7}"#).expect("value");
        assert_eq!(value.value, Req(Some(7)));
    }

    #[test]
    fn entity_key_rejects_zero_network_and_oversized_generation() {
        assert!(EntityKey::new(0, 0).is_err());
        assert!(EntityKey::new(1, MAX_SAFE_INTEGER + 1).is_err());
        let key = EntityKey::new(7, 3).expect("valid key");
        assert_eq!((key.network(), key.generation()), (7, 3));
    }

    #[test]
    fn f32_constructor_rejects_non_finite() {
        assert!(F32::new(f32::INFINITY).is_none());
        assert!(F32::new(f32::NAN).is_none());
        let value = F32::new(1.5).expect("1.5 is finite");
        assert_eq!(value.get(), 1.5);
    }

    #[test]
    fn f64r_constructor_rejects_out_of_range() {
        assert!(F64InF32Range::new(f64::INFINITY).is_none());
        assert!(F64InF32Range::new(1e39).is_none());
        assert!(F64InF32Range::new(3.402_823_5e38).is_some());
        let value = F64InF32Range::new(1.5).expect("1.5 is in range");
        assert_eq!(
            serde_json::to_value(value).expect("serializes"),
            serde_json::json!(1.5)
        );
    }

    #[test]
    fn f32_max_round_trips_through_json() {
        let value = F32::new(f32::MAX).expect("max is finite");
        let text = serde_json::to_string(&value).expect("serializes");
        let back: F32 = serde_json::from_str(&text).expect("rounds to a finite float32");
        assert_eq!(back, value);
    }

    #[test]
    fn float_boundaries_reject_at_deserialize() {
        let error =
            serde_json::from_value::<F32>(serde_json::json!(1e39)).expect_err("rejects 1e39");
        assert!(
            error
                .to_string()
                .contains("expected finite float32-range number")
        );
        let error = serde_json::from_value::<F64InF32Range>(serde_json::json!(1e300))
            .expect_err("rejects 1e300");
        assert!(
            error
                .to_string()
                .contains("expected finite float32-range number")
        );
    }
}
