//! Rideable mount components: seats, horses, and mounted-entity links.

use serde::{Deserialize, Serialize};

use crate::contract::{
    Container, ContractError, EntityKey, F32, Modifier, MountPoint, Req, U64Str,
};

use super::super::{Component, ComponentContext, check_reference, ordered_links, sweep_opt_str};

/// Vehicle mount points component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct BaseVehicleComponent {
    /// Vehicle mount points: seats or attachment slots, not occupants.
    pub(crate) mount_points: Vec<MountPoint>,
}

impl Component for BaseVehicleComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        let mut seats = rustc_hash::FxHashSet::default();
        for point in &self.mount_points {
            match point.index.0 {
                Some(index) if index < 0 => {
                    return Err(ContractError::range(
                        path,
                        "mount index must be non-negative",
                    ));
                }
                Some(index) => {
                    if !seats.insert(index) {
                        return Err(ContractError::conflict(path, "duplicate mount index"));
                    }
                }
                None => {
                    if point.mountable_entity.0.is_some() {
                        return Err(ContractError::conflict(
                            path,
                            "resolved mount requires a seat index",
                        ));
                    }
                }
            }
            check_reference(
                point.mountable_id.0.map(|v| v.0),
                point.mountable_entity.0.as_ref(),
                path,
            )?;
        }
        Ok(())
    }
    const HAS_LINK: bool = true;
    fn visit_links(&self, f: &mut impl FnMut(&Req<EntityKey>)) {
        for point in &self.mount_points {
            f(&point.mountable_entity);
        }
    }
    fn visit_links_mut(&mut self, f: &mut impl FnMut(u64, &mut Req<EntityKey>, u64, bool)) {
        for point in &mut self.mount_points {
            let Some(slot) = mount_slot(point) else {
                continue;
            };
            let raw = point.mountable_id.0.map_or(0, |value| value.0);
            f(raw, &mut point.mountable_entity, slot, false);
        }
    }
    fn set_link(&mut self, slot: u64, _output: bool, resolved: Option<EntityKey>) -> bool {
        let mut changed = false;
        for point in &mut self.mount_points {
            if mount_slot(point) == Some(slot) && point.mountable_entity.0 != resolved {
                point.mountable_entity = Req(resolved);
                changed = true;
            }
        }
        changed
    }
}

/// Seat index as a link slot; an absent index has no link.
fn mount_slot(point: &MountPoint) -> Option<u64> {
    point.index.0.and_then(|index| u64::try_from(index).ok())
}

/// Horse state component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct HorseComponent {
    /// Stamina value.
    pub(crate) stamina: Req<F32>,
    /// Maximum stamina value.
    pub(crate) max_stamina: Req<F32>,
    /// Gait value.
    pub(crate) gait: Req<i32>,
    /// Equipment speed modifier.
    pub(crate) equipment_speed_mod: Req<F32>,
    /// Breed index.
    pub(crate) breed_index: Req<i32>,
    /// Raw tow entity network ID.
    pub(crate) tow_entity_id: Req<U64Str>,
    /// Resolved tow entity lifetime.
    pub(crate) tow_entity: Req<EntityKey>,
    /// Equipment container; only its text fields are checked.
    pub(crate) equipment_container: Req<Container>,
    /// Storage container; only its text fields are checked.
    pub(crate) storage_container: Req<Container>,
    /// Storage slot count.
    pub(crate) num_storage_slots: Req<i32>,
    /// Raw leading-player network ID.
    pub(crate) player_leading_id: Req<U64Str>,
    /// Resolved leading-player lifetime.
    pub(crate) player_leading_entity: Req<EntityKey>,
    /// Modifier list.
    pub(crate) modifiers: Vec<Modifier>,
}

impl Component for HorseComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        check_reference(
            self.tow_entity_id.0.map(|v| v.0),
            self.tow_entity.0.as_ref(),
            path,
        )?;
        check_reference(
            self.player_leading_id.0.map(|v| v.0),
            self.player_leading_entity.0.as_ref(),
            path,
        )
    }
    fn sweep(&self, path: &str) -> Result<(), ContractError> {
        for container in [
            self.equipment_container.0.as_ref(),
            self.storage_container.0.as_ref(),
        ]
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
    ordered_links! {
        0: tow_entity_id => tow_entity,
        1: player_leading_id => player_leading_entity,
    }
}

/// Mountable occupant link component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct BaseMountableComponent {
    /// Raw mounted network ID.
    pub(crate) mounted_id: Req<U64Str>,
    /// Resolved mounted lifetime.
    pub(crate) mounted_entity: Req<EntityKey>,
}

impl Component for BaseMountableComponent {
    fn validate(&self, path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        check_reference(
            self.mounted_id.0.map(|v| v.0),
            self.mounted_entity.0.as_ref(),
            path,
        )
    }
    ordered_links! {
        0: mounted_id => mounted_entity,
    }
}
