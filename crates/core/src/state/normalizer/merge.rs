//! Partial-to-component replacements.
//!
//! An entity packet is a full snapshot. A partial type is built from the fields
//! the packet carried; omitted fields become `null`/default. A present but empty
//! sub-message clears the known component. A component the packet omitted is
//! cleared by `decode::entity::entity_clear_list`.

use crate::contract::{ComponentMap, ComponentName, Req};
use crate::decode::{PartialCombat, PartialComponents, PartialFlags, PartialMetabolism};

/// Drops a buffered value for a component that the packet cleared.
pub(super) fn clear_partial(entry: &mut PartialComponents, name: ComponentName) {
    entry.clear_component(name);
}

/// Records a clear only when the component is currently known.
pub(super) fn push_clear(old: &ComponentMap, clear: &mut Vec<ComponentName>, name: ComponentName) {
    if old.has(name) && !clear.contains(&name) {
        clear.push(name);
    }
}

pub(super) fn merge_parent_field(
    old: &ComponentMap,
    supplied: &mut PartialComponents,
    replacements: &mut ComponentMap,
    clear: &mut Vec<ComponentName>,
) {
    let Some(update) = supplied.parent.take() else {
        return;
    };
    let network_id = update.network_id.value();
    let bone = update.bone.value();
    if network_id.is_none() && bone.is_none() {
        push_clear(old, clear, ComponentName::Parent);
        return;
    }
    replacements.parent = Some(crate::contract::ParentComponent {
        network_id: Req(network_id),
        entity: Req::null(),
        bone: Req(bone),
    });
}

pub(super) fn merge_flags_field(
    old: &ComponentMap,
    supplied: &mut PartialComponents,
    replacements: &mut ComponentMap,
    clear: &mut Vec<ComponentName>,
) {
    let Some(update) = supplied.flags.take() else {
        return;
    };
    merge_partial_flags(old, &update, replacements, clear);
}

pub(super) fn merge_partial_flags(
    old: &ComponentMap,
    update: &PartialFlags,
    replacements: &mut ComponentMap,
    clear: &mut Vec<ComponentName>,
) {
    if update.entity.is_none() && update.player.is_none() {
        push_clear(old, clear, ComponentName::Flags);
        return;
    }
    replacements.flags = Some(crate::contract::FlagsComponent {
        entity: Req(update.entity),
        player: Req(update.player),
    });
}

pub(super) fn merge_combat_field(
    old: &ComponentMap,
    supplied: &mut PartialComponents,
    replacements: &mut ComponentMap,
    clear: &mut Vec<ComponentName>,
) {
    let Some(update) = supplied.combat.take() else {
        return;
    };
    merge_partial_combat(old, &update, replacements, clear);
}

pub(super) fn merge_partial_combat(
    old: &ComponentMap,
    update: &PartialCombat,
    replacements: &mut ComponentMap,
    clear: &mut Vec<ComponentName>,
) {
    if update.state.is_none()
        && update.health.is_absent()
        && update.max_health.is_none()
        && update.max_health_override.is_none()
    {
        push_clear(old, clear, ComponentName::Combat);
        return;
    }
    replacements.combat = Some(crate::contract::CombatComponent {
        state: Req(update.state),
        health: Req(update.health.value()),
        max_health: Req(update.max_health),
        max_health_override: Req(update.max_health_override),
    });
}

pub(super) fn merge_metabolism_field(
    old: &ComponentMap,
    supplied: &mut PartialComponents,
    replacements: &mut ComponentMap,
    clear: &mut Vec<ComponentName>,
) {
    let Some(update) = supplied.metabolism.take() else {
        return;
    };
    merge_partial_metabolism(old, &update, replacements, clear);
}

