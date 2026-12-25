//! Embedded prefab, item, and pooled-string catalogs.
//!
//! Each table is pinned to a revision constant checked at load time.
use std::sync::OnceLock;

use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;
use thiserror::Error;

/// Pinned revision of the embedded prefab catalog.
pub const CATALOG_REVISION: &str = "carbon-aa4ff7e893e0-ec76023b1442";
/// Pinned revision of the embedded item catalog.
pub const ITEM_CATALOG_REVISION: &str = "carbon-items-ef6720ef";
/// Pinned revision of the embedded pooled-string catalog.
const POOLED_STRINGS_REVISION: &str = "pooled-rust-2026-10";

pub(crate) const PREFABS_JSON: &str = include_str!("../data/prefabs.json");
const ITEMS_JSON: &str = include_str!("../data/items.json");
const POOLED_STRINGS_JSON: &str = include_str!("../data/pooled_strings.json");

/// Error loading an embedded catalog.
#[derive(Debug, Error)]
pub(crate) enum CatalogError {
    /// Embedded JSON revision does not match the pinned constant.
    #[error("catalog revision mismatch: expected {expected}, found {found}")]
    RevisionMismatch {
        /// Expected pinned revision.
        expected: &'static str,
        /// Revision found in the embedded JSON.
        found: String,
    },
    /// Embedded catalog key is not numeric.
    #[error("catalog key is not numeric: {0}")]
    InvalidKey(String),
    /// Two embedded catalog keys name the same id.
    #[error("catalog key repeats an existing id: {0}")]
    DuplicateKey(String),
    /// Embedded JSON failed to parse.
    #[error("catalog parse failed: {0}")]
    Parse(String),
}

/// Known game item metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    /// Item short name.
    pub(crate) shortname: String,
    /// Human-readable display name.
    pub(crate) display_name: String,
}

#[derive(Debug, Deserialize)]
struct PrefabsFile {
    revision: String,
    // Only the prefab keys are used; the bodies are parsed to confirm they are objects.
    prefabs: FxHashMap<String, serde_json::Map<String, serde_json::Value>>,
}

#[derive(Debug, Deserialize)]
struct ItemEntry {
    #[serde(rename = "short")]
    short: String,
    #[serde(rename = "display")]
    display: String,
}

#[derive(Debug, Deserialize)]
struct ItemsFile {
    revision: String,
    items: FxHashMap<String, ItemEntry>,
}

#[derive(Debug, Deserialize)]
struct PooledStringsFile {
    revision: String,
    strings: FxHashMap<String, String>,
}

static PREFAB_IDS: OnceLock<FxHashSet<u32>> = OnceLock::new();
static ITEMS: OnceLock<FxHashMap<i32, Item>> = OnceLock::new();
static POOLED_STRINGS: OnceLock<FxHashMap<u32, String>> = OnceLock::new();

fn parse_prefabs(json: &str) -> Result<FxHashSet<u32>, CatalogError> {
    let file: PrefabsFile =
        serde_json::from_str(json).map_err(|error| CatalogError::Parse(error.to_string()))?;
    if file.revision != CATALOG_REVISION {
        return Err(CatalogError::RevisionMismatch {
            expected: CATALOG_REVISION,
            found: file.revision,
        });
    }
    let mut ids = FxHashSet::default();
    for key in file.prefabs.into_keys() {
        let id: u32 = key
            .parse()
            .map_err(|_| CatalogError::InvalidKey(key.clone()))?;
        if !ids.insert(id) {
            return Err(CatalogError::DuplicateKey(key));
        }
    }
    Ok(ids)
}

fn parse_items(json: &str) -> Result<FxHashMap<i32, Item>, CatalogError> {
    let file: ItemsFile =
        serde_json::from_str(json).map_err(|error| CatalogError::Parse(error.to_string()))?;
    if file.revision != ITEM_CATALOG_REVISION {
        return Err(CatalogError::RevisionMismatch {
            expected: ITEM_CATALOG_REVISION,
            found: file.revision,
        });
    }
    let mut map = FxHashMap::default();
    for (key, entry) in file.items {
        let id: i32 = key
            .parse()
            .map_err(|_| CatalogError::InvalidKey(key.clone()))?;
        let item = Item {
            shortname: entry.short,
            display_name: entry.display,
        };
        if map.insert(id, item).is_some() {
            return Err(CatalogError::DuplicateKey(key));
        }
    }
    Ok(map)
}

