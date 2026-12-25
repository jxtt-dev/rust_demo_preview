//! Bounded typed JSON reading: strict limits in one deserializer pass.
//!
//! [`from_slice_typed`] builds the typed value and checks the record byte
//! limit, container depth, collection size, and duplicate-key rule at the same
//! time. The access wrappers pass every value to the typed visitor, so one scan
//! replaces the separate scan and decode.

use core::fmt;
use std::borrow::Cow;
use std::cell::RefCell;

use rustc_hash::FxHashSet;
use serde::de::{
    self, DeserializeOwned, DeserializeSeed, EnumAccess, MapAccess, SeqAccess, VariantAccess,
    Visitor,
};
use serde::forward_to_deserialize_any;

use super::json::JsonKind;
use crate::contract::ContractError;
use crate::limits::{MAX_COLLECTION, MAX_DEPTH};

/// Failure from [`from_slice_typed`].
#[derive(Debug)]
pub(crate) enum JsonReadError {
    /// A strict JSON limit was violated.
    Contract(ContractError),
    /// The bytes are not valid JSON for the requested type.
    Syntax(serde_json::Error),
}

/// Limits and the first violation found during one typed read.
struct Bounds<'a> {
    /// Dotted path of the entry for contract errors.
    path: &'a str,
    /// First limit violation, if any.
    violation: &'a RefCell<Option<ContractError>>,
}

impl Bounds<'_> {
    /// Reject a container deeper than [`MAX_DEPTH`].
    fn depth<E: de::Error>(&self, depth: usize) -> Result<(), E> {
        if depth <= MAX_DEPTH {
            return Ok(());
        }
        self.record(ContractError::limit(
            self.path,
            "JSON container depth",
            MAX_DEPTH as u64,
        ));
        Err(E::custom(format!(
            "JSON container depth exceeds the limit of {MAX_DEPTH}"
        )))
    }

    /// Reject one collection member past [`MAX_COLLECTION`].
    fn members<E: de::Error>(&self) -> E {
        self.record(ContractError::limit(
            self.path,
            "collection members",
            MAX_COLLECTION as u64,
        ));
        E::custom(format!(
            "collection members exceeds the limit of {MAX_COLLECTION}"
        ))
    }

    /// Reject a repeated object key.
    fn duplicate<E: de::Error>(&self, key: &str) -> E {
        let message = format!("duplicate JSON key '{key}'");
        self.record(ContractError::json(self.path, message.clone()));
        E::custom(message)
    }

    /// Keep the first violation; the caller always returns it as an error.
    fn record(&self, error: ContractError) {
        let mut slot = self.violation.borrow_mut();
        if slot.is_none() {
            *slot = Some(error);
        }
    }
}

/// Byte-order mark prefix rejected by the strict reader.
const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// Deserialize `T` and enforce the strict JSON limits in one pass.
///
/// `kind` selects the byte limit and `path` names the entry in contract
/// errors. A limit violation returns [`JsonReadError::Contract`]; invalid JSON
/// or a value that does not match `T` returns [`JsonReadError::Syntax`].
///
/// # Errors
///
/// Returns [`JsonReadError`] when a limit is exceeded, the bytes are not valid
/// JSON, trailing bytes follow the value, or the value does not match `T`.
pub(crate) fn from_slice_typed<T: DeserializeOwned>(
    raw: &[u8],
    kind: JsonKind,
    path: &str,
) -> Result<T, JsonReadError> {
    let limit = kind.limit();
    if raw.len() > limit {
        return Err(JsonReadError::Contract(ContractError::limit(
            path,
            "compact JSON",
            limit as u64,
        )));
    }
    if raw.starts_with(&BOM) {
        return Err(JsonReadError::Contract(ContractError::syntax(
            path,
            "byte-order mark is forbidden",
        )));
    }
    let violation = RefCell::new(None);
    let bounds = Bounds {
        path,
        violation: &violation,
    };
    let mut deserializer = serde_json::Deserializer::from_slice(raw);
    let value = T::deserialize(CheckedDeserializer {
        inner: &mut deserializer,
        depth: 1,
        bounds: &bounds,
    });
    let result = match value {
        Ok(value) => match deserializer.end() {
            Ok(()) => Ok(value),
            Err(source) => Err(JsonReadError::Syntax(source)),
        },
        Err(source) => Err(JsonReadError::Syntax(source)),
    };
    match violation.into_inner() {
        Some(error) => Err(JsonReadError::Contract(error)),
        None => result,
    }
}

/// Deserializer that passes each value to a bounded visitor.
struct CheckedDeserializer<'a, D> {
    inner: D,
    depth: usize,
    bounds: &'a Bounds<'a>,
}

