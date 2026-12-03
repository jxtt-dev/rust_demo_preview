//! Embedded prefab snapshot shared by metadata verification and the viewer
//! asset catalog.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::AssetsError;

/// One prefab record of the pinned snapshot.
#[derive(Debug, Deserialize)]
pub(crate) struct PrefabEntry {
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) path: String,
    #[serde(default)]
    pub(crate) components: Vec<String>,
}

/// Pinned prefab snapshot keyed by prefab id.
#[derive(Debug, Deserialize)]
pub(crate) struct PrefabFile {
    #[serde(default)]
    pub(crate) revision: String,
    #[serde(default)]
    pub(crate) prefabs: BTreeMap<String, PrefabEntry>,
}

pub(crate) fn embedded_prefabs() -> Result<PrefabFile, AssetsError> {
    let file: PrefabFile = serde_json::from_str(demo_parser_core::catalog::raw_prefabs_json())?;
    Ok(file)
}
