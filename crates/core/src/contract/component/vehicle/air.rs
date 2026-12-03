//! Airborne vehicle components: helicopters, attack-heli links, cargo plane, and balloon.

use serde::{Deserialize, Serialize};

use crate::contract::{ContractError, EntityKey, F32, Req, U64Str};

use super::super::{Component, ComponentContext, check_reference, ordered_links};

/// Helicopter rotors component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct HelicopterComponent {
    /// Tilt rotation; omitted components are zero.
    pub(crate) tilt_rot: Req<[Option<F32>; 3]>,
    /// Left gun rotation; omitted components are zero.
    pub(crate) left_gun_rot: Req<[Option<F32>; 3]>,
    /// Right gun rotation; omitted components are zero.
    pub(crate) right_gun_rot: Req<[Option<F32>; 3]>,
    /// Spotlight direction; omitted components are zero.
    pub(crate) spotlight_dir: Req<[Option<F32>; 3]>,
    /// Raw partial health values.
    pub(crate) weak_spot_healths: Vec<F32>,
}

impl Component for HelicopterComponent {}

/// Hot air balloon component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct HotAirBalloonComponent {
    /// Inflation amount; raw value, unit unverified.
    pub(crate) inflation_amount: Req<F32>,
    /// Balloon velocity; omitted components are zero.
    pub(crate) velocity: Req<[Option<F32>; 3]>,
    /// Time since the last blast; raw value, unit unverified.
    pub(crate) since_last_blast: Req<F32>,
}

impl Component for HotAirBalloonComponent {}

/// Minicopter fuel and attitude component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct MiniCopterComponent {
    /// Raw fuel storage network ID.
    pub(crate) fuel_storage_id: Req<U64Str>,
    /// Resolved fuel storage lifetime.
    pub(crate) fuel_storage_entity: Req<EntityKey>,
    /// Fuel fraction.
    pub(crate) fuel_fraction: Req<F32>,
    /// Pitch value; raw value, unit unverified.
    pub(crate) pitch: Req<F32>,
    /// Roll value; raw value, unit unverified.
    pub(crate) roll: Req<F32>,
    /// Yaw value; raw value, unit unverified.
    pub(crate) yaw: Req<F32>,
}

impl Component for MiniCopterComponent {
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

/// Attack helicopter links component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct AttackHeliComponent {
    /// Raw turret network ID.
    pub(crate) turret_id: Req<U64Str>,
    /// Resolved turret lifetime.
    pub(crate) turret_entity: Req<EntityKey>,
    /// Raw rockets network ID.
    pub(crate) rockets_id: Req<U64Str>,
    /// Resolved rockets lifetime.
    pub(crate) rockets_entity: Req<EntityKey>,
}

impl Component for AttackHeliComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        for (raw, resolved) in [
            (&self.turret_id, &self.turret_entity),
            (&self.rockets_id, &self.rockets_entity),
        ] {
            check_reference(raw.0.map(|v| v.0), resolved.0.as_ref(), path)?;
        }
        Ok(())
    }
    ordered_links! {
        0: turret_id => turret_entity,
        1: rockets_id => rockets_entity,
    }
}

/// Attack helicopter turret component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct AttackHeliTurretComponent {
    /// Raw clip ammunition count; no range check.
    pub(crate) clip_ammo: Req<i32>,
    /// Raw total ammunition count; no range check.
    pub(crate) total_ammo: Req<i32>,
    /// Game gun state value; meaning unverified.
    pub(crate) gun_state: Req<i32>,
    /// Horizontal rotation; raw value, unit unverified.
    pub(crate) x_rot: Req<F32>,
    /// Vertical rotation; raw value, unit unverified.
    pub(crate) y_rot: Req<F32>,
    /// Raw held entity network ID.
    pub(crate) held_entity_id: Req<U64Str>,
    /// Resolved held entity lifetime.
    pub(crate) held_entity: Req<EntityKey>,
}

impl Component for AttackHeliTurretComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        check_reference(
            self.held_entity_id.0.map(|v| v.0),
            self.held_entity.0.as_ref(),
            path,
        )
    }
    ordered_links! {
        0: held_entity_id => held_entity,
    }
}

/// Attack helicopter rockets component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct AttackHeliRocketsComponent {
    /// Total ammunition.
    pub(crate) total_ammo: Req<i32>,
    /// Rockets fired since reload.
    pub(crate) rockets_since_reload: Req<i32>,
    /// Flare flag.
    pub(crate) has_flares: Req<bool>,
    /// Ammunition item ID.
    pub(crate) ammo_item_id: Req<i32>,
    /// Preferred ammunition type.
    pub(crate) preferred_ammo_type: Req<i32>,
}

impl Component for AttackHeliRocketsComponent {}

/// Cargo plane route component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct CargoPlaneComponent {
    /// Route start position; omitted components are zero.
    pub(crate) start_pos: Req<[Option<F32>; 3]>,
    /// Route end position; omitted components are zero.
    pub(crate) end_pos: Req<[Option<F32>; 3]>,
    /// Seconds to take.
    pub(crate) seconds_to_take: Req<F32>,
    /// Seconds taken.
    pub(crate) seconds_taken: Req<F32>,
    /// Drop flag.
    pub(crate) dropped: Req<bool>,
    /// Drop position; omitted components are zero.
    pub(crate) drop_position: Req<[Option<F32>; 3]>,
}

impl Component for CargoPlaneComponent {}
