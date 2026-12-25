use std::collections::BTreeMap;
use std::fs;

use demo_parser_core::catalog::CATALOG_REVISION;

use super::catalog::{Correction, MatchKind};
use super::check::check_assets;
use super::classify::{
    HELD_ITEMS, PROJECTILES, PrefabKind, VEHICLES, prefab_kind, render_category,
};
use super::select::{ModelPaths, select_models, select_path};
use super::*;
use crate::http::sha256_hex;
use crate::pins::{ASSET_COMMIT, ASSET_REVISION};

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|s| (*s).to_owned()).collect()
}

fn catalog(models: serde_json::Value, bindings: serde_json::Value) -> serde_json::Value {
    let mut value = serde_json::json!({
        "version": 1,
        "revision": ASSET_REVISION,
        "prefabRevision": CATALOG_REVISION,
        "source": {"url": "https://github.com/example/assets", "revision": ASSET_COMMIT},
        "gradeTokens": {},
        "skinTokens": {},
        "models": {},
        "bindings": {},
        "prefabs": {"1": {
            "name": "box",
            "path": "assets/prefabs/deployable/box/box.prefab",
            "category": "deployable",
            "kind": "none",
        }},
    });
    value["models"] = models;
    value["bindings"] = bindings;
    value
}

fn write_catalog(assets: &std::path::Path, catalog: &serde_json::Value) {
    fs::create_dir_all(assets).expect("mkdir");
    fs::write(
        assets.join("catalog.json"),
        serde_json::to_string(catalog).expect("json"),
    )
    .expect("write");
}

fn model_entry(url: &str, data: &[u8]) -> serde_json::Value {
    serde_json::json!({
        "url": url,
        "bytes": data.len(),
        "sha256": sha256_hex(data),
        "correction": "none",
    })
}

fn prefabs(entries: &[(&str, &str, &str, &[&str])]) -> PrefabFile {
    let mut prefabs = BTreeMap::new();
    for (id, name, path, components) in entries {
        prefabs.insert(
            (*id).to_owned(),
            PrefabEntry {
                name: (*name).to_owned(),
                path: (*path).to_owned(),
                components: strings(components),
            },
        );
    }
    PrefabFile {
        revision: CATALOG_REVISION.to_owned(),
        prefabs,
    }
}

#[test]
fn cached_model_checks_the_git_blob_and_hashes_the_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = dir.path().join("model.glb");
    fs::write(&dest, b"glb").expect("write");
    let git_blob = crate::http::git_blob_id_file(&dest, 3).expect("git blob");
    let mut blobs = BTreeMap::new();
    blobs.insert("assets/prefabs/box.glb".to_owned(), git_blob.clone());
    let entry = super::fetch::cached_model(
        &dest,
        "assets/prefabs/box.glb",
        &blobs,
        "models/494242bdeae9/prefabs/box.glb",
        Correction::None,
    )
    .expect("hash")
    .expect("cache hit");
    assert_eq!(entry.bytes, 3);
    assert_eq!(entry.sha256, sha256_hex(b"glb"));
    assert_eq!(entry.url, "models/494242bdeae9/prefabs/box.glb");

    blobs.insert("assets/prefabs/box.glb".to_owned(), "0".repeat(40));
    assert!(
        super::fetch::cached_model(
            &dest,
            "assets/prefabs/box.glb",
            &blobs,
            "models/494242bdeae9/prefabs/box.glb",
            Correction::None,
        )
        .expect("hash")
        .is_none(),
        "a changed blob id rejects the cached file"
    );
}

