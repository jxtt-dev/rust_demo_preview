//! Watercraft components: boats, submarine, and diver propulsion vehicle.

use serde::{Deserialize, Serialize};

use crate::contract::{ContractError, EntityKey, F32, Req, U64Str};

use super::super::{Component, ComponentContext, check_reference, ordered_links, sweep_opt_str};

/// Motor boat storage component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct MotorBoatComponent {
    /// Raw storage network ID.
    pub(crate) storage_id: Req<U64Str>,
    /// Resolved storage lifetime.
    pub(crate) storage_entity: Req<EntityKey>,
    /// Raw fuel storage network ID.
    pub(crate) fuel_storage_id: Req<U64Str>,
    /// Resolved fuel storage lifetime.
    pub(crate) fuel_storage_entity: Req<EntityKey>,
}

impl Component for MotorBoatComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        for (raw, resolved) in [
            (&self.storage_id, &self.storage_entity),
            (&self.fuel_storage_id, &self.fuel_storage_entity),
        ] {
            check_reference(raw.0.map(|v| v.0), resolved.0.as_ref(), path)?;
        }
        Ok(())
    }
    ordered_links! {
        0: storage_id => storage_entity,
        1: fuel_storage_id => fuel_storage_entity,
    }
}

/// Submarine component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct SubmarineComponent {
    /// Throttle value; raw value, unit unverified.
    pub(crate) throttle: Req<F32>,
    /// Vertical input; raw value, unit unverified.
    pub(crate) up_down: Req<F32>,
    /// Rudder value; raw value, unit unverified.
    pub(crate) rudder: Req<F32>,
    /// Raw fuel storage network ID.
    pub(crate) fuel_storage_id: Req<U64Str>,
    /// Resolved fuel storage lifetime.
    pub(crate) fuel_storage_entity: Req<EntityKey>,
    /// Fuel amount; raw value, unit unverified.
    pub(crate) fuel_amount: Req<F32>,
    /// Raw torpedo storage network ID.
    pub(crate) torpedo_storage_id: Req<U64Str>,
    /// Resolved torpedo storage lifetime.
    pub(crate) torpedo_storage_entity: Req<EntityKey>,
    /// Oxygen value; raw value, unit unverified.
    pub(crate) oxygen: Req<F32>,
    /// Raw item storage network ID.
    pub(crate) item_storage_id: Req<U64Str>,
    /// Resolved item storage lifetime.
    pub(crate) item_storage_entity: Req<EntityKey>,
}

impl Component for SubmarineComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        for (raw, resolved) in [
            (&self.fuel_storage_id, &self.fuel_storage_entity),
            (&self.torpedo_storage_id, &self.torpedo_storage_entity),
            (&self.item_storage_id, &self.item_storage_entity),
        ] {
            check_reference(raw.0.map(|v| v.0), resolved.0.as_ref(), path)?;
        }
        Ok(())
    }
    ordered_links! {
        0: fuel_storage_id => fuel_storage_entity,
        1: torpedo_storage_id => torpedo_storage_entity,
        2: item_storage_id => item_storage_entity,
    }
}

/// Base boat drift component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct BaseBoatComponent {
    /// Shore drift timer value; raw value, unit unverified.
    pub(crate) shore_drift_timer_value: Req<F32>,
}

impl Component for BaseBoatComponent {}

/// Player boat component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct PlayerBoatComponent {
    /// Boat size; raw values, unit unverified.
    pub(crate) size: Req<[Option<F32>; 3]>,
    /// Lock flag.
    pub(crate) has_lock: Req<bool>,
    /// Lock code.
    pub(crate) lock_code: Req<String>,
    /// Whitelisted user IDs; Steam IDs when the game supplies them, unverified.
    pub(crate) whitelist_users: Vec<U64Str>,
    /// Last edit local position; omitted components are zero.
    pub(crate) last_edit_local_pos: Req<[Option<F32>; 3]>,
    /// Last edit local rotation; omitted components are zero.
    pub(crate) last_edit_local_rot: Req<[Option<F32>; 3]>,
    /// Time since last use; raw value, unit unverified.
    pub(crate) time_since_last_used: Req<F32>,
}

impl Component for PlayerBoatComponent {
    fn sweep(&self, path: &str) -> Result<(), ContractError> {
        sweep_opt_str(&self.lock_code, path)
    }
}

/// Diver propulsion vehicle component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[expect(clippy::struct_field_names, reason = "JSON contract names")]
pub(crate) struct DiverPropulsionVehicleComponent {
    /// Raw fuel storage network ID.
    pub(crate) fuel_storage_id: Req<U64Str>,
    /// Resolved fuel storage lifetime.
    pub(crate) fuel_storage_entity: Req<EntityKey>,
    /// Fuel amount as a signed count, unlike `submarine.fuelAmount`.
    pub(crate) fuel_amount: Req<i32>,
    /// Fuel ticks.
    pub(crate) fuel_ticks: Req<i32>,
}

impl Component for DiverPropulsionVehicleComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        check_reference(
            self.fuel_storage_id.0.map(|v| v.0),
            self.fuel_storage_entity.0.as_ref(),
            path,
        )
    }
    ordered_links! {
        0: fuel_storage_id => fuel_storage_entity,
    }
}