fn parse_pooled_strings(json: &str) -> Result<FxHashMap<u32, String>, CatalogError> {
    let file: PooledStringsFile =
        serde_json::from_str(json).map_err(|error| CatalogError::Parse(error.to_string()))?;
    if file.revision != POOLED_STRINGS_REVISION {
        return Err(CatalogError::RevisionMismatch {
            expected: POOLED_STRINGS_REVISION,
            found: file.revision,
        });
    }
    let mut map = FxHashMap::default();
    for (key, value) in file.strings {
        let id: u32 = key
            .parse()
            .map_err(|_| CatalogError::InvalidKey(key.clone()))?;
        if map.insert(id, value).is_some() {
            return Err(CatalogError::DuplicateKey(key));
        }
    }
    Ok(map)
}

fn prefab_ids() -> &'static FxHashSet<u32> {
    PREFAB_IDS.get_or_init(|| {
        parse_prefabs(PREFABS_JSON)
            .unwrap_or_else(|error| panic!("embedded prefabs.json must load: {error}"))
    })
}

fn item_map() -> &'static FxHashMap<i32, Item> {
    ITEMS.get_or_init(|| {
        parse_items(ITEMS_JSON)
            .unwrap_or_else(|error| panic!("embedded items.json must load: {error}"))
    })
}

fn pooled_string_map() -> &'static FxHashMap<u32, String> {
    POOLED_STRINGS.get_or_init(|| {
        parse_pooled_strings(POOLED_STRINGS_JSON)
            .unwrap_or_else(|error| panic!("embedded pooled_strings.json must load: {error}"))
    })
}

/// Return the raw embedded `prefabs.json` text after the revision check.
#[must_use]
pub fn raw_prefabs_json() -> &'static str {
    // Rejects a stale embedded file before a caller reads the text.
    prefab_ids();
    PREFABS_JSON
}

/// Return whether `prefab_id` is a known prefab.
#[must_use]
pub(crate) fn has_prefab(prefab_id: u32) -> bool {
    prefab_ids().contains(&prefab_id)
}

/// Return known item metadata, or `None` for unknown ids.
#[must_use]
pub(crate) fn item(item_id: i32) -> Option<&'static Item> {
    item_map().get(&item_id)
}

/// Return the known pooled string, or `None` for unknown ids.
#[must_use]
pub(crate) fn pooled_string(pooled_id: u32) -> Option<&'static str> {
    pooled_string_map().get(&pooled_id).map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_catalogs_load() {
        assert!(!prefab_ids().is_empty());
        assert!(!item_map().is_empty());
        assert!(!pooled_string_map().is_empty());
    }

    #[test]
    fn unknown_ids_return_none() {
        assert!(!has_prefab(u32::MAX));
        assert_eq!(item(i32::MAX), None);
        assert_eq!(pooled_string(u32::MAX), None);
    }

    #[test]
    fn parse_rejects_wrong_revision_and_bad_json() {
        for result in [
            parse_prefabs(r#"{"revision":"other","prefabs":{}}"#).map(|_| ()),
            parse_items(r#"{"revision":"other","items":{}}"#).map(|_| ()),
            parse_pooled_strings(r#"{"revision":"other","strings":{}}"#).map(|_| ()),
        ] {
            assert!(
                matches!(result, Err(CatalogError::RevisionMismatch { .. })),
                "got {result:?}"
            );
        }
        assert!(matches!(parse_prefabs("{"), Err(CatalogError::Parse(_))));
        assert!(matches!(parse_items("["), Err(CatalogError::Parse(_))));
        assert!(matches!(
            parse_pooled_strings("null"),
            Err(CatalogError::Parse(_))
        ));
    }

    #[test]
    fn parse_rejects_non_numeric_and_duplicate_keys() {
        let non_numeric = format!(r#"{{"revision":"{CATALOG_REVISION}","prefabs":{{"x":{{}}}}}}"#);
        assert!(matches!(
            parse_prefabs(&non_numeric),
            Err(CatalogError::InvalidKey(key)) if key == "x"
        ));
        let duplicate =
            format!(r#"{{"revision":"{CATALOG_REVISION}","prefabs":{{"1":{{}},"01":{{}}}}}}"#);
        assert!(matches!(
            parse_prefabs(&duplicate),
            Err(CatalogError::DuplicateKey(_))
        ));
        let items = format!(
            r#"{{"revision":"{ITEM_CATALOG_REVISION}","items":{{"-1":{{"short":"a","display":"A"}},"-01":{{"short":"b","display":"B"}}}}}}"#
        );
        assert!(matches!(
            parse_items(&items),
            Err(CatalogError::DuplicateKey(_))
        ));
    }
}