#[test]
fn tree_listing_keeps_glb_blobs_and_lowercase_paths() {
    let listing = parse_fixture(&tree_fixture()).expect("parse");
    assert_eq!(
        listing.blobs,
        BTreeMap::from([
            (
                "assets/content/vehicles/boats/rowboat/ROWBOAT.GLB".to_owned(),
                "4".repeat(40),
            ),
            (
                "assets/prefabs/deployable/box/box.glb".to_owned(),
                "1".repeat(40),
            ),
        ])
    );
    assert!(
        !listing
            .blobs
            .contains_key("assets/prefabs/deployable/box/box.prefab")
    );
    assert!(!listing.blobs.contains_key("assets/prefabs/deployable/box"));
    assert!(!listing.blobs.contains_key("assets/prefabs/misc/broken.glb"));
    assert_eq!(
        listing
            .paths
            .get("assets/content/vehicles/boats/rowboat/rowboat.glb")
            .map(String::as_str),
        Some("assets/content/vehicles/boats/rowboat/ROWBOAT.GLB")
    );
    assert_eq!(listing.paths.len(), 2);
}

#[test]
fn tree_listing_rejects_a_truncated_or_foreign_revision() {
    let mut value = tree_fixture();
    value["truncated"] = serde_json::json!(true);
    let error = parse_fixture(&value).expect_err("truncated");
    assert!(
        matches!(error, crate::AssetsError::RevisionMismatch(_)),
        "{error}"
    );
    assert!(error.to_string().contains("truncated"), "{error}");

    value["truncated"] = serde_json::json!(false);
    value["sha"] = serde_json::json!("0".repeat(40));
    let error = parse_fixture(&value).expect_err("foreign revision");
    assert!(
        matches!(error, crate::AssetsError::RevisionMismatch(_)),
        "{error}"
    );
}

#[test]
fn tree_listing_rejects_a_missing_tree() {
    let mut value = tree_fixture();
    value.as_object_mut().expect("object").remove("tree");
    let error = parse_fixture(&value).expect_err("missing tree");
    assert!(
        matches!(error, crate::AssetsError::RevisionMismatch(_)),
        "{error}"
    );
}

#[test]
fn tree_listing_rejects_invalid_json() {
    let error =
        super::fetch::parse_tree_listing(b"{\"tree\": [", ASSET_COMMIT).expect_err("invalid json");
    assert!(matches!(error, crate::AssetsError::Json(_)), "{error}");
}

#[test]
fn tree_listing_rejects_paths_that_differ_only_by_case() {
    let mut value = tree_fixture();
    value["tree"]
        .as_array_mut()
        .expect("tree array")
        .push(serde_json::json!({
            "path": "assets/prefabs/deployable/box/BOX.glb",
            "mode": "100644",
            "type": "blob",
            "sha": "6".repeat(40),
        }));
    let error = parse_fixture(&value).expect_err("case collision");
    assert!(
        matches!(error, crate::AssetsError::RemoteChanged(_)),
        "{error}"
    );
    assert!(error.to_string().contains("differ only by case"), "{error}");
}

#[test]
fn tree_listing_treats_a_missing_truncated_flag_as_complete() {
    let mut value = tree_fixture();
    value.as_object_mut().expect("object").remove("truncated");
    let listing = parse_fixture(&value).expect("parse");
    assert_eq!(listing.blobs.len(), 2);
}

fn tree_fixture() -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/github-tree.json");
    let bytes =
        fs::read(&path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    serde_json::from_slice(&bytes).expect("tree fixture is JSON")
}

fn parse_fixture(
    value: &serde_json::Value,
) -> Result<super::fetch::TreeListing, crate::AssetsError> {
    let commit = tree_fixture()["sha"]
        .as_str()
        .expect("tree fixture names its commit")
        .to_owned();
    super::fetch::parse_tree_listing(
        &serde_json::to_vec(value).expect("tree fixture serializes"),
        &commit,
    )
}

#[test]
fn missing_catalog() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(
        check_assets(dir.path()),
        Some("catalog.json is missing".to_owned())
    );
}

#[test]
fn unreadable_catalog_is_not_reported_as_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(dir.path().join("catalog.json")).expect("mkdir");
    let reason = check_assets(dir.path()).expect("reason");
    assert!(reason.contains("cannot be read"), "{reason}");
}

