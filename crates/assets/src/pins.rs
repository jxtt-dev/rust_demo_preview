//! Pinned revisions, hashes, and static asset tables.
//!
//! Holds every pinned constant for viewer assets: revisions, size caps,
//! content hashes, grade and skin tokens, building templates, and aliases.
//! `crates/core/data/README.md` has the pin update checklist.

/// GitHub repo holding the pinned GLB assets.
///
/// The pinned commits resolve in this mirror.
pub(crate) const ASSET_REPO: &str = "jxtt-dev/RustRelay.Assets";
/// Pinned asset commit of [`ASSET_REPO`].
///
/// `demo_viewer/src/scene/assets.ts` pins the same value, and a test checks it.
pub(crate) const ASSET_COMMIT: &str = "494242bdeae941e3389b34a819c514aae2cf39f8";
/// Catalog revision written into `catalog.json` and checked by `check_assets`.
///
/// The value is `rustrelay-<commit>-p10-1`. The trailing `p10-1` is part of the
/// pinned string: keep it when only the commit changes.
pub(crate) const ASSET_REVISION: &str = "rustrelay-494242bdeae941e3389b34a819c514aae2cf39f8-p10-1";
/// Maximum bytes accepted for the GitHub tree listing.
pub(crate) const TREE_LIMIT: u64 = 32 * 1024 * 1024;
/// Maximum bytes accepted for one GLB file.
pub(crate) const MODEL_LIMIT: u64 = 64 * 1024 * 1024;
/// Maximum bytes accepted for the prefabs/entities metadata snapshots.
pub(crate) const METADATA_LIMIT: u64 = 4 * 1024 * 1024;
/// Maximum bytes accepted for the items metadata snapshot.
pub(crate) const ITEMS_LIMIT: u64 = 2 * 1024 * 1024;

/// SHA-256 of the pinned `entities.json` snapshot.
pub(crate) const ENTITIES_SHA256: &str =
    "aa4ff7e893e0da43c13ec72d676b60eaf6417b766a86f40defcfdf5482007ace";
/// SHA-256 of the pinned `prefabs.json` snapshot.
pub(crate) const PREFABS_SHA256: &str =
    "ec76023b144246a4011c659b4e8a33b841041741516ce9e5461c1349088249e0";
/// SHA-256 of the pinned `items.json` snapshot.
pub(crate) const ITEMS_SHA256: &str =
    "ef6720ef623a6eb15aa63c032f665ae4be2da5707d9def3fc54849ccce005422";

/// Building grade tokens keyed by grade index.
///
/// The game reports a grade index; the GLB stem of a building uses the token.
pub(crate) const GRADES: &[(u8, &str)] = &[
    (0, "twig"),
    (1, "wood"),
    (2, "stone"),
    (3, "metal"),
    (4, "toptier"),
];

/// Building skin tokens keyed by skin id.
///
/// The game reports a skin item id; the GLB stem of a building uses the token.
pub(crate) const SKINS: &[(&str, &str)] = &[
    ("10220", "adobe"),
    ("10221", "container"),
    ("10223", "brick"),
    ("10225", "brutalist"),
    ("10232", "frontier"),
    ("10326", "jungle"),
    ("10430", "spacestation"),
    ("10472", "crypt"),
];