/// Forward one deserializer method with a bounded visitor.
macro_rules! forward_deserializer {
    ($($method:ident),* $(,)?) => {
        $(
            fn $method<V>(self, visitor: V) -> Result<V::Value, Self::Error>
            where
                V: Visitor<'de>,
            {
                let depth = self.depth;
                self.inner.$method(CheckedVisitor {
                    inner: visitor,
                    depth,
                    bounds: self.bounds,
                })
            }
        )*
    };
}

impl<'de, D: de::Deserializer<'de>> de::Deserializer<'de> for CheckedDeserializer<'_, D> {
    type Error = D::Error;

    forward_deserializer!(
        deserialize_any,
        deserialize_bool,
        deserialize_i8,
        deserialize_i16,
        deserialize_i32,
        deserialize_i64,
        deserialize_i128,
        deserialize_u8,
        deserialize_u16,
        deserialize_u32,
        deserialize_u64,
        deserialize_u128,
        deserialize_f32,
        deserialize_f64,
        deserialize_char,
        deserialize_str,
        deserialize_string,
        deserialize_bytes,
        deserialize_byte_buf,
        deserialize_option,
        deserialize_unit,
        deserialize_seq,
        deserialize_map,
        deserialize_identifier,
        deserialize_ignored_any,
    );

    fn deserialize_unit_struct<V>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        let depth = self.depth;
        self.inner.deserialize_unit_struct(
            name,
            CheckedVisitor {
                inner: visitor,
                depth,
                bounds: self.bounds,
            },
        )
    }

    fn deserialize_newtype_struct<V>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        let depth = self.depth;
        self.inner.deserialize_newtype_struct(
            name,
            CheckedVisitor {
                inner: visitor,
                depth,
                bounds: self.bounds,
            },
        )
    }

    fn deserialize_tuple<V>(self, len: usize, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        let depth = self.depth;
        self.inner.deserialize_tuple(
            len,
            CheckedVisitor {
                inner: visitor,
                depth,
                bounds: self.bounds,
            },
        )
    }

    fn deserialize_tuple_struct<V>(
        self,
        name: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        let depth = self.depth;
        self.inner.deserialize_tuple_struct(
            name,
            len,
            CheckedVisitor {
                inner: visitor,
                depth,
                bounds: self.bounds,
            },
        )
    }

    fn deserialize_struct<V>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        let depth = self.depth;
        self.inner.deserialize_struct(
            name,
            fields,
            CheckedVisitor {
                inner: visitor,
                depth,
                bounds: self.bounds,
            },
        )
    }

    fn deserialize_enum<V>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        let depth = self.depth;
        self.inner.deserialize_enum(
            name,
            variants,
            CheckedVisitor {
                inner: visitor,
                depth,
                bounds: self.bounds,
            },
        )
    }
}

/// Visitor that forwards to the typed visitor and wraps container access.
struct CheckedVisitor<'a, V> {
    inner: V,
    depth: usize,
    bounds: &'a Bounds<'a>,
}

/// Forward one scalar visitor method unchanged.
macro_rules! forward_visitor {
    ($($method:ident($ty:ty)),* $(,)?) => {
        $(
            fn $method<E: de::Error>(self, value: $ty) -> Result<Self::Value, E> {
                self.inner.$method(value)
            }
        )*
    };
}

impl<'de, V: Visitor<'de>> Visitor<'de> for CheckedVisitor<'_, V> {
    type Value = V::Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.expecting(formatter)
    }

    forward_visitor!(
        visit_bool(bool),
        visit_i8(i8),
        visit_i16(i16),
        visit_i32(i32),
        visit_i64(i64),
        visit_i128(i128),
        visit_u8(u8),
        visit_u16(u16),
        visit_u32(u32),
        visit_u64(u64),
        visit_u128(u128),
        visit_f32(f32),
        visit_f64(f64),
        visit_char(char),
        visit_str(&str),
        visit_borrowed_str(&'de str),
        visit_string(String),
        visit_bytes(&[u8]),
        visit_borrowed_bytes(&'de [u8]),
        visit_byte_buf(Vec<u8>),
    );

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        self.inner.visit_none()
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        self.inner.visit_unit()
    }

    fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        let depth = self.depth;
        self.inner.visit_some(CheckedDeserializer {
            inner: deserializer,
            depth,
            bounds: self.bounds,
        })
    }

    fn visit_newtype_struct<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        let depth = self.depth;
        self.inner.visit_newtype_struct(CheckedDeserializer {
            inner: deserializer,
            depth,
            bounds: self.bounds,
        })
    }

    fn visit_seq<A>(self, seq: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        self.bounds.depth::<A::Error>(self.depth)?;
        let depth = self.depth;
        self.inner.visit_seq(CheckedSeqAccess {
            inner: seq,
            depth,
            bounds: self.bounds,
            members: 0,
        })
    }

    fn visit_map<A>(self, map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        self.bounds.depth::<A::Error>(self.depth)?;
        let depth = self.depth;
        self.inner.visit_map(CheckedMapAccess {
            inner: map,
            depth,
            bounds: self.bounds,
            seen: SeenKeys::default(),
            members: 0,
        })
    }

    fn visit_enum<A>(self, data: A) -> Result<Self::Value, A::Error>
    where
        A: EnumAccess<'de>,
    {
        let depth = self.depth + 1;
        self.inner.visit_enum(CheckedEnumAccess {
            inner: data,
            depth,
            bounds: self.bounds,
        })
    }
}