#[test]
fn wrong_revision() {
    let dir = tempfile::tempdir().expect("tempdir");
    let assets = dir.path().join("assets");
    let mut value = catalog(serde_json::json!({}), serde_json::json!({}));
    value["revision"] = serde_json::json!("other");
    write_catalog(&assets, &value);
    let reason = check_assets(&assets).expect("reason");
    assert!(reason.contains("another asset revision"), "{reason}");
}

#[test]
fn wrong_source_revision() {
    let dir = tempfile::tempdir().expect("tempdir");
    let assets = dir.path().join("assets");
    let mut value = catalog(serde_json::json!({}), serde_json::json!({}));
    value["source"]["revision"] = serde_json::json!("other");
    write_catalog(&assets, &value);
    let reason = check_assets(&assets).expect("reason");
    assert!(reason.contains("another asset revision"), "{reason}");
}

#[test]
fn non_object_catalog() {
    let dir = tempfile::tempdir().expect("tempdir");
    let assets = dir.path().join("assets");
    fs::create_dir_all(&assets).expect("mkdir");
    fs::write(assets.join("catalog.json"), "[1, 2]").expect("write");
    let reason = check_assets(&assets).expect("reason");
    assert!(reason.contains("not valid"), "{reason}");
}

#[test]
fn empty_models_are_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let assets = dir.path().join("assets");
    write_catalog(
        &assets,
        &catalog(serde_json::json!({}), serde_json::json!({})),
    );
    assert_eq!(
        check_assets(&assets),
        Some("catalog.json lists no models".to_owned())
    );
}

#[test]
fn binding_to_a_missing_model_is_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let assets = dir.path().join("assets");
    let value = catalog(
        serde_json::json!({"k": model_entry("models/m.glb", b"model-bytes")}),
        serde_json::json!({"1:default": {"model": "missing", "match": "alias"}}),
    );
    write_catalog(&assets, &value);
    let reason = check_assets(&assets).expect("reason");
    assert!(reason.contains("binding 1:default"), "{reason}");
}

#[test]
fn model_url_outside_the_assets_directory_is_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let assets = dir.path().join("assets");
    fs::create_dir_all(&assets).expect("mkdir");
    let data = b"model-bytes";
    let value = catalog(
        serde_json::json!({"k": model_entry("../outside.glb", data)}),
        serde_json::json!({}),
    );
    write_catalog(&assets, &value);
    let reason = check_assets(&assets).expect("reason");
    assert!(reason.contains("invalid asset model"), "{reason}");
}

#[test]
fn missing_model_file_is_reported() {
    let dir = tempfile::tempdir().expect("tempdir");
    let assets = dir.path().join("assets");
    let data = b"model-bytes";
    let value = catalog(
        serde_json::json!({"k": model_entry("models/m.glb", data)}),
        serde_json::json!({}),
    );
    write_catalog(&assets, &value);
    assert_eq!(
        check_assets(&assets),
        Some("1 model file(s) are missing or changed".to_owned())
    );
}

#[test]
fn changed_model_file_is_reported() {
    let dir = tempfile::tempdir().expect("tempdir");
    let assets = dir.path().join("assets");
    let data = b"model-bytes";
    fs::create_dir_all(assets.join("models")).expect("mkdir");
    fs::write(assets.join("models").join("m.glb"), b"changed").expect("write");
    let value = catalog(
        serde_json::json!({"k": model_entry("models/m.glb", data)}),
        serde_json::json!({}),
    );
    write_catalog(&assets, &value);
    assert_eq!(
        check_assets(&assets),
        Some("1 model file(s) are missing or changed".to_owned())
    );
}

#[test]
fn prefab_with_a_bad_category_is_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let assets = dir.path().join("assets");
    let data = b"model-bytes";
    fs::create_dir_all(assets.join("models")).expect("mkdir");
    fs::write(assets.join("models").join("m.glb"), data).expect("write");
    let mut value = catalog(
        serde_json::json!({"k": model_entry("models/m.glb", data)}),
        serde_json::json!({}),
    );
    value["prefabs"]["1"]["category"] = serde_json::json!("bogus");
    write_catalog(&assets, &value);
    let reason = check_assets(&assets).expect("reason");
    assert!(reason.contains("not valid"), "{reason}");
}

