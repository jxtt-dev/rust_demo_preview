//! One asset catalog schema, shared by the writer and the checker.
//!
//! The rules mirror `demo_viewer/src/scene/assets.ts`: a catalog that this
//! module accepts must also pass the viewer startup checks.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::PrefabFile;
use super::classify::{PrefabKind, RenderCategory, prefab_kind, render_category};
use crate::pins::{GRADES, SKINS};

/// Maximum size of `catalog.json`, the same limit that the viewer uses.
pub(super) const MAX_CATALOG_BYTES: u64 = 4 * 1024 * 1024;
/// The catalog format version this build writes and reads.
pub(super) const CATALOG_VERSION: u32 = 1;
/// Largest number of visual prefabs the viewer accepts.
pub(super) const MAX_PREFABS: usize = 20_000;
/// Largest number of models the viewer accepts.
pub(super) const MAX_MODELS: usize = 10_000;
/// Largest number of bindings the viewer accepts.
pub(super) const MAX_BINDINGS: usize = 50_000;
/// Largest number of grade or skin tokens the viewer accepts.
pub(super) const MAX_TOKENS: usize = 20_000;
/// Largest accepted engine bytes of one model.
pub(super) const MAX_MODEL_BYTES: u64 = 64 * 1024 * 1024;
/// Longest prefab name in the catalog.
const MAX_NAME_BYTES: usize = 256;
/// Longest prefab path in the catalog.
const MAX_PATH_BYTES: usize = 512;
/// Longest revision or source string in the catalog.
const MAX_REVISION_BYTES: usize = 128;
/// Longest source URL in the catalog.
const MAX_URL_BYTES: usize = 512;

/// Renderer hint recorded with each selected model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Correction {
    /// The GLB bytes are drawn as stored.
    #[serde(rename = "none")]
    None,
    /// The viewer negates mesh-local Z and reverses triangle winding at load.
    #[serde(rename = "mesh-z-negate")]
    MeshZNegate,
}

/// How a prefab resolved to its model, serialized into the catalog binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum MatchKind {
    /// A pinned alias name resolved the model.
    #[serde(rename = "alias")]
    Alias,
    /// A pinned building template resolved the model.
    #[serde(rename = "template-match")]
    TemplateMatch,
    /// The prefab path with its extension replaced by `.glb`.
    #[serde(rename = "prefab-path")]
    PrefabPath,
    /// One file shares the prefab's name. The binding is a guess.
    #[serde(rename = "unique-name")]
    UniqueName,
    /// The decor prefab path with its extension replaced by `.glb`.
    #[serde(rename = "decor-prefab-path")]
    DecorPrefabPath,
}

impl MatchKind {
    /// True when the model was chosen only because one file shares the name.
    pub(super) fn is_guess(self) -> bool {
        matches!(self, Self::UniqueName)
    }
}

/// One prefab/grade/skin binding.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Binding {
    /// Model key in the catalog model table.
    pub(crate) model: String,
    /// How the model resolved.
    #[serde(rename = "match")]
    pub(crate) match_kind: MatchKind,
    /// Optional foundation skirt model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) skirt: Option<String>,
}

/// One model entry in the catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ModelEntry {
    /// Local path of the GLB below the asset folder.
    pub(crate) url: String,
    /// Byte count of the GLB.
    pub(crate) bytes: u64,
    /// SHA-256 of the GLB bytes.
    pub(crate) sha256: String,
    /// Renderer hint.
    pub(crate) correction: Correction,
}

/// One visual prefab record in the catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct VisualPrefab {
    /// Prefab name.
    pub(crate) name: String,
    /// Prefab asset path.
    pub(crate) path: String,
    /// Render category.
    pub(crate) category: RenderCategory,
    /// Visual kind: decor, door, lock, or none.
    pub(crate) kind: PrefabKind,
}

/// The prepared asset catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Catalog {
    /// Catalog format version.
    pub(crate) version: u32,
    /// Pinned asset revision.
    pub(crate) revision: String,
    /// Pinned prefab catalog revision.
    #[serde(rename = "prefabRevision")]
    pub(crate) prefab_revision: String,
    /// Source repository of the GLB files.
    pub(crate) source: CatalogSource,
    /// Grade index to GLB stem token.
    #[serde(rename = "gradeTokens")]
    pub(crate) grade_tokens: BTreeMap<String, String>,
    /// Skin id to GLB stem token.
    #[serde(rename = "skinTokens")]
    pub(crate) skin_tokens: BTreeMap<String, String>,
    /// Models keyed by repo path.
    pub(crate) models: BTreeMap<String, ModelEntry>,
    /// Bindings keyed by `<prefab id>:<token>`.
    pub(crate) bindings: BTreeMap<String, Binding>,
    /// Visual prefabs keyed by prefab id.
    pub(crate) prefabs: BTreeMap<String, VisualPrefab>,
}

