//! Player components: identity, affiliation, combat, inventory, metabolism,
//! model state, held item, equipment, progression, and misc.

use serde::{Deserialize, Serialize};

use crate::contract::{
    Container, ContractError, EntityKey, F32, I64Str, ItemUid, Req, SteamId, U64Str,
};

use super::{Component, ComponentContext, check_reference, ordered_links, sweep_opt_str};

/// Player identity component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct PlayerComponent {
    /// Player Steam ID when known; `null` while the identity is pending.
    pub(crate) steam_id: Req<SteamId>,
    /// Current display name when known.
    pub(crate) name: Req<String>,
}

/// Clan and team affiliation component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct AffiliationComponent {
    /// Signed clan ID when known.
    pub(crate) clan_id: Req<I64Str>,
    /// Team ID when known.
    pub(crate) team_id: Req<U64Str>,
}

/// Health and combat state component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct CombatComponent {
    /// Combat state when known.
    pub(crate) state: Req<i32>,
    /// Health when known.
    pub(crate) health: Req<F32>,
    /// Maximum health when known.
    pub(crate) max_health: Req<F32>,
    /// Maximum health override when known.
    pub(crate) max_health_override: Req<F32>,
}

/// Three-container inventory component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InventoryComponent {
    /// Main container; item UIDs are unique across the inventory and slots are
    /// unique inside the container.
    pub(crate) main: Req<Container>,
    /// Belt container; item UIDs are unique across the inventory and slots are
    /// unique inside the container.
    pub(crate) belt: Req<Container>,
    /// Wear container; item UIDs are unique across the inventory and slots are
    /// unique inside the container.
    pub(crate) wear: Req<Container>,
}

/// Metabolism values component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct MetabolismComponent {
    pub(crate) health: Req<F32>,
    pub(crate) calories: Req<F32>,
    pub(crate) hydration: Req<F32>,
    pub(crate) heartrate: Req<F32>,
    pub(crate) temperature: Req<F32>,
    pub(crate) poison: Req<F32>,
    pub(crate) radiation_level: Req<F32>,
    pub(crate) wetness: Req<F32>,
    /// Dirtyness value; the game spelling is kept as the JSON key.
    pub(crate) dirtyness: Req<F32>,
    pub(crate) oxygen: Req<F32>,
    pub(crate) bleeding: Req<F32>,
    pub(crate) radiation_poisoning: Req<F32>,
    pub(crate) comfort: Req<F32>,
    pub(crate) pending_health: Req<F32>,
    /// Bitmask of changed values; bit positions are unverified.
    pub(crate) changed_mask: Req<u32>,
}

/// Model state component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ModelStateComponent {
    /// Water level.
    pub(crate) water_level: Req<F32>,
    /// Raw look direction vector; omitted components are zero.
    pub(crate) look_dir: Req<[Option<F32>; 3]>,
    /// Model flags.
    pub(crate) flags: Req<i32>,
    /// Pose type.
    pub(crate) pose_type: Req<i32>,
    /// Raw inherited velocity; omitted components are zero.
    pub(crate) velocity: Req<[Option<F32>; 3]>,
    /// Ladder type.
    pub(crate) ladder_type: Req<i32>,
}

/// Held item UID component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct HeldItemComponent {
    /// Held item UID, not a network ID.
    pub(crate) item_uid: Req<ItemUid>,
}

/// Mounted equipment component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct EquipmentComponent {
    /// Raw mounted network ID.
    pub(crate) mounted_id: Req<U64Str>,
    /// Resolved mounted lifetime.
    pub(crate) mounted_entity: Req<EntityKey>,
    /// Underwear selection.
    pub(crate) underwear: Req<u32>,
    /// Respawn ID.
    pub(crate) respawn_id: Req<String>,
}

/// Progression counts component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[expect(clippy::struct_field_names, reason = "JSON contract names")]
pub(crate) struct ProgressionComponent {
    /// Bag count.
    pub(crate) bag_count: Req<i32>,
    /// Shelter count.
    pub(crate) shelter_count: Req<i32>,
    /// BBS count; the abbreviation is the game field name.
    pub(crate) bbs_count: Req<i32>,
}

/// Miscellaneous mortar cooldown component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct MiscComponent {
    /// Raw mortar cooldown value; unit unverified.
    pub(crate) mortar_cooldown: Req<F32>,
}

impl Component for PlayerComponent {
    fn sweep(&self, path: &str) -> Result<(), ContractError> {
        sweep_opt_str(&self.name, path)
    }
}
impl Component for AffiliationComponent {}
impl Component for CombatComponent {}
impl Component for InventoryComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        check_inventory(self, path)
    }
    fn sweep(&self, path: &str) -> Result<(), ContractError> {
        for container in [&self.main.0, &self.belt.0, &self.wear.0]
            .into_iter()
            .flatten()
        {
            for item in &container.items {
                sweep_opt_str(&item.shortname, path)?;
                sweep_opt_str(&item.display_name, path)?;
            }
        }
        Ok(())
    }
}
impl Component for MetabolismComponent {}
impl Component for ModelStateComponent {}
impl Component for HeldItemComponent {}
impl Component for EquipmentComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        check_reference(
            self.mounted_id.0.map(|v| v.0),
            self.mounted_entity.0.as_ref(),
            path,
        )
    }
    fn sweep(&self, path: &str) -> Result<(), ContractError> {
        sweep_opt_str(&self.respawn_id, path)
    }
    ordered_links! {
        0: mounted_id => mounted_entity,
    }
}
impl Component for ProgressionComponent {}
impl Component for MiscComponent {}

fn check_container(container: &Container, path: &str) -> Result<(), ContractError> {
    let mut slots = rustc_hash::FxHashSet::default();
    for item in &container.items {
        if let Some(slot) = item.slot.0
            && !slots.insert(slot)
        {
            return Err(ContractError::conflict(path, "duplicate inventory slot"));
        }
    }
    Ok(())
}

fn check_inventory(inventory: &InventoryComponent, path: &str) -> Result<(), ContractError> {
    let containers = [
        ("main", inventory.main.0.as_ref()),
        ("belt", inventory.belt.0.as_ref()),
        ("wear", inventory.wear.0.as_ref()),
    ];
    let mut uids = rustc_hash::FxHashSet::default();
    for (name, container) in containers {
        let Some(container) = container else {
            continue;
        };
        check_container(container, &format!("{path}.{name}"))?;
        for item in &container.items {
            if let Some(uid) = item.uid.0
                && !uids.insert(uid.0)
            {
                return Err(ContractError::conflict(
                    &format!("{path}.{name}"),
                    "duplicate inventory item UID",
                ));
            }
        }
    }
    Ok(())
}