#[test]
fn unknown_category_is_accepted_like_the_viewer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let assets = dir.path().join("assets");
    let data = b"model-bytes";
    fs::create_dir_all(assets.join("models")).expect("mkdir");
    fs::write(assets.join("models").join("m.glb"), data).expect("write");
    let mut value = catalog(
        serde_json::json!({"k": model_entry("models/m.glb", data)}),
        serde_json::json!({}),
    );
    value["prefabs"]["1"]["category"] = serde_json::json!("unknown");
    write_catalog(&assets, &value);
    assert_eq!(check_assets(&assets), None);
}

#[test]
fn valid_asset_directory_passes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let assets = dir.path().join("assets");
    let model_data = b"model-bytes";
    fs::create_dir_all(assets.join("models")).expect("mkdir models");
    fs::write(assets.join("models").join("m.glb"), model_data).expect("write model");

    let value = catalog(
        serde_json::json!({"k": model_entry("models/m.glb", model_data)}),
        serde_json::json!({"1:default": {"model": "k", "match": "alias"}}),
    );
    write_catalog(&assets, &value);
    assert_eq!(check_assets(&assets), None);
}

#[test]
fn selection_binds_deployable_and_decor() {
    let mut paths: BTreeMap<String, String> = BTreeMap::new();
    paths.insert(
        "assets/prefabs/deployable/box/box.glb".to_owned(),
        "assets/prefabs/Deployable/Box/box.glb".to_owned(),
    );
    paths.insert(
        "assets/bundled/prefabs/autospawn/decor/cliff_coastal/rock_a.glb".to_owned(),
        "assets/bundled/prefabs/autospawn/decor/cliff_coastal/rock_a.glb".to_owned(),
    );
    let metadata = prefabs(&[
        (
            "1",
            "box",
            "assets/prefabs/Deployable/Box/box.prefab",
            &["BoxStorage"],
        ),
        (
            "84019840",
            "rock_a",
            "assets/bundled/prefabs/autospawn/decor/cliff_coastal/rock_a.prefab",
            &["Thing"],
        ),
    ]);
    let selection = select_models(&metadata, &ModelPaths::new(&paths)).expect("selection");
    assert_eq!(
        selection.bindings.get("1:default").expect("box").model,
        "assets/prefabs/Deployable/Box/box.glb"
    );
    assert_eq!(
        selection
            .bindings
            .get("84019840:default")
            .expect("decor")
            .model,
        "assets/bundled/prefabs/autospawn/decor/cliff_coastal/rock_a.glb"
    );
}

#[test]
fn selection_binds_alias_boat_building_and_vehicle() {
    let mut paths: BTreeMap<String, String> = BTreeMap::new();
    for path in [
        "assets/prefabs/Deployable/Sofa/sofa.deployed.glb",
        "assets/prefabs/Building Boat/wall/wall.wood.full.glb",
        "assets/prefabs/Building Core/wall/wall.wood.full.glb",
        "assets/prefabs/Building Core/wall/wall.twig.full.glb",
        "assets/content/vehicles/boats/rowboat/rowboat.glb",
    ] {
        paths.insert(path.to_lowercase(), path.to_owned());
    }
    let metadata = prefabs(&[
        (
            "1",
            "sofaseat",
            "assets/prefabs/deployable/sofa/sofa.prefab",
            &["BoxStorage"],
        ),
        (
            "2311084464",
            "wall",
            "assets/prefabs/building boat/wall.prefab",
            &["BoatBuildingBlock"],
        ),
        (
            "3",
            "wall",
            "assets/prefabs/building/wall.prefab",
            &["BuildingBlock"],
        ),
        (
            "4",
            "rowboat",
            "assets/content/vehicles/boats/rowboat/rowboat.prefab",
            &["MotorRowboat", "Model"],
        ),
    ]);
    let selection = select_models(&metadata, &ModelPaths::new(&paths)).expect("selection");
    let alias = selection.bindings.get("1:default").expect("alias");
    assert_eq!(
        alias.model,
        "assets/prefabs/Deployable/Sofa/sofa.deployed.glb"
    );
    assert_eq!(alias.match_kind, MatchKind::Alias);
    assert_eq!(
        selection
            .bindings
            .get("2311084464:wood")
            .expect("boat wood")
            .model,
        "assets/prefabs/Building Boat/wall/wall.wood.full.glb"
    );
    assert!(selection.bindings.contains_key("2311084464:default"));
    let building = selection.bindings.get("3:wood").expect("wall wood");
    assert_eq!(
        building.model,
        "assets/prefabs/Building Core/wall/wall.wood.full.glb"
    );
    assert_eq!(building.match_kind, MatchKind::TemplateMatch);
    assert_eq!(
        selection.selected[building.model.as_str()],
        Correction::MeshZNegate
    );
    assert!(selection.bindings.contains_key("3:twig"));
    assert_eq!(
        selection.bindings.get("4:default").expect("vehicle").model,
        "assets/content/vehicles/boats/rowboat/rowboat.glb"
    );
}