pub(super) fn merge_partial_metabolism(
    old: &ComponentMap,
    update: &PartialMetabolism,
    replacements: &mut ComponentMap,
    clear: &mut Vec<ComponentName>,
) {
    // One field list drives both the replacement and the all-null check, so a
    // new field cannot be added to only one of them.
    macro_rules! merge_metabolism {
        ($($field:ident),* $(,)?) => {{
            let merged = crate::contract::MetabolismComponent {
                $( $field: Req(update.$field), )*
            };
            let all_null = true $( && merged.$field.0.is_none() )*;
            if all_null {
                push_clear(old, clear, ComponentName::Metabolism);
                return;
            }
            replacements.metabolism = Some(Box::new(merged));
        }};
    }
    merge_metabolism!(
        health,
        calories,
        hydration,
        heartrate,
        temperature,
        poison,
        radiation_level,
        wetness,
        dirtyness,
        oxygen,
        bleeding,
        radiation_poisoning,
        comfort,
        pending_health,
        changed_mask,
    );
}

pub(super) fn parent_boundary(
    old: &ComponentMap,
    changed: &mut ComponentMap,
    clear: &[ComponentName],
) {
    if clear.contains(&ComponentName::Transform) {
        return;
    }
    let Some(previous) = old.transform.as_ref() else {
        return;
    };
    let parent_changed = clear.contains(&ComponentName::Parent)
        || changed.parent.is_some() && changed.parent != old.parent;
    if !parent_changed {
        return;
    }
    let mut transform = changed
        .transform
        .clone()
        .unwrap_or_else(|| previous.clone());
    transform.segment = transform.segment.max(previous.segment.saturating_add(1));
    transform.discontinuity = true;
    changed.transform = Some(transform);
}

impl PartialComponents {
    /// Fills gaps in this component set from a buffered set.
    pub(super) fn merge_from(&mut self, other: &Self) {
        self.merge_whole_from(other);
        self.merge_transform_partial(other);
        if other.parent.is_some() && self.parent.is_none() {
            self.parent.clone_from(&other.parent);
        }
        if other.flags.is_some() && self.flags.is_none() {
            self.flags.clone_from(&other.flags);
        }
        if other.combat.is_some() && self.combat.is_none() {
            self.combat.clone_from(&other.combat);
        }
        if other.metabolism.is_some() && self.metabolism.is_none() {
            self.metabolism.clone_from(&other.metabolism);
        }
        if other.inventory.is_some() && self.inventory.is_none() {
            self.inventory.clone_from(&other.inventory);
        }
    }

    fn merge_transform_partial(&mut self, other: &Self) {
        let Some(other_transform) = &other.transform else {
            return;
        };
        let Some(own) = self.transform.as_mut() else {
            self.transform = Some(other_transform.clone());
            return;
        };
        if own.position.is_none() {
            own.position = other_transform.position;
        }
        if own.rotation.is_none() {
            own.rotation = other_transform.rotation;
        }
        if own.position_source.is_none() {
            own.position_source = other_transform.position_source;
        }
        if own.rotation_source.is_none() {
            own.rotation_source = other_transform.rotation_source;
        }
        if own.space.is_none() {
            own.space = other_transform.space;
        }
    }