/// Building piece name to GLB stem templates (`{g}` is the grade/skin token).
///
/// The stems follow the pinned GLB tree of [`ASSET_REPO`].
pub(crate) const BUILDINGS: &[(&str, &[&str])] = &[
    ("wall", &["wall.{g}.full", "wall.{g}.full_a"]),
    ("wall.half", &["wall.half.{g}", "wall.half.{g}_variant_a"]),
    ("wall.low", &["wall.low.{g}", "wall.low.{g}_variant_a"]),
    (
        "wall.window",
        &["wall.window.{g}", "wall.window.{g}_variant_a"],
    ),
    (
        "wall.doorway",
        &["wall.doorway.{g}", "wall.doorway.{g}_variant_a"],
    ),
    ("wall.frame", &["wall.frame.{g}"]),
    ("foundation", &["foundation.{g}"]),
    ("foundation.triangle", &["foundation.triangle.{g}"]),
    ("foundation.steps", &["foundation.steps.{g}"]),
    (
        "floor",
        &["floor.{g}", "floor.{g}.inside", "floor.{g}_variant_a"],
    ),
    ("floor.frame", &["floor.frame.{g}"]),
    (
        "floor.triangle",
        &[
            "floor.triangle.{g}",
            "floor.triangle.{g}.inside",
            "floor.triangle.{g}_variant_a",
        ],
    ),
    (
        "floor.triangle.frame",
        &["floor.triangle.{g}.frame", "floor.triangle.frame.{g}"],
    ),
    ("ramp", &["ramp.75.{g}"]),
    ("roof", &["roof.{g}.full", "roof.{g}.full_a"]),
    ("roof.triangle", &["roof.triangle.{g}.up"]),
    ("block.stair.ushape", &["block.stair.ushape.{g}"]),
    ("block.stair.lshape", &["block.stair.lshape.{g}"]),
    ("block.stair.spiral", &["block.stair.spiral.{g}"]),
    (
        "block.stair.spiral.triangle",
        &["stairs.triangle.spiral.{g}"],
    ),
];

/// Directory overrides for stair building pieces.
///
/// The pinned tree puts stairs in their own directory, not below the piece name.
pub(crate) const BUILDING_DIRS: &[(&str, &str)] = &[
    ("block.stair.ushape", "stairs.u"),
    ("block.stair.lshape", "stairs.l"),
    ("block.stair.spiral", "stairs.spiral"),
    ("block.stair.spiral.triangle", "stairs.spiral.triangle"),
];

/// Boat building block prefab ids to pinned wood GLB paths.
///
/// The pinned boat hull is the only boat model set, so the wood grade is used.
pub(crate) const BOAT_BUILDINGS: &[(&str, &str)] = &[
    (
        "2311084464",
        "assets/prefabs/Building Boat/wall/wall.wood.full.glb",
    ),
    (
        "4147664966",
        "assets/prefabs/Building Boat/floor/floor.wood.glb",
    ),
    (
        "3257300756",
        "assets/prefabs/Building Boat/floor.triangle/floor.triangle.wood.glb",
    ),
    (
        "1540660144",
        "assets/prefabs/Building Boat/hull.square/hull_square.wood.glb",
    ),
    (
        "1135344307",
        "assets/prefabs/Building Boat/hull.triangle/hull.triangle.wood.glb",
    ),
    (
        "3455931685",
        "assets/prefabs/Building Boat/wall.doorway/wall.doorway.wood.glb",
    ),
    (
        "1917587024",
        "assets/prefabs/Building Boat/wall.window/wall.window.wood.glb",
    ),
    (
        "2935390716",
        "assets/prefabs/Building Boat/wall.low.canon/wall.low.canon.wood.glb",
    ),
    (
        "2643585856",
        "assets/prefabs/Building Boat/stair/stair.wood.glb",
    ),
    (
        "490033073",
        "assets/prefabs/Building Boat/wall.low/wall.low.wood.glb",
    ),
    (
        "4182822890",
        "assets/prefabs/Building Boat/floor.frame.triangle/floor.frame.triangle.wood.glb",
    ),
    (
        "3170835094",
        "assets/prefabs/Building Boat/wall.low.barrier/wall.low.barrier.wood.glb",
    ),
    (
        "1453514694",
        "assets/prefabs/Building Boat/floor.frame/floor.frame.wood.glb",
    ),
];

