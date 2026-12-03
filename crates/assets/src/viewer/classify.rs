//! Render category of a prefab, from its pinned path, name, and components.
//!
//! The component and path lists name the classes that the game uses for each
//! kind of prefab. A test checks that every listed component occurs in the
//! pinned prefab snapshot.

use std::path::Path;

/// Projectile component names, matched against prefab components.
pub(super) const PROJECTILES: &[&str] = &[
    "Projectile",
    "TimedExplosive",
    "DudTimedExplosive",
    "SmokeGrenade",
    "SupplySignal",
    "TorpedoServerProjectile",
    "MLRSServerProjectile",
    "SeekingServerProjectile",
    "FlameExplosive",
];

/// Component names of prefabs that are held in a player hand.
///
/// The pinned prefab snapshot has no `HeldEntity` component, so this uses the
/// held-item behaviour classes. Mounted turrets carry `BaseProjectile`, so
/// that shared component is not listed.
pub(super) const HELD_ITEMS: &[&str] = &[
    "BaseLauncher",
    "BaseMelee",
    "GrenadeWeapon",
    "LiquidWeapon",
    "MolotovCocktail",
    "SnowballGun",
    "ThrownWeapon",
];

/// Vehicle component names, matched against prefab components.
pub(super) const VEHICLES: &[&str] = &[
    "RidableHorse",
    "Bike",
    "BasicCar",
    "ModularCar",
    "RHIB",
    "MotorRowboat",
    "Tugboat",
    "PTBoat",
    "Minicopter",
    "HotAirBalloon",
    "Snowmobile",
    "MLRS",
    "BaseSubmarine",
    "SubmarineDuo",
    "TrainEngine",
    "TrainCar",
    "Catapult",
    "Ballista",
    "BatteringRam",
    "SiegeTower",
    "MagnetCrane",
    "DiverPropulsionVehicle",
    "AttackHelicopter",
    "PatrolHelicopter",
    "CH47Helicopter",
    "CargoPlane",
    "PlayerBoat",
    "BaseVehicleModule",
    "VehicleModuleEngine",
    "VehicleModuleCamper",
];

/// Lowercase prefab path prefixes that hold deployable pieces.
pub(super) const DEPLOYABLE_PREFIXES: &[&str] = &[
    "assets/prefabs/building/",
    "assets/prefabs/building boat/",
    "assets/prefabs/deployable/",
    "assets/prefabs/locks/",
    "assets/prefabs/misc/",
    "assets/prefabs/npc/autoturret/",
    "assets/prefabs/npc/sam_site_turret/",
];

/// Lowercase prefab path parts that hold no visible model.
const NON_MODEL_PARTS: &[&str] = &["/effects/", "/fx/", "/sound/"];

/// True when a prefab name carries an item/model suffix that is never rendered.
fn has_model_suffix(name: &str) -> bool {
    let ext = Path::new(name).extension().and_then(|ext| ext.to_str());
    ext.is_some_and(|ext| {
        ext.eq_ignore_ascii_case("item")
            || ext.eq_ignore_ascii_case("worldmodel")
            || ext.eq_ignore_ascii_case("viewmodel")
    })
}

/// Visual scope of a prefab. [`RenderCategory::as_str`] is the value the viewer reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RenderCategory {
    /// Local player model.
    Player,
    /// Building block model.
    Building,
    /// Projectile model.
    Projectile,
    /// Vehicle model.
    Vehicle,
    /// Deployable model.
    Deployable,
    /// Prefab that is not rendered.
    Excluded,
    /// No prefab metadata: the viewer category for a missing catalog entry.
    ///
    /// The classifier never returns this value; it exists so that a catalog
    /// with the viewer's `unknown` category can be read.
    Unknown,
}

impl RenderCategory {
    /// Lowercase category name, for tests. The serde rename writes the same value.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Player => "player",
            Self::Building => "building",
            Self::Projectile => "projectile",
            Self::Vehicle => "vehicle",
            Self::Deployable => "deployable",
            Self::Excluded => "excluded",
            Self::Unknown => "unknown",
        }
    }
}