    /// Merges a buffered set into a supplied set and drops the buffer.
    ///
    /// The supplied (newer) observation wins. A buffered component fills only
    /// a component the newer observation did not carry at all. Movement
    /// transform fields are the exception: a position or tick sample carries a
    /// subset of the transform, so its absent fields fill from the buffer.
    pub(super) fn merge_into(self, target: &mut Self) {
        target.merge_from(&self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{CombatComponent, F32, FlagsComponent, U64Str};
    use crate::decode::{
        PartialFlags, PartialInventory, PartialParent, PartialTransform, Supplied,
    };

    fn finite(value: f32) -> F32 {
        F32::new(value).expect("float literal is finite")
    }

    #[test]
    fn merge_from_fills_only_absent_transform_fields() {
        let position = Some([finite(1.0), finite(2.0), finite(3.0)].map(Some));
        let mut target = PartialComponents {
            transform: Some(PartialTransform {
                position,
                rotation: None,
                ..Default::default()
            }),
            ..Default::default()
        };
        let other = PartialComponents {
            transform: Some(PartialTransform {
                position: Some([finite(9.0), finite(9.0), finite(9.0)].map(Some)),
                rotation: Some([F32::ZERO, F32::ZERO, F32::ZERO].map(Some)),
                ..Default::default()
            }),
            ..Default::default()
        };
        target.merge_from(&other);
        let merged = target.transform.expect("transform stays");
        assert_eq!(
            merged
                .position
                .expect("position stays")
                .map(|value| value.map(F32::get)),
            [1.0, 2.0, 3.0].map(Some)
        );
        assert!(
            merged.rotation.is_some(),
            "absent rotation fills from pending"
        );
    }

    #[test]
    fn merge_from_keeps_supplied_discrete_partials() {
        let mut target = PartialComponents {
            parent: Some(PartialParent {
                network_id: Supplied::Value(U64Str(1)),
                bone: Supplied::Absent,
            }),
            ..Default::default()
        };
        let other = PartialComponents {
            parent: Some(PartialParent {
                network_id: Supplied::Value(U64Str(2)),
                bone: Supplied::Absent,
            }),
            flags: Some(PartialFlags {
                entity: Some(3),
                player: None,
            }),
            ..Default::default()
        };
        target.merge_from(&other);
        assert_eq!(
            target
                .parent
                .as_ref()
                .expect("parent stays")
                .network_id
                .value(),
            Some(U64Str(1))
        );
        assert_eq!(target.flags.as_ref().expect("flags fill").entity, Some(3));
    }

    #[test]
    fn combat_replaces_fields_instead_of_keeping_known_values() {
        let old = ComponentMap {
            combat: Some(CombatComponent {
                state: Req(Some(1)),
                health: Req(Some(finite(50.0))),
                max_health: Req(Some(finite(100.0))),
                max_health_override: Req(None),
            }),
            ..Default::default()
        };
        let update = PartialCombat {
            state: None,
            health: Supplied::Value(finite(80.0)),
            max_health: None,
            max_health_override: None,
        };
        let mut replacements = ComponentMap::default();
        let mut clear = Vec::new();
        merge_partial_combat(&old, &update, &mut replacements, &mut clear);
        let combat = replacements.combat.expect("combat replaces");
        assert_eq!(combat.state.0, None, "an omitted state is null");
        assert_eq!(combat.health.0.map(F32::get), Some(80.0));
        assert_eq!(combat.max_health.0, None, "an omitted maximum is null");
        assert_eq!(clear, Vec::new());
    }

    #[test]
    fn an_empty_combat_sub_message_clears_the_known_combat() {
        let old = ComponentMap {
            combat: Some(CombatComponent {
                state: Req(Some(1)),
                health: Req(Some(finite(50.0))),
                max_health: Req(Some(finite(100.0))),
                max_health_override: Req(None),
            }),
            ..Default::default()
        };
        let mut replacements = ComponentMap::default();
        let mut clear = Vec::new();
        merge_partial_combat(
            &old,
            &PartialCombat::default(),
            &mut replacements,
            &mut clear,
        );
        assert!(replacements.combat.is_none());
        assert_eq!(clear, vec![ComponentName::Combat]);
    }

    #[test]
    fn parent_merge_replaces_the_bone() {
        let old = ComponentMap {
            parent: Some(crate::contract::ParentComponent {
                network_id: Req(Some(U64Str(20))),
                entity: Req::null(),
                bone: Req(Some(7)),
            }),
            ..Default::default()
        };
        let mut supplied = PartialComponents {
            parent: Some(PartialParent {
                network_id: Supplied::Value(U64Str(20)),
                bone: Supplied::Absent,
            }),
            ..Default::default()
        };
        let mut replacements = ComponentMap::default();
        let mut clear = Vec::new();
        merge_parent_field(&old, &mut supplied, &mut replacements, &mut clear);
        let parent = replacements.parent.expect("parent replaces");
        assert_eq!(parent.network_id.0, Some(U64Str(20)));
        assert_eq!(parent.bone.0, None, "an omitted bone is null");
    }

    #[test]
    fn an_empty_parent_message_clears_the_known_parent() {
        let old = ComponentMap {
            parent: Some(crate::contract::ParentComponent {
                network_id: Req(Some(U64Str(20))),
                entity: Req::null(),
                bone: Req(Some(7)),
            }),
            ..Default::default()
        };
        let mut supplied = PartialComponents {
            parent: Some(PartialParent::default()),
            ..Default::default()
        };
        let mut replacements = ComponentMap::default();
        let mut clear = Vec::new();
        merge_parent_field(&old, &mut supplied, &mut replacements, &mut clear);
        assert!(replacements.parent.is_none());
        assert_eq!(clear, vec![ComponentName::Parent]);
    }

    #[test]
    fn flags_merge_nulls_the_omitted_mask_and_clears_an_empty_component() {
        let old = ComponentMap {
            flags: Some(FlagsComponent {
                entity: Req(Some(3)),
                player: Req(Some(256)),
            }),
            ..Default::default()
        };
        let update = PartialFlags {
            entity: Some(9),
            player: None,
        };
        let mut replacements = ComponentMap::default();
        let mut clear = Vec::new();
        merge_partial_flags(&old, &update, &mut replacements, &mut clear);
        let flags = replacements.flags.expect("flags replace");
        assert_eq!(flags.entity.0, Some(9));
        assert_eq!(flags.player.0, None, "an omitted mask is null");

        let mut replacements = ComponentMap::default();
        merge_partial_flags(
            &old,
            &PartialFlags::default(),
            &mut replacements,
            &mut clear,
        );
        assert!(replacements.flags.is_none());
        assert_eq!(clear, vec![ComponentName::Flags]);
    }

    #[test]
    fn metabolism_replaces_known_values_and_clears_all_null() {
        let old = ComponentMap {
            metabolism: Some(Box::new(crate::contract::MetabolismComponent {
                health: Req(Some(finite(50.0))),
                ..null_metabolism()
            })),
            ..Default::default()
        };
        let update = PartialMetabolism {
            calories: Some(finite(12.0)),
            ..PartialMetabolism::default()
        };
        let mut replacements = ComponentMap::default();
        let mut clear = Vec::new();
        merge_partial_metabolism(&old, &update, &mut replacements, &mut clear);
        let merged = replacements.metabolism.expect("metabolism replaces");
        assert_eq!(
            merged.health.0.map(F32::get),
            None,
            "omitted health is null"
        );
        assert_eq!(merged.calories.0.map(F32::get), Some(12.0));
        assert_eq!(clear, Vec::new());

        let mut empty = ComponentMap::default();
        merge_partial_metabolism(&old, &PartialMetabolism::default(), &mut empty, &mut clear);
        assert!(
            empty.metabolism.is_none(),
            "an empty update must not create a null component"
        );
        assert_eq!(clear, vec![ComponentName::Metabolism]);
    }

    fn null_metabolism() -> crate::contract::MetabolismComponent {
        crate::contract::MetabolismComponent {
            health: Req::null(),
            calories: Req::null(),
            hydration: Req::null(),
            heartrate: Req::null(),
            temperature: Req::null(),
            poison: Req::null(),
            radiation_level: Req::null(),
            wetness: Req::null(),
            dirtyness: Req::null(),
            oxygen: Req::null(),
            bleeding: Req::null(),
            radiation_poisoning: Req::null(),
            comfort: Req::null(),
            pending_health: Req::null(),
            changed_mask: Req::null(),
        }
    }

    #[test]
    fn inventory_replaces_omitted_containers_and_clears_an_empty_component() {
        let container = crate::contract::Container {
            uid: Req(Some(U64Str(100))),
            slots: Req(Some(24)),
            items: Vec::new(),
        };
        let old = ComponentMap {
            inventory: Some(Box::new(crate::contract::InventoryComponent {
                main: Req(Some(container.clone())),
                belt: Req::null(),
                wear: Req::null(),
            })),
            ..Default::default()
        };
        let mut supplied = PartialComponents {
            inventory: Some(Box::new(PartialInventory {
                wear: Some(container.clone()),
                ..PartialInventory::default()
            })),
            ..Default::default()
        };
        let mut replacements = ComponentMap::default();
        let mut clear = Vec::new();
        super::super::inventory::merge_inventory_field(
            &old,
            &mut supplied,
            &mut replacements,
            &mut clear,
        );
        let inventory = replacements.inventory.expect("inventory replaces");
        assert_eq!(inventory.main.0.as_ref(), None, "an omitted role is null");
        assert_eq!(inventory.wear.0.as_ref(), Some(&container));

        let mut supplied = PartialComponents {
            inventory: Some(Box::new(PartialInventory::default())),
            ..Default::default()
        };
        let mut replacements = ComponentMap::default();
        super::super::inventory::merge_inventory_field(
            &old,
            &mut supplied,
            &mut replacements,
            &mut clear,
        );
        assert!(replacements.inventory.is_none());
        assert_eq!(clear, vec![ComponentName::Inventory]);
    }

    #[test]
    fn clear_partial_drops_every_component_including_model_state() {
        let mut entry = PartialComponents {
            model_state: Some(crate::contract::ModelStateComponent {
                water_level: Req(Some(finite(1.0))),
                look_dir: Req::null(),
                flags: Req::null(),
                pose_type: Req::null(),
                velocity: Req::null(),
                ladder_type: Req::null(),
            }),
            player: Some(Box::new(crate::contract::PlayerComponent {
                steam_id: Req::null(),
                name: Req(Some("Bob".to_owned())),
            })),
            ..Default::default()
        };
        clear_partial(&mut entry, ComponentName::ModelState);
        clear_partial(&mut entry, ComponentName::Player);
        assert!(entry.is_empty());
    }

    #[test]
    fn parent_boundary_marks_a_discontinuity_on_a_parent_change() {
        let old = ComponentMap {
            transform: Some(crate::contract::TransformComponent {
                position: Req::null(),
                rotation: Req::null(),
                space: crate::contract::TransformSpace::Unverified,
                position_source: Req::null(),
                rotation_source: Req::null(),
                segment: 2,
                discontinuity: false,
            }),
            parent: Some(crate::contract::ParentComponent {
                network_id: Req(Some(U64Str(20))),
                entity: Req::null(),
                bone: Req::null(),
            }),
            ..Default::default()
        };
        let mut changed = ComponentMap {
            parent: Some(crate::contract::ParentComponent {
                network_id: Req(Some(U64Str(30))),
                entity: Req::null(),
                bone: Req::null(),
            }),
            ..Default::default()
        };
        parent_boundary(&old, &mut changed, &[]);
        let transform = changed.transform.expect("transform is patched");
        assert_eq!(transform.segment, 3);
        assert!(transform.discontinuity);
    }

    #[test]
    fn parent_boundary_is_a_no_op_without_a_known_transform() {
        let old = ComponentMap::default();
        let mut changed = ComponentMap::default();
        parent_boundary(&old, &mut changed, &[ComponentName::Parent]);
        assert!(changed.is_empty());
    }

    #[test]
    fn parent_boundary_marks_a_discontinuity_on_a_parent_clear() {
        let old = ComponentMap {
            transform: Some(crate::contract::TransformComponent {
                position: Req(Some([finite(1.0), finite(1.0), finite(1.0)].map(Some))),
                rotation: Req::null(),
                space: crate::contract::TransformSpace::Unverified,
                position_source: Req::null(),
                rotation_source: Req::null(),
                segment: 2,
                discontinuity: false,
            }),
            parent: Some(crate::contract::ParentComponent {
                network_id: Req(Some(U64Str(20))),
                entity: Req::null(),
                bone: Req::null(),
            }),
            ..Default::default()
        };
        let mut changed = ComponentMap::default();
        parent_boundary(&old, &mut changed, &[ComponentName::Parent]);
        let transform = changed.transform.expect("transform is patched");
        assert_eq!(transform.segment, 3);
        assert!(transform.discontinuity);

        let mut untouched = ComponentMap::default();
        parent_boundary(&old, &mut untouched, &[ComponentName::Transform]);
        assert!(
            untouched.is_empty(),
            "a transform clear is not a parent boundary"
        );
    }
}