/// Prefab name to pinned alias GLB path (relative to `assets/prefabs/`).
///
/// An alias names a model whose stem differs from the prefab name.
pub(crate) const ALIASES: &[(&str, &str)] = &[
    ("sofaseat", "Deployable/Sofa/sofa.deployed.glb"),
    ("rocket_heli", "Ammo/Rocket/rocket_basic.glb"),
    ("rocket_heli_airburst", "Ammo/Rocket/rocket_basic.glb"),
    ("rocket_heli_napalm", "Ammo/Rocket/rocket_basic.glb"),
    (
        "scientist2.grenade.smoke.deployed",
        "Tools/Smoke Grenade/grenade.smoke.deployed.glb",
    ),
    (
        "scientist2.grenade.f1.deployed",
        "Weapons/F1 Grenade/grenade.f1.deployed.glb",
    ),
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::*;

    fn crate_file(relative: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
        std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
    }

    fn prefabs() -> crate::viewer::PrefabFile {
        crate::viewer::embedded_prefabs().expect("embedded prefabs load")
    }

    #[test]
    fn every_alias_key_is_in_the_pinned_snapshot() {
        let prefabs = prefabs();
        let names: BTreeSet<&str> = prefabs
            .prefabs
            .values()
            .map(|prefab| prefab.name.as_str())
            .collect();
        for (name, path) in ALIASES {
            assert!(names.contains(name), "alias {name} ({path}) has no prefab");
        }
    }

    #[test]
    fn every_boat_building_id_is_in_the_pinned_snapshot() {
        let prefabs = prefabs();
        for (id, path) in BOAT_BUILDINGS {
            let prefab = prefabs
                .prefabs
                .get(*id)
                .unwrap_or_else(|| panic!("boat prefab {id} ({path}) is missing"));
            assert!(
                prefab.components.iter().any(|c| c == "BoatBuildingBlock"),
                "prefab {id} is not a boat building block"
            );
        }
        for (id, prefab) in &prefabs.prefabs {
            if prefab.components.iter().any(|c| c == "BoatBuildingBlock") {
                assert!(
                    BOAT_BUILDINGS.iter().any(|(pinned, _)| *pinned == id),
                    "boat prefab {id} is not in BOAT_BUILDINGS"
                );
            }
        }
    }

    #[test]
    fn every_building_and_directory_name_is_in_the_pinned_snapshot() {
        let prefabs = prefabs();
        let names: BTreeSet<&str> = prefabs
            .prefabs
            .values()
            .map(|prefab| prefab.name.as_str())
            .collect();
        for (name, _) in BUILDINGS {
            assert!(names.contains(name), "building {name} has no prefab");
        }
        for (name, _) in BUILDING_DIRS {
            assert!(names.contains(name), "stair directory {name} has no prefab");
            assert!(
                BUILDINGS.iter().any(|(piece, _)| piece == name),
                "stair directory {name} has no building template"
            );
        }
        for (id, prefab) in &prefabs.prefabs {
            if prefab.components.iter().any(|c| c == "BuildingBlock") {
                assert!(
                    BUILDINGS.iter().any(|(name, _)| *name == prefab.name),
                    "building prefab {} ({id}) is not in BUILDINGS",
                    prefab.name
                );
            }
        }
    }

    #[test]
    fn core_decor_ids_are_pinned_decor_prefabs() {
        let prefabs = prefabs();
        for id in demo_parser_core::terrain::decor_prefab_ids() {
            let prefab = prefabs
                .prefabs
                .get(&id.to_string())
                .unwrap_or_else(|| panic!("decor prefab {id} is missing"));
            assert!(
                prefab
                    .path
                    .to_lowercase()
                    .starts_with("assets/bundled/prefabs/autospawn/decor/"),
                "decor prefab {id} has path {}",
                prefab.path
            );
        }
    }

    #[test]
    fn catalog_revisions_are_prefixes_of_the_pinned_digests() {
        let prefabs = format!(
            "carbon-{}-{}",
            &ENTITIES_SHA256[..12],
            &PREFABS_SHA256[..12]
        );
        assert_eq!(demo_parser_core::catalog::CATALOG_REVISION, prefabs);
        let items = format!("carbon-items-{}", &ITEMS_SHA256[..8]);
        assert_eq!(demo_parser_core::catalog::ITEM_CATALOG_REVISION, items);
    }

    #[test]
    fn asset_commit_matches_the_viewer() {
        assert_eq!(ASSET_COMMIT.len(), 40);
        assert!(
            ASSET_COMMIT.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "{ASSET_COMMIT}"
        );
        assert!(
            ASSET_REVISION.starts_with(&format!("rustrelay-{ASSET_COMMIT}")),
            "{ASSET_REVISION}"
        );
        let viewer = crate_file("../../demo_viewer/src/scene/assets.ts");
        let expected = format!("const OFFICIAL_REVISION = '{ASSET_COMMIT}';");
        assert!(viewer.contains(&expected), "viewer pin is {expected}");
    }
}