/// Visual kind of a prefab that the viewer treats specially.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PrefabKind {
    /// Static map decor.
    Decor,
    /// A door, gate, or hatch with hinge geometry.
    Door,
    /// A keypad or key lock that sits on a door.
    Lock,
    /// No special kind.
    None,
}

/// Components of prefabs that open like a door.
const DOOR_COMPONENTS: &[&str] = &["Door", "Gate", "LegacyShelterDoor"];
/// Components of keypads and key locks.
const LOCK_COMPONENTS: &[&str] = &["CodeLock", "DigitSendCodeLock", "KeyLock"];
/// Hatch prefab paths that also open like a door.
///
/// The `.workshop` hatch variants carry no `Door` component in the pinned
/// snapshot, so their path selects them.
const HATCH_PATHS: &[&str] = &["/floor.ladder.hatch", "/floor.triangle.ladder.hatch"];

/// Visual kind of a prefab from its pinned id, path, and components.
#[must_use]
pub(crate) fn prefab_kind(prefab_id: u32, path: &str, components: &[String]) -> PrefabKind {
    let has = |names: &[&str]| {
        components
            .iter()
            .any(|component| names.contains(&component.as_str()))
    };
    if has(DOOR_COMPONENTS) {
        return PrefabKind::Door;
    }
    if has(LOCK_COMPONENTS) {
        return PrefabKind::Lock;
    }
    if demo_parser_core::terrain::is_decor_prefab(prefab_id) {
        return PrefabKind::Decor;
    }
    let lowered = path.to_lowercase();
    if HATCH_PATHS.iter().any(|hatch| lowered.contains(hatch)) {
        return PrefabKind::Door;
    }
    PrefabKind::None
}

/// Visual scope of a prefab from its pinned path and components.
#[must_use]
pub(crate) fn render_category(name: &str, path: &str, components: &[String]) -> RenderCategory {
    use RenderCategory::{Building, Deployable, Excluded, Player, Projectile, Vehicle};
    let lowered = path.to_lowercase();
    let lowered_name = name.to_lowercase();
    if lowered == "assets/prefabs/player/player.prefab"
        && components.iter().any(|c| c == "BasePlayer")
    {
        return Player;
    }
    if components
        .iter()
        .any(|c| c == "BuildingBlock" || c == "BoatBuildingBlock")
    {
        return Building;
    }
    if lowered_name.ends_with("marker") || NON_MODEL_PARTS.iter().any(|part| lowered.contains(part))
    {
        return Excluded;
    }
    if components.is_empty() || has_model_suffix(name) {
        return Excluded;
    }
    if components.iter().any(|c| HELD_ITEMS.contains(&c.as_str())) {
        return Excluded;
    }
    if components.iter().any(|c| c == "BoatConstructionSkin") {
        return Excluded;
    }
    if components.iter().any(|c| PROJECTILES.contains(&c.as_str())) {
        return Projectile;
    }
    let vehicle_component = components.iter().any(|c| VEHICLES.contains(&c.as_str()));
    let module_entity = lowered.starts_with("assets/content/vehicles/modularcar/module_entities/");
    let content_vehicle = lowered.starts_with("assets/content/vehicles/")
        && !lowered.contains("/subents/")
        && (components.iter().any(|c| c == "Model") || lowered_name.ends_with(".entity"));
    if vehicle_component || module_entity || content_vehicle {
        return Vehicle;
    }
    if [
        "/vehicles/",
        "/vehicle/",
        "/ghostships/",
        "/hot air balloon/",
        "/drone/",
        "/npc/m2bradley/",
        "/npc/scientist/",
    ]
    .iter()
    .any(|word| lowered.contains(word))
        || components.iter().any(|c| c == "BasePlayer")
        || lowered.starts_with("assets/rust.ai/")
    {
        return Excluded;
    }
    if DEPLOYABLE_PREFIXES
        .iter()
        .any(|prefix| lowered.starts_with(prefix))
    {
        return Deployable;
    }
    Excluded
}
