//! Land vehicle components: cars, bikes, trains, campers, engines, and lifts.

use serde::{Deserialize, Serialize};

use crate::contract::{ContractError, EntityKey, F32, Req, U64Str};

use super::super::{Component, ComponentContext, check_reference, ordered_links, sweep_opt_str};

/// Modular vehicle component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModularVehicleComponent {
    /// Editable flag.
    pub(crate) editable: Req<bool>,
}

impl Component for ModularVehicleComponent {}

/// Modular car component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ModularCarComponent {
    /// Steering angle; raw value, unit unverified.
    pub(crate) steer_angle: Req<F32>,
    /// Drive wheel velocity.
    pub(crate) drive_wheel_vel: Req<F32>,
    /// Throttle input.
    pub(crate) throttle_input: Req<F32>,
    /// Brake input.
    pub(crate) brake_input: Req<F32>,
    /// Raw fuel storage network ID.
    pub(crate) fuel_storage_id: Req<U64Str>,
    /// Resolved fuel storage lifetime.
    pub(crate) fuel_storage_entity: Req<EntityKey>,
    /// Fuel fraction.
    pub(crate) fuel_fraction: Req<F32>,
    /// Lock flag.
    pub(crate) has_lock: Req<bool>,
    /// Lock code.
    pub(crate) lock_code: Req<String>,
    /// Whitelisted user IDs; Steam IDs when the game supplies them, unverified.
    pub(crate) whitelist_users: Vec<U64Str>,
}

impl Component for ModularCarComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        check_reference(
            self.fuel_storage_id.0.map(|v| v.0),
            self.fuel_storage_entity.0.as_ref(),
            path,
        )
    }
    fn sweep(&self, path: &str) -> Result<(), ContractError> {
        sweep_opt_str(&self.lock_code, path)
    }
    ordered_links! {
        0: fuel_storage_id => fuel_storage_entity,
    }
}

/// Engine storage boosts component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct EngineStorageComponent {
    /// True when the engine storage accepts fuel.
    pub(crate) is_usable: Req<bool>,
    /// Raw acceleration boost multiplier; unit unverified.
    pub(crate) acceleration_boost: Req<F32>,
    /// Raw top speed boost multiplier; unit unverified.
    pub(crate) top_speed_boost: Req<F32>,
    /// Raw fuel economy boost multiplier; unit unverified.
    pub(crate) fuel_economy_boost: Req<F32>,
}

impl Component for EngineStorageComponent {}

/// Vehicle module socket component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct VehicleModuleComponent {
    /// Socket index.
    pub(crate) socket_index: Req<i32>,
}

impl Component for VehicleModuleComponent {}

/// Train engine component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct TrainEngineComponent {
    /// Throttle setting.
    pub(crate) throttle_setting: Req<i32>,
    /// Raw fuel storage network ID.
    pub(crate) fuel_storage_id: Req<U64Str>,
    /// Resolved fuel storage lifetime.
    pub(crate) fuel_storage_entity: Req<EntityKey>,
}

impl Component for TrainEngineComponent {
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

/// Base train couplings component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct BaseTrainComponent {
    /// Train time; raw value, unit unverified.
    pub(crate) time: Req<F32>,
    /// Front bogie yaw rotation; raw value, unit unverified.
    pub(crate) front_bogie_y_rot: Req<F32>,
    /// Rear bogie yaw rotation; raw value, unit unverified.
    pub(crate) rear_bogie_y_rot: Req<F32>,
    /// Raw front coupling network ID.
    pub(crate) front_coupling_id: Req<U64Str>,
    /// Resolved front coupling lifetime.
    pub(crate) front_coupling_entity: Req<EntityKey>,
    /// Front coupling orientation flag.
    pub(crate) front_coupling_to_front: Req<bool>,
    /// Raw rear coupling network ID.
    pub(crate) rear_coupling_id: Req<U64Str>,
    /// Resolved rear coupling lifetime.
    pub(crate) rear_coupling_entity: Req<EntityKey>,
    /// Rear coupling orientation flag.
    pub(crate) rear_coupling_to_front: Req<bool>,
    /// Loot type index.
    pub(crate) loot_type_index: Req<i32>,
    /// Loot percent; raw value, unit unverified.
    pub(crate) loot_percent: Req<F32>,
    /// Raw item storage network ID.
    pub(crate) item_storage_id: Req<U64Str>,
    /// Resolved item storage lifetime.
    pub(crate) item_storage_entity: Req<EntityKey>,
}

impl Component for BaseTrainComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        for (raw, resolved) in [
            (&self.front_coupling_id, &self.front_coupling_entity),
            (&self.rear_coupling_id, &self.rear_coupling_entity),
            (&self.item_storage_id, &self.item_storage_entity),
        ] {
            check_reference(raw.0.map(|v| v.0), resolved.0.as_ref(), path)?;
        }
        Ok(())
    }
    ordered_links! {
        0: front_coupling_id => front_coupling_entity,
        1: rear_coupling_id => rear_coupling_entity,
        2: item_storage_id => item_storage_entity,
    }
}

