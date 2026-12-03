//! Weapon components: held entities, projectiles, explosives, melee, gun mods,
//! and mounted weapons.

use serde::{Deserialize, Serialize};

use crate::contract::{ContractError, EntityKey, F32, ItemUid, Magazine, Req, U64Str};

use super::{Component, ComponentContext, check_reference, ordered_links};

/// Held-entity item binding component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct HeldEntityComponent {
    /// Held entity item UID.
    pub(crate) item_uid: Req<ItemUid>,
}

/// Projectile magazine component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct BaseProjectileComponent {
    /// Primary magazine.
    pub(crate) primary_magazine: Req<Magazine>,
}

/// Dud explosive fuse component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct DudExplosiveComponent {
    /// Fuse time left; raw seconds on an unverified elapsed basis.
    pub(crate) fuse_time_left: Req<F32>,
}

/// Mounted weapon ammo component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct MountedWeaponComponent {
    /// Ammunition item definition ID; no range check.
    pub(crate) ammo_item_id: Req<i32>,
    /// Raw ammunition stack count; no range check.
    pub(crate) ammo_stack_size: Req<i32>,
}

/// Gun weapon modification component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct GunWeaponModComponent {
    /// Zoom level.
    pub(crate) zoom_level: Req<i32>,
}

/// Melee throwing flags component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct BaseMeleeComponent {
    /// Throwable-as-projectile flag.
    pub(crate) can_throw_as_projectile: Req<bool>,
    /// Only-throwable flag.
    pub(crate) only_throw_as_projectile: Req<bool>,
}

/// Timed explosive placement component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct TimedExplosiveComponent {
    /// Raw parent network ID, resolved like `parent.networkId`.
    pub(crate) parent_id: Req<U64Str>,
    /// Resolved parent lifetime.
    pub(crate) parent_entity: Req<EntityKey>,
    /// Placement position; omitted components are zero.
    pub(crate) position: Req<[Option<F32>; 3]>,
    /// Placement normal; omitted components are zero.
    pub(crate) normal: Req<[Option<F32>; 3]>,
    /// RF trigger flag.
    pub(crate) rf_on: Req<bool>,
    /// RF frequency.
    pub(crate) rf_frequency: Req<i32>,
    /// Creator player ID; a Steam ID when the game supplies one, unverified.
    pub(crate) creator_id: Req<U64Str>,
}

impl Component for HeldEntityComponent {}
impl Component for BaseProjectileComponent {}
impl Component for DudExplosiveComponent {}
impl Component for MountedWeaponComponent {}
impl Component for GunWeaponModComponent {}
impl Component for BaseMeleeComponent {}
impl Component for TimedExplosiveComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        check_reference(
            self.parent_id.0.map(|v| v.0),
            self.parent_entity.0.as_ref(),
            path,
        )
    }
    ordered_links! {
        0: parent_id => parent_entity,
    }
}
