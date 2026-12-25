//! Model selection: binds prefabs to pinned GLB paths.
//!
//! A bound prefab resolves through its pinned alias, building template, or
//! pinned path. Every selected model carries one correction hint. Prefabs are
//! visited in three passes: boats, building pieces, and deployables; then
//! vehicles and projectiles; then decor.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use super::catalog::{Binding, Correction, MatchKind};
use super::classify::{RenderCategory, render_category};
use super::{PrefabEntry, PrefabFile};
use crate::AssetsError;
use crate::pins::{ALIASES, BOAT_BUILDINGS, BUILDING_DIRS, BUILDINGS, GRADES, SKINS};

/// Selected models and prefab bindings for one catalog build.
pub(super) struct Selection {
    /// Repo model path to correction hint.
    pub(super) selected: BTreeMap<String, Correction>,
    /// Binding key (`prefab:token`) to binding.
    pub(super) bindings: BTreeMap<String, Binding>,
}

fn lookup<'a>(table: &[(&'a str, &'a str)], key: &str) -> Option<&'a str> {
    table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// Model files that a selection can choose from.
pub(super) struct ModelPaths<'a> {
    /// Path in its own spelling by lowercase path.
    by_path: &'a BTreeMap<String, String>,
    /// Paths by file name without the extension.
    by_name: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> ModelPaths<'a> {
    pub(super) fn new(by_path: &'a BTreeMap<String, String>) -> Self {
        let mut by_name: HashMap<&str, Vec<&str>> = HashMap::new();
        for path in by_path.values() {
            if let Some(name) = Path::new(path).file_stem().and_then(|stem| stem.to_str()) {
                by_name.entry(name).or_default().push(path);
            }
        }
        Self { by_path, by_name }
    }
}

/// Replace the path extension with `.glb`.
fn same_stem_glb(path: &str) -> String {
    Path::new(path)
        .with_extension("glb")
        .to_string_lossy()
        .into_owned()
}

/// Select `path` (matched case-insensitively) and record its correction hint.
///
/// Returns the repo path with its stored case, or `None` when no such model exists.
pub(super) fn select_path(
    selected: &mut BTreeMap<String, Correction>,
    paths: &ModelPaths<'_>,
    path: &str,
    correction: Correction,
) -> Result<Option<String>, AssetsError> {
    let Some(actual) = paths.by_path.get(&path.to_lowercase()) else {
        return Ok(None);
    };
    if let Some(previous) = selected.get(actual)
        && *previous != correction
    {
        return Err(AssetsError::ConflictingCorrection(format!(
            "{actual}: {previous:?} and {correction:?}"
        )));
    }
    selected.insert(actual.clone(), correction);
    Ok(Some(actual.clone()))
}

fn expected_model_path(prefab: &PrefabEntry) -> (String, MatchKind) {
    if let Some(alias) = lookup(ALIASES, prefab.name.as_str()) {
        (format!("assets/prefabs/{alias}"), MatchKind::Alias)
    } else {
        (same_stem_glb(&prefab.path), MatchKind::PrefabPath)
    }
}

fn unique_name_model(
    selected: &mut BTreeMap<String, Correction>,
    paths: &ModelPaths<'_>,
    prefab_name: &str,
    scope_prefix: &str,
) -> Result<Option<(String, MatchKind)>, AssetsError> {
    let mut candidates = paths
        .by_name
        .get(prefab_name)
        .into_iter()
        .flatten()
        .filter(|path| path.to_lowercase().starts_with(scope_prefix));
    if let (Some(only), None) = (candidates.next(), candidates.next()) {
        let model = select_path(selected, paths, only, Correction::None)?;
        Ok(model.map(|model| (model, MatchKind::UniqueName)))
    } else {
        Ok(None)
    }
}

fn resolve_prefab_model(
    selected: &mut BTreeMap<String, Correction>,
    paths: &ModelPaths<'_>,
    prefab: &PrefabEntry,
    scope_prefix: &str,
) -> Result<Option<(String, MatchKind)>, AssetsError> {
    let (expected, mut match_kind) = expected_model_path(prefab);
    let mut model = select_path(selected, paths, &expected, Correction::None)?;
    if model.is_none()
        && let Some((found, kind)) =
            unique_name_model(selected, paths, prefab.name.as_str(), scope_prefix)?
    {
        model = Some(found);
        match_kind = kind;
    }
    Ok(model.map(|model| (model, match_kind)))
}

fn select_boat_prefab(
    selection: &mut Selection,
    paths: &ModelPaths<'_>,
    prefab_id: &str,
    prefab: &PrefabEntry,
) -> Result<bool, AssetsError> {
    if !prefab.components.iter().any(|c| c == "BoatBuildingBlock") {
        return Ok(false);
    }
    let Some(boat_path) = lookup(BOAT_BUILDINGS, prefab_id) else {
        return Ok(true);
    };
    if let Some(model) = select_path(&mut selection.selected, paths, boat_path, Correction::None)? {
        // The game reports the boat grade as wood; the `default` token lets the
        // viewer resolve a boat block with no grade.
        for suffix in ["wood", "default"] {
            selection.bindings.insert(
                format!("{prefab_id}:{suffix}"),
                Binding {
                    model: model.clone(),
                    match_kind: MatchKind::TemplateMatch,
                    skirt: None,
                },
            );
        }
    }
    Ok(true)
}