#[test]
fn unbound_prefabs_have_no_bindings() {
    let paths = BTreeMap::new();
    let metadata = prefabs(&[
        (
            "10",
            "mystery",
            "assets/prefabs/building/mystery.prefab",
            &["BuildingBlock"],
        ),
        (
            "11",
            "boat",
            "assets/prefabs/building boat/boat.prefab",
            &["BoatBuildingBlock"],
        ),
    ]);
    let selection = select_models(&metadata, &ModelPaths::new(&paths)).expect("selection");
    assert!(selection.bindings.is_empty(), "{:?}", selection.bindings);
}

#[test]
fn selection_rejects_conflicting_corrections() {
    let mut paths: BTreeMap<String, String> = BTreeMap::new();
    let path = "assets/prefabs/Building Core/wall/wall.wood.full.glb";
    paths.insert(path.to_lowercase(), path.to_owned());
    let mut selected = BTreeMap::new();
    select_path(
        &mut selected,
        &ModelPaths::new(&paths),
        path,
        Correction::MeshZNegate,
    )
    .expect("first");
    let error = select_path(
        &mut selected,
        &ModelPaths::new(&paths),
        path,
        Correction::None,
    )
    .expect_err("conflict");
    assert!(error.to_string().contains("conflicting"), "{error}");
}

#[test]
fn repo_paths_reject_traversal_and_absolute() {
    assert_eq!(
        super::fetch::model_relative_path("assets/prefabs/box.glb").expect("safe"),
        format!("models/{}/prefabs/box.glb", super::fetch::generation())
    );
    for unsafe_path in [
        "assets/../secret.glb",
        "assets/prefabs/..\\box.glb",
        "/etc/passwd",
        "assets//box.glb",
    ] {
        assert!(
            matches!(
                super::fetch::model_relative_path(unsafe_path),
                Err(crate::AssetsError::UnsafePath(_))
            ),
            "{unsafe_path}"
        );
    }
}

#[test]
fn every_classified_component_occurs_in_the_pinned_snapshot() {
    let prefabs = embedded_prefabs().expect("embedded prefabs load");
    let components: std::collections::BTreeSet<&str> = prefabs
        .prefabs
        .values()
        .flat_map(|prefab| prefab.components.iter().map(String::as_str))
        .collect();
    for (list, names) in [
        ("PROJECTILES", PROJECTILES),
        ("HELD_ITEMS", HELD_ITEMS),
        ("VEHICLES", VEHICLES),
    ] {
        for name in names {
            assert!(
                components.contains(name),
                "{list} component {name} does not occur in the pinned snapshot"
            );
        }
    }
}

