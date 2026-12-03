//! Siege components: SAM sites, MLRS, catapults, ballistas, and battering rams.

use serde::{Deserialize, Serialize};

use crate::contract::{ContractError, EntityKey, F32, Magazine, Req, U64Str};

use super::{Component, ComponentContext, check_reference, ordered_links};

/// SAM site aim component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct SamSiteComponent {
    /// Aim direction; omitted components are zero.
    pub(crate) aim_dir: Req<[Option<F32>; 3]>,
}

/// MLRS targeting component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct MlrsComponent {
    /// Target position; omitted components are zero.
    pub(crate) target_pos: Req<[Option<F32>; 3]>,
    /// Current hit position; omitted components are zero.
    pub(crate) cur_hit_pos: Req<[Option<F32>; 3]>,
    /// Raw rocket storage network ID.
    pub(crate) rocket_storage_id: Req<U64Str>,
    /// Resolved rocket storage lifetime.
    pub(crate) rocket_storage_entity: Req<EntityKey>,
    /// Raw dashboard storage network ID.
    pub(crate) dashboard_storage_id: Req<U64Str>,
    /// Resolved dashboard storage lifetime.
    pub(crate) dashboard_storage_entity: Req<EntityKey>,
    /// Ammunition count.
    pub(crate) ammo_count: Req<u32>,
}

/// Catapult ammo component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct CatapultComponent {
    /// Raw ammo storage network ID.
    pub(crate) ammo_storage_id: Req<U64Str>,
    /// Resolved ammo storage lifetime.
    pub(crate) ammo_storage_entity: Req<EntityKey>,
    /// Reload progress; raw value, unit unverified.
    pub(crate) reload_progress: Req<F32>,
    /// Ammunition type.
    pub(crate) ammo_type: Req<i32>,
}

/// Ballista gun link component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct BallistaComponent {
    /// Raw gun network ID.
    pub(crate) gun_id: Req<U64Str>,
    /// Resolved gun lifetime.
    pub(crate) gun_entity: Req<EntityKey>,
}

/// Ballista gun magazine component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct BallistaGunComponent {
    /// Gun magazine.
    pub(crate) magazine: Req<Magazine>,
    /// Reload progress; raw value, unit unverified.
    pub(crate) reload_progress: Req<F32>,
    /// Aim direction; omitted components are zero.
    pub(crate) aim_dir: Req<[Option<F32>; 3]>,
}

/// Battering ram component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct BatteringRamComponent {
    /// Raw fuel storage network ID.
    pub(crate) fuel_storage_id: Req<U64Str>,
    /// Resolved fuel storage lifetime.
    pub(crate) fuel_storage_entity: Req<EntityKey>,
    /// Raw head network ID.
    pub(crate) head_id: Req<U64Str>,
    /// Resolved head lifetime.
    pub(crate) head_entity: Req<EntityKey>,
    /// Steering input.
    pub(crate) steer_input: Req<F32>,
    /// Drive wheel velocity.
    pub(crate) drive_wheel_vel: Req<F32>,
    /// Throttle input.
    pub(crate) throttle_input: Req<F32>,
    /// Brake input.
    pub(crate) brake_input: Req<F32>,
    /// Fuel fraction.
    pub(crate) fuel_fraction: Req<F32>,
    /// Door angle; raw value, unit unverified.
    pub(crate) door_angle: Req<F32>,
    /// Ram time; raw value, unit unverified.
    pub(crate) time: Req<F32>,
}

impl Component for SamSiteComponent {}
impl Component for MlrsComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        for (raw, resolved) in [
            (&self.rocket_storage_id, &self.rocket_storage_entity),
            (&self.dashboard_storage_id, &self.dashboard_storage_entity),
        ] {
            check_reference(raw.0.map(|v| v.0), resolved.0.as_ref(), path)?;
        }
        Ok(())
    }
    ordered_links! {
        0: rocket_storage_id => rocket_storage_entity,
        1: dashboard_storage_id => dashboard_storage_entity,
    }
}
impl Component for CatapultComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        check_reference(
            self.ammo_storage_id.0.map(|v| v.0),
            self.ammo_storage_entity.0.as_ref(),
            path,
        )
    }
    ordered_links! {
        0: ammo_storage_id => ammo_storage_entity,
    }
}
impl Component for BallistaComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        check_reference(self.gun_id.0.map(|v| v.0), self.gun_entity.0.as_ref(), path)
    }
    ordered_links! {
        0: gun_id => gun_entity,
    }
}
impl Component for BallistaGunComponent {}
impl Component for BatteringRamComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        for (raw, resolved) in [
            (&self.fuel_storage_id, &self.fuel_storage_entity),
            (&self.head_id, &self.head_entity),
        ] {
            check_reference(raw.0.map(|v| v.0), resolved.0.as_ref(), path)?;
        }
        Ok(())
    }
    ordered_links! {
        0: fuel_storage_id => fuel_storage_entity,
        1: head_id => head_entity,
    }
}