/// Grade number to model name token.
pub(super) fn grade_tokens() -> BTreeMap<String, String> {
    GRADES
        .iter()
        .map(|(grade, token)| (grade.to_string(), (*token).to_owned()))
        .collect()
}

/// Skin id to model name token.
pub(super) fn skin_tokens() -> BTreeMap<String, String> {
    SKINS
        .iter()
        .map(|(skin, token)| ((*skin).to_owned(), (*token).to_owned()))
        .collect()
}

/// What the viewer knows about every prefab, by prefab id.
pub(super) fn visual_prefabs(metadata: &PrefabFile) -> BTreeMap<String, VisualPrefab> {
    metadata
        .prefabs
        .iter()
        .map(|(id, prefab)| {
            let visual = VisualPrefab {
                name: prefab.name.clone(),
                path: prefab.path.clone(),
                category: render_category(&prefab.name, &prefab.path, &prefab.components),
                kind: prefab_kind(
                    id.parse().unwrap_or_default(),
                    &prefab.path,
                    &prefab.components,
                ),
            };
            (id.clone(), visual)
        })
        .collect()
}

/// Source repository recorded in the catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct CatalogSource {
    /// Repository URL.
    pub(crate) url: String,
    /// Pinned commit.
    pub(crate) revision: String,
}

/// True when `value` is a canonical decimal `u32`.
fn prefab_id(value: &str) -> bool {
    !value.is_empty()
        && (value == "0" || !value.starts_with('0'))
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && value.parse::<u32>().is_ok()
}

/// True when `value` is a grade or skin token.
fn token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.-".contains(&byte)
        })
}

/// True when `value` is a lowercase prefab path in the accepted grammar.
fn prefab_path(value: &str) -> bool {
    let prefix_ok = value.starts_with("assets/") || value.starts_with("scenes/");
    prefix_ok
        && value.len() <= MAX_PATH_BYTES
        && value.ends_with(".prefab")
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_ .-/()&".contains(&byte)
        })
}

/// True when `value` is a local relative model path.
fn local_path(value: &str) -> bool {
    value.len() < 2048
        && value
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && !value.bytes().any(|byte| {
            byte == b'\\'
                || byte == b':'
                || byte == b'%'
                || byte == b'?'
                || byte == b'#'
                || byte.is_ascii_control()
        })
}

