//! Completeness and revision check for a downloaded asset directory.
//!
//! The check uses the same schema and validation rules as the catalog writer.
//! It covers the catalog version, both revisions, the source revision, the
//! model entries, and the binding references. The viewer enforces the same
//! rules in `demo_viewer/src/scene/assets.ts`.

use std::fs;
use std::path::Path;

use rayon::prelude::*;

use super::catalog::{Catalog, MAX_CATALOG_BYTES, validate};
use crate::http::sha256_hex;
use crate::pins::{ASSET_COMMIT, ASSET_REVISION, MODEL_LIMIT};
use demo_parser_core::catalog::CATALOG_REVISION;

/// Check that a downloaded asset directory is complete and current.
///
/// Returns `None` when the catalog and every model are present and match the
/// hashes in the catalog. Returns `Some(reason)` when a file is missing,
/// unreadable, or changed.
#[must_use]
pub fn check_assets(assets_dir: &Path) -> Option<String> {
    let catalog_path = assets_dir.join("catalog.json");
    let metadata = match fs::metadata(&catalog_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Some("catalog.json is missing".to_owned());
        }
        Err(error) => return Some(format!("catalog.json cannot be read: {error}")),
    };
    if metadata.len() > MAX_CATALOG_BYTES {
        return Some("catalog.json exceeds its size limit".to_owned());
    }
    let text = match fs::read_to_string(&catalog_path) {
        Ok(text) => text,
        Err(error) => return Some(format!("catalog.json cannot be read: {error}")),
    };
    let catalog: Catalog = match serde_json::from_str(&text) {
        Ok(catalog) => catalog,
        Err(error) => return Some(format!("catalog.json is not valid: {error}")),
    };
    if catalog.revision != ASSET_REVISION
        || catalog.prefab_revision != CATALOG_REVISION
        || catalog.source.revision != ASSET_COMMIT
    {
        return Some("catalog.json is for another asset revision".to_owned());
    }
    if let Err(reason) = validate(&catalog) {
        return Some(reason);
    }
    let models: Vec<_> = catalog.models.values().collect();
    let bad = models
        .par_iter()
        .filter(|model| {
            !check_model_file(
                &assets_dir.join(&model.url),
                Some(model.bytes),
                &model.sha256,
            )
        })
        .count();
    if bad > 0 {
        return Some(format!("{bad} model file(s) are missing or changed"));
    }
    None
}

/// True when `path` holds `bytes` bytes, when known, with the SHA-256 `digest`.
fn check_model_file(path: &Path, bytes: Option<u64>, digest: &str) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if bytes.is_some_and(|bytes| metadata.len() != bytes) || metadata.len() > MODEL_LIMIT {
        return false;
    }
    fs::read(path).is_ok_and(|data| sha256_hex(&data) == digest)
}