/// Sequence access that counts members and bounds each element.
struct CheckedSeqAccess<'a, A> {
    inner: A,
    depth: usize,
    bounds: &'a Bounds<'a>,
    members: usize,
}

impl<'de, A: SeqAccess<'de>> SeqAccess<'de> for CheckedSeqAccess<'_, A> {
    type Error = A::Error;

    fn next_element_seed<T>(&mut self, seed: T) -> Result<Option<T::Value>, Self::Error>
    where
        T: DeserializeSeed<'de>,
    {
        let depth = self.depth + 1;
        let value = self.inner.next_element_seed(CheckedSeed {
            inner: seed,
            depth,
            bounds: self.bounds,
        })?;
        if value.is_some() {
            self.members += 1;
            if self.members > MAX_COLLECTION {
                return Err(self.bounds.members());
            }
        }
        Ok(value)
    }

    fn size_hint(&self) -> Option<usize> {
        self.inner.size_hint()
    }
}

/// Largest number of object keys that [`SeenKeys`] compares one by one.
const LINEAR_KEYS: usize = 32;

/// Object keys seen so far in one JSON object.
///
/// The records have few keys per object, so a short list is faster than a hash
/// set, and a key without escapes borrows its text from the input. A wide object
/// moves its keys into the set.
#[derive(Default)]
struct SeenKeys<'de> {
    few: Vec<Cow<'de, str>>,
    many: FxHashSet<Cow<'de, str>>,
}

impl<'de> SeenKeys<'de> {
    /// Record `key`; returns `false` when the object already has it.
    fn insert(&mut self, key: Cow<'de, str>) -> bool {
        if !self.many.is_empty() {
            return self.many.insert(key);
        }
        if self.few.contains(&key) {
            return false;
        }
        self.few.push(key);
        if self.few.len() > LINEAR_KEYS {
            self.many.extend(self.few.drain(..));
        }
        true
    }
}

/// Map access that counts members, rejects repeated keys, and bounds values.
struct CheckedMapAccess<'a, 'de, A> {
    inner: A,
    depth: usize,
    bounds: &'a Bounds<'a>,
    seen: SeenKeys<'de>,
    members: usize,
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for CheckedMapAccess<'_, 'de, A> {
    type Error = A::Error;

    fn next_key_seed<K>(&mut self, seed: K) -> Result<Option<K::Value>, Self::Error>
    where
        K: DeserializeSeed<'de>,
    {
        let key = self.inner.next_key_seed(SeenKeySeed {
            inner: seed,
            seen: &mut self.seen,
            bounds: self.bounds,
        })?;
        if key.is_some() {
            self.members += 1;
            if self.members > MAX_COLLECTION {
                return Err(self.bounds.members());
            }
        }
        Ok(key)
    }

    fn next_value_seed<V>(&mut self, seed: V) -> Result<V::Value, Self::Error>
    where
        V: DeserializeSeed<'de>,
    {
        let depth = self.depth + 1;
        self.inner.next_value_seed(CheckedSeed {
            inner: seed,
            depth,
            bounds: self.bounds,
        })
    }

    fn size_hint(&self) -> Option<usize> {
        self.inner.size_hint()
    }
}

/// Element seed that bounds the value it deserializes.
struct CheckedSeed<'a, S> {
    inner: S,
    depth: usize,
    bounds: &'a Bounds<'a>,
}

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for CheckedSeed<'_, S> {
    type Value = S::Value;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        self.inner.deserialize(CheckedDeserializer {
            inner: deserializer,
            depth: self.depth,
            bounds: self.bounds,
        })
    }
}