/// True when `value` is a lowercase SHA-256 hex digest.
fn sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// Validate a catalog against the rules that the viewer enforces.
///
/// Returns a short reason for the first broken rule.
pub(super) fn validate(catalog: &Catalog) -> Result<(), String> {
    if catalog.version != CATALOG_VERSION {
        return Err("catalog.json is for another format version".to_owned());
    }
    if catalog.revision.len() > MAX_REVISION_BYTES
        || catalog.prefab_revision.len() > MAX_REVISION_BYTES
        || catalog.source.url.len() > MAX_URL_BYTES
        || catalog.source.revision.len() > MAX_REVISION_BYTES
    {
        return Err("catalog metadata is too long".to_owned());
    }
    for tokens in [&catalog.grade_tokens, &catalog.skin_tokens] {
        if tokens.len() > MAX_TOKENS
            || !tokens
                .iter()
                .all(|(key, value)| prefab_id(key) && token(value))
        {
            return Err("invalid asset token table".to_owned());
        }
    }
    if catalog.prefabs.is_empty() {
        return Err("catalog.json lists no prefabs".to_owned());
    }
    if catalog.prefabs.len() > MAX_PREFABS {
        return Err("visual prefab catalog exceeds count limit".to_owned());
    }
    for (id, prefab) in &catalog.prefabs {
        if !prefab_id(id) || prefab.name.len() > MAX_NAME_BYTES || !prefab_path(&prefab.path) {
            return Err(format!("prefab {id} in catalog.json is not valid"));
        }
    }
    if catalog.models.is_empty() {
        return Err("catalog.json lists no models".to_owned());
    }
    if catalog.models.len() > MAX_MODELS || catalog.bindings.len() > MAX_BINDINGS {
        return Err("asset catalog exceeds count limit".to_owned());
    }
    for model in catalog.models.values() {
        if !local_path(&model.url)
            || model.bytes == 0
            || model.bytes > MAX_MODEL_BYTES
            || !sha256(&model.sha256)
        {
            return Err("invalid asset model".to_owned());
        }
    }
    for (key, binding) in &catalog.bindings {
        let (id, token) = key
            .split_once(':')
            .ok_or_else(|| format!("binding {key} has no token"))?;
        let missing = [Some(&binding.model), binding.skirt.as_ref()]
            .into_iter()
            .flatten()
            .any(|model| !catalog.models.contains_key(model));
        if !prefab_id(id) || token.is_empty() || !self::token(token) || missing {
            return Err(format!("invalid asset binding {key}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Catalog {
        let model = "models/494242bdeae9/example.glb".to_owned();
        Catalog {
            version: CATALOG_VERSION,
            revision: crate::pins::ASSET_REVISION.to_owned(),
            prefab_revision: demo_parser_core::catalog::CATALOG_REVISION.to_owned(),
            source: CatalogSource {
                url: "https://github.com/jxtt-dev/RustRelay.Assets".to_owned(),
                revision: crate::pins::ASSET_COMMIT.to_owned(),
            },
            grade_tokens: BTreeMap::from([
                ("0".to_owned(), "twig".to_owned()),
                ("1".to_owned(), "wood".to_owned()),
            ]),
            skin_tokens: BTreeMap::from([("10225".to_owned(), "brutalist".to_owned())]),
            models: BTreeMap::from([(
                model.clone(),
                ModelEntry {
                    url: model.clone(),
                    bytes: 1234,
                    sha256: "a".repeat(64),
                    correction: Correction::None,
                },
            )]),
            bindings: BTreeMap::from([(
                "123:default".to_owned(),
                Binding {
                    model,
                    match_kind: MatchKind::Alias,
                    skirt: None,
                },
            )]),
            prefabs: BTreeMap::from([(
                "123".to_owned(),
                VisualPrefab {
                    name: "box".to_owned(),
                    path: "assets/prefabs/deployable/box/box.prefab".to_owned(),
                    category: RenderCategory::Deployable,
                    kind: PrefabKind::None,
                },
            )]),
        }
    }

    #[test]
    fn fixture_passes_the_schema() {
        validate(&fixture()).expect("valid fixture");
    }

    #[test]
    fn the_checked_in_fixture_matches_the_test_fixture() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../demo_viewer/tests/fixtures/catalog.json");
        let mut bytes = serde_json::to_vec_pretty(&fixture()).expect("serialize");
        bytes.push(b'\n');
        if std::env::var_os("UPDATE_CATALOG_FIXTURE").is_some() {
            std::fs::create_dir_all(path.parent().expect("fixture folder")).expect("mkdir");
            std::fs::write(&path, &bytes).expect("write fixture");
            return;
        }
        let current = std::fs::read(&path).unwrap_or_else(|error| {
            panic!(
                "cannot read {}: {error}; regenerate with: $env:UPDATE_CATALOG_FIXTURE=1; cargo test -p demo_parser_assets the_checked_in_fixture",
                path.display()
            )
        });
        assert_eq!(
            current,
            bytes,
            "{} differs from the test fixture; regenerate with: $env:UPDATE_CATALOG_FIXTURE=1; cargo test -p demo_parser_assets the_checked_in_fixture",
            path.display()
        );
    }

    #[test]
    fn the_schema_rejects_the_viewer_rules() {
        let mut catalog = fixture();
        catalog.version = 2;
        assert!(validate(&catalog).is_err());
        let mut catalog = fixture();
        catalog.prefabs.get_mut("123").expect("prefab").path =
            "assets/Prefabs/Box.prefab".to_owned();
        assert!(validate(&catalog).is_err());
        let mut catalog = fixture();
        catalog
            .models
            .get_mut("models/494242bdeae9/example.glb")
            .expect("model")
            .bytes = 0;
        assert!(validate(&catalog).is_err());
        let mut catalog = fixture();
        catalog.bindings.insert(
            "123:default".to_owned(),
            Binding {
                model: "missing".to_owned(),
                match_kind: MatchKind::Alias,
                skirt: None,
            },
        );
        assert!(validate(&catalog).is_err());
    }
}
