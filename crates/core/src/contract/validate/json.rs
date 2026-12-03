//! Strict JSON scanning oracle and per-kind JSON byte limits: duplicate keys,
//! container depth, collection size, and byte size.

#[cfg(test)]
use core::fmt;

#[cfg(test)]
use serde::de::{self, MapAccess, SeqAccess, Visitor};
#[cfg(test)]
use serde::{Deserialize, Deserializer};

#[cfg(test)]
use crate::contract::ContractError;
#[cfg(test)]
use crate::limits::{MAX_COLLECTION, MAX_DEPTH, MAX_STRING_BYTES};
use crate::limits::{MAX_MANIFEST_BYTES, MAX_PLAYER_CATALOG_BYTES, MAX_RECORD_BYTES};

/// Kind of JSON entry under check; each kind has its own byte limit.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum JsonKind {
    /// `manifest.json`.
    Manifest,
    /// One JSONL record.
    Record,
    /// The whole `aux/players.json` document.
    PlayerCatalog,
}

impl JsonKind {
    pub(super) fn limit(self) -> usize {
        match self {
            Self::Manifest => MAX_MANIFEST_BYTES,
            Self::Record => MAX_RECORD_BYTES,
            Self::PlayerCatalog => MAX_PLAYER_CATALOG_BYTES,
        }
    }
}

/// Marker value for the bounded scan; the scan keeps only object keys for
/// duplicate detection.
#[cfg(test)]
struct Bounded;

#[cfg(test)]
impl<'de> Deserialize<'de> for Bounded {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_any(BoundedVisitor { depth: 1 })
            .map(|()| Self)
    }
}

/// Streaming visitor that rejects a repeated key, a deep container, or a wide collection.
#[cfg(test)]
struct BoundedVisitor {
    /// Container nesting depth of the value under visit; the root container is 1.
    depth: usize,
}

#[cfg(test)]
impl BoundedVisitor {
    fn check_depth<E: de::Error>(&self) -> Result<(), E> {
        if self.depth > MAX_DEPTH {
            return Err(de::Error::custom(format!(
                "JSON container depth exceeds the limit of {MAX_DEPTH}"
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
impl<'de> Visitor<'de> for BoundedVisitor {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value without duplicate object keys")
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<(), E> {
        Ok(())
    }

    fn visit_string<E: de::Error>(self, _: String) -> Result<(), E> {
        Ok(())
    }

    fn visit_none<E: de::Error>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_unit<E: de::Error>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        self.check_depth::<A::Error>()?;
        let depth = self.depth;
        let mut members = 0_usize;
        loop {
            match seq.next_element_seed(BoundedSeed { depth: depth + 1 })? {
                Some(()) => members += 1,
                None => break,
            }
            if members > MAX_COLLECTION {
                return Err(de::Error::custom(format!(
                    "collection members exceeds the limit of {MAX_COLLECTION}"
                )));
            }
        }
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        self.check_depth::<A::Error>()?;
        let depth = self.depth;
        let mut members = 0_usize;
        let mut seen = rustc_hash::FxHashSet::default();
        while let Some(key) = map.next_key::<String>()? {
            if seen.contains(&key) {
                return Err(de::Error::custom(format!("duplicate JSON key '{key}'")));
            }
            seen.insert(key);
            map.next_value_seed(BoundedSeed { depth: depth + 1 })?;
            members += 1;
            if members > MAX_COLLECTION {
                return Err(de::Error::custom(format!(
                    "collection members exceeds the limit of {MAX_COLLECTION}"
                )));
            }
        }
        Ok(())
    }
}

/// Describes one child value at a fixed container depth.
#[cfg(test)]
struct BoundedSeed {
    depth: usize,
}

#[cfg(test)]
impl<'de> de::DeserializeSeed<'de> for BoundedSeed {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(BoundedVisitor { depth: self.depth })
    }
}

/// Check strict bounded JSON limits without keeping the decoded value.
///
/// Rejects oversized input, a UTF-8 BOM, trailing content, duplicate object
/// keys, container depth over 32, and collections over 100,000 members. The
/// `kind` selects the byte limit and `path` names the entry in errors.
///
/// This scanner is the shared oracle for the boundary fixtures. Production
/// readers use `from_slice_typed`, which applies the same limits while it
/// builds the typed value.
///
/// # Errors
///
/// Returns [`ContractError`] when the input exceeds size, depth, or member limits.
#[cfg(test)]
pub(crate) fn check_json_limits(
    raw: &[u8],
    kind: JsonKind,
    path: &str,
) -> Result<(), ContractError> {
    check_json_limits_with_limit(raw, kind.limit(), path)
}

/// Check strict bounded JSON limits against an explicit byte limit.
///
/// The boundary tests use this form with a small limit.
#[cfg(test)]
pub(super) fn check_json_limits_with_limit(
    raw: &[u8],
    limit: usize,
    path: &str,
) -> Result<(), ContractError> {
    if raw.len() > limit {
        return Err(ContractError::limit(path, "compact JSON", limit as u64));
    }
    if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Err(ContractError::syntax(path, "byte-order mark is forbidden"));
    }
    serde_json::from_slice::<Bounded>(raw)
        .map_err(|error| ContractError::json(path, error.to_string()))?;
    Ok(())
}

/// Check every string value against the UTF-8 byte limit.
///
/// Test-only cross-check of the typed field sweeps.
#[cfg(test)]
pub(super) fn sweep_strings(value: &serde_json::Value, path: &str) -> Result<(), ContractError> {
    match value {
        serde_json::Value::String(text) => {
            if text.len() > MAX_STRING_BYTES {
                return Err(ContractError::limit(
                    path,
                    "string size in UTF-8 bytes",
                    MAX_STRING_BYTES as u64,
                ));
            }
            Ok(())
        }
        serde_json::Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                sweep_strings(item, &format!("{path}[{index}]"))?;
            }
            Ok(())
        }
        serde_json::Value::Object(map) => {
            for (key, item) in map {
                sweep_strings(item, &format!("{path}.{key}"))?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
