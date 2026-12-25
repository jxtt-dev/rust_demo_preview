//! Catalog of the models that an installed game supplies.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::catalog::{Binding, VisualPrefab, grade_tokens, skin_tokens, visual_prefabs};
use super::embedded_prefabs;
use super::select::{ModelPaths, select_models};
use crate::AssetsError;

const LOCAL_CATALOG_VERSION: u32 = 1;
const PREFAB_EXTENSION: &str = ".prefab";
/// The selection rules name models by the files of the downloaded set.
const MODEL_EXTENSION: &str = ".glb";

/// The same tables as the catalog of the downloaded models, without files.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalCatalog {
    version: u32,
    /// Text that changes with every game update.
    stamp: String,
    grade_tokens: BTreeMap<String, String>,
    skin_tokens: BTreeMap<String, String>,
    /// Model names: prefab paths that end in `.glb`.
    models: Vec<String>,
    bindings: BTreeMap<String, Binding>,
    prefabs: BTreeMap<String, VisualPrefab>,
}

/// Catalog JSON for a game with these lowercase prefab paths.
///
/// Many prefabs have nothing to show: parts that only work, and building blocks
/// whose walls are separate prefabs. `draws` tells them apart, for a list of
/// prefabs at once. The selection then takes the next model by its rules, or leaves
/// the prefab without one.
pub(crate) fn local_catalog<'a>(
    prefabs: impl Iterator<Item = &'a str>,
    stamp: &str,
    draws: impl Fn(&[String]) -> Vec<bool>,
) -> Result<Vec<u8>, AssetsError> {
    let metadata = embedded_prefabs()?;
    let mut paths: BTreeMap<String, String> = prefabs
        .filter_map(|path| path.strip_suffix(PREFAB_EXTENSION))
        .map(|path| format!("{path}{MODEL_EXTENSION}"))
        .map(|path| (path.clone(), path))
        .collect();
    let mut checked = BTreeSet::new();
    let selection = loop {
        let selection = select_models(&metadata, &ModelPaths::new(&paths))?;
        let before = paths.len();
        let new: Vec<&String> = selection
            .selected
            .keys()
            .filter(|model| checked.insert((*model).clone()))
            .collect();
        let prefabs: Vec<String> = new
            .iter()
            .map(|model| {
                let name = &model[..model.len() - MODEL_EXTENSION.len()];
                format!("{name}{PREFAB_EXTENSION}")
            })
            .collect();
        for (model, _) in new
            .into_iter()
            .zip(draws(&prefabs))
            .filter(|(_, draws)| !draws)
        {
            paths.remove(model);
        }
        if paths.len() == before {
            break selection;
        }
    };
    let catalog = LocalCatalog {
        version: LOCAL_CATALOG_VERSION,
        stamp: stamp.to_owned(),
        grade_tokens: grade_tokens(),
        skin_tokens: skin_tokens(),
        models: selection.selected.into_keys().collect(),
        bindings: selection.bindings,
        prefabs: visual_prefabs(&metadata),
    };
    Ok(serde_json::to_vec(&catalog)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_without_walls_of_its_own_uses_a_variant() {
        let prefabs = [
            "assets/prefabs/building core/wall.low/wall.low.frontier.prefab",
            "assets/prefabs/building core/wall.low/wall.low.frontier_variant_a.prefab",
        ];
        let json = local_catalog(prefabs.into_iter(), "7-1", |asked| {
            asked.iter().map(|prefab| prefab != prefabs[0]).collect()
        });
        let catalog: serde_json::Value =
            serde_json::from_slice(&json.expect("catalog")).expect("json");
        assert_eq!(
            catalog["models"],
            serde_json::json!([
                "assets/prefabs/building core/wall.low/wall.low.frontier_variant_a.glb"
            ])
        );
    }

    #[test]
    fn the_catalog_binds_prefabs_of_the_game() {
        let prefabs = [
            "assets/prefabs/deployable/furnace/furnace.prefab",
            "assets/prefabs/building core/wall/wall.stone.full.prefab",
            "assets/prefabs/unrelated.prefab",
        ];
        let json = local_catalog(prefabs.into_iter(), "7-1", |asked| vec![true; asked.len()])
            .expect("catalog");
        let catalog: serde_json::Value = serde_json::from_slice(&json).expect("json");
        assert_eq!(catalog["stamp"], "7-1");
        assert_eq!(
            catalog["models"],
            serde_json::json!([
                "assets/prefabs/building core/wall/wall.stone.full.glb",
                "assets/prefabs/deployable/furnace/furnace.glb"
            ])
        );
        let bindings = catalog["bindings"].as_object().expect("bindings");
        assert!(
            bindings.iter().any(|(key, binding)| key.ends_with(":stone")
                && binding["model"] == catalog["models"][0])
        );
        assert!(
            catalog["prefabs"]
                .as_object()
                .is_some_and(|table| table.len() > 5000)
        );
    }
}