fn select_building_prefab(
    selection: &mut Selection,
    paths: &ModelPaths<'_>,
    prefab_id: &str,
    prefab: &PrefabEntry,
) -> Result<bool, AssetsError> {
    if !prefab.components.iter().any(|c| c == "BuildingBlock") {
        return Ok(false);
    }
    let Some(templates) = BUILDINGS
        .iter()
        .find(|(k, _)| *k == prefab.name.as_str())
        .map(|(_, v)| *v)
    else {
        return Ok(true);
    };
    let directory = lookup(BUILDING_DIRS, prefab.name.as_str()).unwrap_or(prefab.name.as_str());
    let mut tokens: Vec<&str> = GRADES.iter().map(|(_, grade)| *grade).collect();
    tokens.extend(SKINS.iter().map(|(_, skin)| *skin));
    let correction = if prefab.name.starts_with("wall") || prefab.name == "ramp" {
        Correction::MeshZNegate
    } else {
        Correction::None
    };
    for token in tokens {
        let mut found = None;
        for template in templates {
            let stem = template.replace("{g}", token);
            let candidate = format!("assets/prefabs/Building Core/{directory}/{stem}.glb");
            if let Some(model) =
                select_path(&mut selection.selected, paths, &candidate, correction)?
            {
                found = Some(model);
                break;
            }
        }
        let Some(model) = found else {
            continue;
        };
        let mut binding = Binding {
            model,
            match_kind: MatchKind::TemplateMatch,
            skirt: None,
        };
        if prefab.name == "foundation" || prefab.name == "foundation.triangle" {
            let skirt_path =
                format!("assets/prefabs/Building Core/foundation/foundation.{token}.wall.glb");
            binding.skirt = select_path(
                &mut selection.selected,
                paths,
                &skirt_path,
                Correction::None,
            )?;
        }
        selection
            .bindings
            .insert(format!("{prefab_id}:{token}"), binding);
    }
    Ok(true)
}

fn select_deployable_prefab(
    selection: &mut Selection,
    paths: &ModelPaths<'_>,
    prefab_id: &str,
    prefab: &PrefabEntry,
) -> Result<(), AssetsError> {
    let category = render_category(&prefab.name, &prefab.path, &prefab.components);
    if category != RenderCategory::Deployable {
        return Ok(());
    }
    if let Some((model, match_kind)) =
        resolve_prefab_model(&mut selection.selected, paths, prefab, "assets/prefabs/")?
    {
        selection.bindings.insert(
            format!("{prefab_id}:default"),
            Binding {
                model,
                match_kind,
                skirt: None,
            },
        );
    }
    Ok(())
}

fn select_vehicle_or_projectile(
    selection: &mut Selection,
    paths: &ModelPaths<'_>,
    prefab_id: &str,
    prefab: &PrefabEntry,
) -> Result<(), AssetsError> {
    let category = render_category(&prefab.name, &prefab.path, &prefab.components);
    if category != RenderCategory::Vehicle && category != RenderCategory::Projectile {
        return Ok(());
    }
    if let Some((model, match_kind)) =
        resolve_prefab_model(&mut selection.selected, paths, prefab, "assets/")?
    {
        selection.bindings.insert(
            format!("{prefab_id}:default"),
            Binding {
                model,
                match_kind,
                skirt: None,
            },
        );
    }
    Ok(())
}

fn select_decor_prefab(
    selection: &mut Selection,
    paths: &ModelPaths<'_>,
    prefab_id: &str,
    prefab: &PrefabEntry,
) -> Result<(), AssetsError> {
    let Ok(id) = prefab_id.parse::<u32>() else {
        return Ok(());
    };
    if !demo_parser_core::terrain::is_decor_prefab(id) {
        return Ok(());
    }
    let expected = same_stem_glb(&prefab.path);
    if let Some(model) = select_path(&mut selection.selected, paths, &expected, Correction::None)? {
        selection.bindings.insert(
            format!("{prefab_id}:default"),
            Binding {
                model,
                match_kind: MatchKind::DecorPrefabPath,
                skirt: None,
            },
        );
    }
    Ok(())
}

/// Bind boats, building pieces, and deployables, then vehicles and projectiles,
/// then decor.
pub(super) fn select_models(
    metadata: &PrefabFile,
    paths: &ModelPaths<'_>,
) -> Result<Selection, AssetsError> {
    let mut selection = Selection {
        selected: BTreeMap::new(),
        bindings: BTreeMap::new(),
    };

    for (prefab_id, prefab) in &metadata.prefabs {
        if select_boat_prefab(&mut selection, paths, prefab_id, prefab)?
            || select_building_prefab(&mut selection, paths, prefab_id, prefab)?
        {
            continue;
        }
        select_deployable_prefab(&mut selection, paths, prefab_id, prefab)?;
    }

    for (prefab_id, prefab) in &metadata.prefabs {
        select_vehicle_or_projectile(&mut selection, paths, prefab_id, prefab)?;
    }

    for (prefab_id, prefab) in &metadata.prefabs {
        select_decor_prefab(&mut selection, paths, prefab_id, prefab)?;
    }

    Ok(selection)
}