#[test]
fn door_and_lock_kinds_cover_the_pinned_prefabs() {
    let prefabs = embedded_prefabs().expect("embedded prefabs load");
    let kind = |name: &str| {
        let (id, prefab) = prefabs
            .prefabs
            .iter()
            .find(|(_, prefab)| prefab.name == name)
            .unwrap_or_else(|| panic!("prefab {name} is missing"));
        prefab_kind(
            id.parse().expect("prefab id fits u32"),
            &prefab.path,
            &prefab.components,
        )
    };
    for name in [
        "floor.triangle.ladder.hatch",
        "floor.ladder.hatch",
        "floor.ladder.hatch.workshop",
        "floor.ladder.hatch.toptier.workshop",
        "floor.triangle.ladder.hatch.workshop",
        "floor.triangle.ladder.hatch.toptier.workshop",
        "gates.external.high.wood",
        "gates.external.high.stone",
        "gates.external.high.legacy",
        "gates.external.high.adobe",
        "door.hinged.wood",
    ] {
        assert_eq!(kind(name), PrefabKind::Door, "{name}");
    }
    for name in [
        "doorcontroller.deployed",
        "doorgarland.deployed",
        "doorcloser",
    ] {
        assert_ne!(kind(name), PrefabKind::Door, "{name}");
    }
    for name in ["lock.code", "lock.code.a.pilot", "lock.key"] {
        assert_eq!(kind(name), PrefabKind::Lock, "{name}");
    }
    for id in demo_parser_core::terrain::decor_prefab_ids() {
        assert_eq!(prefab_kind(*id, "", &[]), PrefabKind::Decor, "{id}");
    }
}

#[test]
fn render_category_table() {
    let cases: [(&str, &str, &[&str], &str); 12] = [
        (
            "player",
            "assets/prefabs/player/player.prefab",
            &["BasePlayer"],
            "player",
        ),
        (
            "wall",
            "assets/prefabs/building/wall.prefab",
            &["BuildingBlock"],
            "building",
        ),
        (
            "rocket",
            "assets/content/weapons/rocket.prefab",
            &["Projectile"],
            "projectile",
        ),
        (
            "horse",
            "assets/content/vehicles/horse.prefab",
            &["RidableHorse"],
            "vehicle",
        ),
        (
            "box",
            "assets/prefabs/deployable/box/box.prefab",
            &["BoxStorage"],
            "deployable",
        ),
        (
            "boom.marker",
            "assets/prefabs/misc/x.prefab",
            &["Thing"],
            "excluded",
        ),
        (
            "fx",
            "assets/prefabs/misc/fx/fire.prefab",
            &["Thing"],
            "excluded",
        ),
        (
            "x.item",
            "assets/prefabs/misc/x.item",
            &["Thing"],
            "excluded",
        ),
        ("plain", "assets/prefabs/misc/x.prefab", &[], "excluded"),
        (
            "other",
            "assets/prefabs/npc/other.prefab",
            &["Thing"],
            "excluded",
        ),
        (
            "BOOM.MARKER",
            "assets/prefabs/misc/x.prefab",
            &["Thing"],
            "excluded",
        ),
        (
            "wall.skin",
            "assets/prefabs/building/wall.skin.prefab",
            &["BoatConstructionSkin", "Model"],
            "excluded",
        ),
    ];
    for (name, path, components, expected) in cases {
        assert_eq!(
            render_category(name, path, &strings(components)).as_str(),
            expected,
            "{name}"
        );
    }
}

#[test]
fn vehicles_and_modules_are_categorised() {
    let cases: &[(&str, &str, &[&str], &str)] = &[
        (
            "module_entity",
            "assets/content/vehicles/modularcar/module_entities/engine.prefab",
            &["Thing"],
            "vehicle",
        ),
        (
            "subent",
            "assets/content/vehicles/boats/rowboat/subents/seat.prefab",
            &["Model"],
            "excluded",
        ),
        (
            "train.entity",
            "assets/content/vehicles/train/train.entity.prefab",
            &["Thing"],
            "vehicle",
        ),
        (
            "npc",
            "assets/prefabs/npc/scientist/scientist.prefab",
            &["Thing"],
            "excluded",
        ),
    ];
    for (name, path, components, expected) in cases.iter().copied() {
        assert_eq!(
            render_category(name, path, &strings(components)).as_str(),
            expected,
            "{name}"
        );
    }
}