/// Key seed that records the key text for duplicate detection.
struct SeenKeySeed<'a, 'de, S> {
    inner: S,
    seen: &'a mut SeenKeys<'de>,
    bounds: &'a Bounds<'a>,
}

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for SeenKeySeed<'_, 'de, S> {
    type Value = S::Value;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        self.inner.deserialize(SeenKeyDeserializer {
            inner: deserializer,
            seen: self.seen,
            bounds: self.bounds,
        })
    }
}

/// Deserializer that records the object key text.
struct SeenKeyDeserializer<'a, 'de, D> {
    inner: D,
    seen: &'a mut SeenKeys<'de>,
    bounds: &'a Bounds<'a>,
}

impl<'de, D: de::Deserializer<'de>> de::Deserializer<'de> for SeenKeyDeserializer<'_, 'de, D> {
    type Error = D::Error;

    fn deserialize_any<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        self.inner.deserialize_any(SeenKeyVisitor {
            inner: visitor,
            seen: self.seen,
            bounds: self.bounds,
        })
    }

    fn deserialize_str<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        self.inner.deserialize_str(SeenKeyVisitor {
            inner: visitor,
            seen: self.seen,
            bounds: self.bounds,
        })
    }

    fn deserialize_string<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        self.inner.deserialize_string(SeenKeyVisitor {
            inner: visitor,
            seen: self.seen,
            bounds: self.bounds,
        })
    }

    fn deserialize_identifier<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        self.inner.deserialize_identifier(SeenKeyVisitor {
            inner: visitor,
            seen: self.seen,
            bounds: self.bounds,
        })
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct enum
        ignored_any
    }
}

/// Visitor that records one key and rejects a repeat.
struct SeenKeyVisitor<'a, 'de, V> {
    inner: V,
    seen: &'a mut SeenKeys<'de>,
    bounds: &'a Bounds<'a>,
}

impl<'de, V: Visitor<'de>> Visitor<'de> for SeenKeyVisitor<'_, 'de, V> {
    type Value = V::Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.expecting(formatter)
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        if !self.seen.insert(Cow::Owned(value.to_owned())) {
            return Err(self.bounds.duplicate(value));
        }
        self.inner.visit_str(value)
    }

    fn visit_borrowed_str<E: de::Error>(self, value: &'de str) -> Result<Self::Value, E> {
        if !self.seen.insert(Cow::Borrowed(value)) {
            return Err(self.bounds.duplicate(value));
        }
        self.inner.visit_borrowed_str(value)
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
        if !self.seen.insert(Cow::Owned(value.clone())) {
            return Err(self.bounds.duplicate(&value));
        }
        self.inner.visit_string(value)
    }
}

/// Enum access that bounds the variant value.
struct CheckedEnumAccess<'a, A> {
    inner: A,
    depth: usize,
    bounds: &'a Bounds<'a>,
}

impl<'a, 'de, A: EnumAccess<'de>> EnumAccess<'de> for CheckedEnumAccess<'a, A> {
    type Error = A::Error;
    type Variant = CheckedVariantAccess<'a, A::Variant>;

    fn variant_seed<V>(self, seed: V) -> Result<(V::Value, Self::Variant), Self::Error>
    where
        V: DeserializeSeed<'de>,
    {
        let depth = self.depth;
        let (value, variant) = self.inner.variant_seed(CheckedSeed {
            inner: seed,
            depth,
            bounds: self.bounds,
        })?;
        Ok((
            value,
            CheckedVariantAccess {
                inner: variant,
                depth,
                bounds: self.bounds,
            },
        ))
    }
}

/// Variant access that bounds the variant content.
struct CheckedVariantAccess<'a, A> {
    inner: A,
    depth: usize,
    bounds: &'a Bounds<'a>,
}

impl<'de, A: VariantAccess<'de>> VariantAccess<'de> for CheckedVariantAccess<'_, A> {
    type Error = A::Error;

    fn unit_variant(self) -> Result<(), Self::Error> {
        self.inner.unit_variant()
    }

    fn newtype_variant_seed<T>(self, seed: T) -> Result<T::Value, Self::Error>
    where
        T: DeserializeSeed<'de>,
    {
        self.inner.newtype_variant_seed(CheckedSeed {
            inner: seed,
            depth: self.depth,
            bounds: self.bounds,
        })
    }

    fn tuple_variant<V>(self, len: usize, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        self.inner.tuple_variant(
            len,
            CheckedVisitor {
                inner: visitor,
                depth: self.depth,
                bounds: self.bounds,
            },
        )
    }

    fn struct_variant<V>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error>
    where
        V: Visitor<'de>,
    {
        self.inner.struct_variant(
            fields,
            CheckedVisitor {
                inner: visitor,
                depth: self.depth,
                bounds: self.bounds,
            },
        )
    }
}
