//! Generic entity components: identity, transform, parent, flags, skin,
//! building, lock, IO, and resource.

use serde::{Deserialize, Serialize};

use crate::contract::{ContractError, EntityKey, F32, IoSlot, Req, U64Str};

use super::{
    Component, ComponentContext, check_reference, check_safe, ordered_links, sweep_opt_str,
};

/// Transform coordinate space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum TransformSpace {
    /// World-space position.
    World,
    /// Parent-local position.
    ParentLocal,
    /// Space is not verified.
    Unverified,
}

/// Recorded position source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum PositionSource {
    /// Recorder movement translation.
    PlayerTick,
    /// Remote entity translation.
    EntityPosition,
    /// Alternate base-entity translation.
    BaseEntity,
}

/// Recorded rotation source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum RotationSource {
    /// Remote entity rotation.
    EntityPosition,
    /// Alternate base-entity rotation.
    BaseEntity,
}

/// Network identity component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct NetworkComponent {
    /// Prefab ID when known.
    pub(crate) prefab_id: Req<u32>,
    /// Network group when known.
    pub(crate) group: Req<u32>,
}

/// Entity transform component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct TransformComponent {
    /// Native game-space position in metres; omitted components are zero.
    pub(crate) position: Req<[Option<F32>; 3]>,
    /// Raw native rotation triple, not a quaternion; omitted components are zero.
    pub(crate) rotation: Req<[Option<F32>; 3]>,
    /// Coordinate space of the position.
    pub(crate) space: TransformSpace,
    /// Recorded position source.
    pub(crate) position_source: Req<PositionSource>,
    /// Recorded rotation source.
    pub(crate) rotation_source: Req<RotationSource>,
    /// Recorder movement segment, derived by the normalizer; always present.
    pub(crate) segment: u64,
    /// Segment discontinuity flag, derived by the normalizer; always present.
    pub(crate) discontinuity: bool,
}

/// Parent link component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ParentComponent {
    /// Raw parent network ID.
    pub(crate) network_id: Req<U64Str>,
    /// Resolved parent lifetime.
    pub(crate) entity: Req<EntityKey>,
    /// Parent bone index.
    pub(crate) bone: Req<u32>,
}

/// Raw signed flag masks component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct FlagsComponent {
    /// Raw entity flag mask.
    pub(crate) entity: Req<i32>,
    /// Raw player flag mask.
    pub(crate) player: Req<i32>,
}

/// Skin component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SkinComponent {
    /// Skin ID.
    pub(crate) id: U64Str,
}

/// Building grade component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct BuildingComponent {
    /// Model ID when known.
    pub(crate) model_id: Req<U64Str>,
    /// Building grade when known.
    pub(crate) grade: Req<i32>,
    /// Demolition flag when known.
    pub(crate) being_demolished: Req<bool>,
}

/// Lock state component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[expect(clippy::struct_field_names, reason = "JSON contract names")]
pub(crate) struct LockComponent {
    /// True when the lock has a code.
    pub(crate) has_code: Req<bool>,
    /// True when the lock has a guest code.
    pub(crate) has_guest_code: Req<bool>,
    /// True when a player holds authorization.
    pub(crate) has_auth: Req<bool>,
    /// True when a guest holds authorization.
    pub(crate) has_guest_auth: Req<bool>,
}

/// Wired IO slots component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct IoComponent {
    /// Input slots, strictly increasing by slot index.
    pub(crate) inputs: Vec<IoSlot>,
    /// Output slots, strictly increasing by slot index.
    pub(crate) outputs: Vec<IoSlot>,
}

/// Resource stage component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ResourceComponent {
    /// Resource stage.
    pub(crate) stage: Req<i32>,
    /// Resource health.
    pub(crate) health: Req<F32>,
}

impl Component for NetworkComponent {}
impl Component for TransformComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        match (&self.position.0, &self.position_source.0) {
            (None, Some(_)) => {
                return Err(ContractError::missing(
                    path,
                    "position source requires a value",
                ));
            }
            (Some(_), None) => {
                return Err(ContractError::missing(path, "position requires a source"));
            }
            _ => {}
        }
        match (&self.rotation.0, &self.rotation_source.0) {
            (None, Some(_)) => {
                return Err(ContractError::missing(
                    path,
                    "rotation source requires a value",
                ));
            }
            (Some(_), None) => {
                return Err(ContractError::missing(path, "rotation requires a source"));
            }
            _ => {}
        }
        check_safe(self.segment, path)
    }
}
impl Component for ParentComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        check_reference(self.network_id.0.map(|v| v.0), self.entity.0.as_ref(), path)
    }
    ordered_links! {
        0: network_id => entity,
    }
}
impl Component for FlagsComponent {}
impl Component for SkinComponent {}
impl Component for BuildingComponent {}
impl Component for LockComponent {}
impl Component for IoComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        for direction in [&self.inputs, &self.outputs] {
            let mut previous: Option<u64> = None;
            for slot in direction {
                check_safe(slot.slot, path)?;
                if let Some(last) = previous
                    && slot.slot <= last
                {
                    return Err(ContractError::conflict(
                        path,
                        "IO slots must be unique and increasing",
                    ));
                }
                previous = Some(slot.slot);
                check_reference(
                    slot.connected_id.0.map(|v| v.0),
                    slot.connected_entity.0.as_ref(),
                    path,
                )?;
            }
        }
        Ok(())
    }
    fn sweep(&self, path: &str) -> Result<(), ContractError> {
        for slot in self.inputs.iter().chain(self.outputs.iter()) {
            sweep_opt_str(&slot.nice_name, path)?;
        }
        Ok(())
    }
    const HAS_LINK: bool = true;
    fn visit_links(&self, f: &mut impl FnMut(&Req<EntityKey>)) {
        for slot in self.inputs.iter().chain(self.outputs.iter()) {
            f(&slot.connected_entity);
        }
    }
    fn visit_links_mut(&mut self, f: &mut impl FnMut(u64, &mut Req<EntityKey>, u64, bool)) {
        for (output, slots) in [(false, &mut self.inputs), (true, &mut self.outputs)] {
            for slot in slots.iter_mut() {
                let raw = slot.connected_id.0.map_or(0, |v| v.0);
                let slot_id = slot.slot;
                f(raw, &mut slot.connected_entity, slot_id, output);
            }
        }
    }
    fn set_link(&mut self, slot: u64, output: bool, resolved: Option<EntityKey>) -> bool {
        for (out_flag, slots) in [(false, &mut self.inputs), (true, &mut self.outputs)] {
            if out_flag != output {
                continue;
            }
            for entry in slots.iter_mut() {
                if entry.slot == slot && entry.connected_entity.0 != resolved {
                    entry.connected_entity = Req(resolved);
                    return true;
                }
            }
        }
        false
    }
}
impl Component for ResourceComponent {}