#[test]
fn held_items_are_excluded() {
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "grenade.f1.entity",
            "assets/prefabs/weapons/f1 grenade/grenade.f1.entity.prefab",
            &["GrenadeWeapon", "Model"],
        ),
        (
            "explosive.timed.entity",
            "assets/prefabs/tools/c4/explosive.timed.entity.prefab",
            &["ThrownWeapon"],
        ),
        (
            "explosive.satchel.entity",
            "assets/prefabs/weapons/satchelcharge/explosive.satchel.entity.prefab",
            &["ThrownWeapon"],
        ),
        (
            "smoke_grenade.weapon",
            "assets/prefabs/tools/smoke grenade/smoke_grenade.weapon.prefab",
            &["GrenadeWeapon"],
        ),
        (
            "grenade.beancan.entity",
            "assets/prefabs/weapons/beancan grenade/grenade.beancan.entity.prefab",
            &["GrenadeWeapon"],
        ),
        (
            "grenade.bee.entity",
            "assets/prefabs/weapons/bee grenade/grenade.bee.entity.prefab",
            &["GrenadeWeapon"],
        ),
        (
            "grenade.molotov.entity",
            "assets/prefabs/weapons/molotov cocktail/grenade.molotov.entity.prefab",
            &["MolotovCocktail"],
        ),
        (
            "mgl.entity",
            "assets/prefabs/weapons/grenade launcher/mgl.entity.prefab",
            &["BaseLauncher", "Model"],
        ),
        (
            "firecrackers.entity",
            "assets/prefabs/misc/chinesenewyear/throwablefirecrackers/firecrackers.entity.prefab",
            &["GrenadeWeapon"],
        ),
        (
            "watergun.entity",
            "assets/prefabs/misc/summer_dlc/watergun/watergun.entity.prefab",
            &["LiquidWeapon"],
        ),
        (
            "snowball.entity",
            "assets/prefabs/misc/xmas/snowball/snowball.entity.prefab",
            &["BaseMelee"],
        ),
    ];
    for (name, path, components) in cases.iter().copied() {
        assert_eq!(
            render_category(name, path, &strings(components)).as_str(),
            "excluded",
            "{name}"
        );
    }
}

#[test]
fn thrown_entities_and_mounted_turrets_are_not_held_items() {
    let cases: &[(&str, &str, &[&str], &str)] = &[
        (
            "grenade.f1.deployed",
            "assets/prefabs/weapons/f1 grenade/grenade.f1.deployed.prefab",
            &["TimedExplosive", "Model"],
            "projectile",
        ),
        (
            "grenade.supplysignal.deployed",
            "assets/prefabs/tools/supply signal/grenade.supplysignal.deployed.prefab",
            &["SupplySignal"],
            "projectile",
        ),
        (
            "grenade.smoke.deployed",
            "assets/prefabs/tools/smoke grenade/grenade.smoke.deployed.prefab",
            &["SmokeGrenade"],
            "projectile",
        ),
        (
            "grenade.molotov.deployed",
            "assets/prefabs/weapons/molotov cocktail/grenade.molotov.deployed.prefab",
            &["FlameExplosive"],
            "projectile",
        ),
        (
            "50cal.base.entity",
            "assets/content/vehicles/boats/ptboat/turrets/50cal/entities/50cal.base.entity.prefab",
            &["BaseProjectile", "Model"],
            "vehicle",
        ),
        (
            "ak47u.entity",
            "assets/prefabs/weapons/ak47u/ak47u.entity.prefab",
            &["BaseProjectile", "Model"],
            "excluded",
        ),
    ];
    for (name, path, components, expected) in cases.iter().copied() {
        assert_eq!(
            render_category(name, path, &strings(components)).as_str(),
            expected,
            "{name}"
        );
    }
}