/// Snowmobile component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct SnowmobileComponent {
    /// Steering input.
    pub(crate) steer_input: Req<F32>,
    /// Drive wheel velocity.
    pub(crate) drive_wheel_vel: Req<F32>,
    /// Throttle input.
    pub(crate) throttle_input: Req<F32>,
    /// Brake input.
    pub(crate) brake_input: Req<F32>,
    /// Raw storage network ID.
    pub(crate) storage_id: Req<U64Str>,
    /// Resolved storage lifetime.
    pub(crate) storage_entity: Req<EntityKey>,
    /// Raw fuel storage network ID.
    pub(crate) fuel_storage_id: Req<U64Str>,
    /// Resolved fuel storage lifetime.
    pub(crate) fuel_storage_entity: Req<EntityKey>,
    /// Fuel fraction.
    pub(crate) fuel_fraction: Req<F32>,
}

impl Component for SnowmobileComponent {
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

/// Diesel engine component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct DieselEngineComponent {
    /// Fuel time; raw value, unit unverified.
    pub(crate) fuel_time: Req<F32>,
    /// Starter player ID; a Steam ID when the game supplies one, unverified.
    pub(crate) started_by_player_id: Req<U64Str>,
}

impl Component for DieselEngineComponent {}

/// Bike component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct BikeComponent {
    /// Steering input.
    pub(crate) steer_input: Req<F32>,
    /// Drive wheel velocity.
    pub(crate) drive_wheel_vel: Req<F32>,
    /// Throttle input.
    pub(crate) throttle_input: Req<F32>,
    /// Brake input.
    pub(crate) brake_input: Req<F32>,
    /// Raw storage network ID.
    pub(crate) storage_id: Req<U64Str>,
    /// Resolved storage lifetime.
    pub(crate) storage_entity: Req<EntityKey>,
    /// Raw fuel storage network ID.
    pub(crate) fuel_storage_id: Req<U64Str>,
    /// Resolved fuel storage lifetime.
    pub(crate) fuel_storage_entity: Req<EntityKey>,
    /// Fuel fraction.
    pub(crate) fuel_fraction: Req<F32>,
    /// Sidecar angle; raw value, unit unverified.
    pub(crate) sidecar_angle: Req<F32>,
    /// Bike time; raw value, unit unverified.
    pub(crate) time: Req<F32>,
}

impl Component for BikeComponent {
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

/// Small engine component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct SmallEngineComponent {
    /// Raw fuel storage network ID.
    pub(crate) fuel_storage_id: Req<U64Str>,
    /// Resolved fuel storage lifetime.
    pub(crate) fuel_storage_entity: Req<EntityKey>,
}

impl Component for SmallEngineComponent {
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

/// Steering wheel lock component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct SteeringWheelComponent {
    /// Lock flag.
    pub(crate) has_lock: Req<bool>,
    /// Lock code.
    pub(crate) lock_code: Req<String>,
}

impl Component for SteeringWheelComponent {
    fn sweep(&self, path: &str) -> Result<(), ContractError> {
        sweep_opt_str(&self.lock_code, path)
    }
}

/// Vehicle lift occupancy component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct VehicleLiftComponent {
    /// Platform occupancy flag.
    pub(crate) platform_is_occupied: Req<bool>,
    /// Editable occupant flag.
    pub(crate) editable_occupant: Req<bool>,
    /// Driveable occupant flag.
    pub(crate) driveable_occupant: Req<bool>,
    /// Occupant lock state.
    pub(crate) occupant_lock_state: Req<i32>,
}

impl Component for VehicleLiftComponent {}

/// Sleeping bag camper seat component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct SleepingBagCamperComponent {
    /// Raw seat network ID.
    pub(crate) seat_id: Req<U64Str>,
    /// Resolved seat lifetime.
    pub(crate) seat_entity: Req<EntityKey>,
}

impl Component for SleepingBagCamperComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        check_reference(
            self.seat_id.0.map(|v| v.0),
            self.seat_entity.0.as_ref(),
            path,
        )
    }
    ordered_links! {
        0: seat_id => seat_entity,
    }
}

/// Camper module links component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct CamperModuleComponent {
    /// Raw BBQ network ID.
    pub(crate) bbq_id: Req<U64Str>,
    /// Resolved BBQ lifetime.
    pub(crate) bbq_entity: Req<EntityKey>,
    /// Raw locker network ID.
    pub(crate) locker_id: Req<U64Str>,
    /// Resolved locker lifetime.
    pub(crate) locker_entity: Req<EntityKey>,
    /// Raw storage network ID.
    pub(crate) storage_id: Req<U64Str>,
    /// Resolved storage lifetime.
    pub(crate) storage_entity: Req<EntityKey>,
}

impl Component for CamperModuleComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        for (raw, resolved) in [
            (&self.bbq_id, &self.bbq_entity),
            (&self.locker_id, &self.locker_entity),
            (&self.storage_id, &self.storage_entity),
        ] {
            check_reference(raw.0.map(|v| v.0), resolved.0.as_ref(), path)?;
        }
        Ok(())
    }
    ordered_links! {
        0: bbq_id => bbq_entity,
        1: locker_id => locker_entity,
        2: storage_id => storage_entity,
    }
}
