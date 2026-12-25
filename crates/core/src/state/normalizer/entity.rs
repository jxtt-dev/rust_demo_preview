//! Entity state, spawn, and pending observations.
//!
//! Materializes spawns and patches from partial components. An entity packet is
//! a full snapshot: whole components replace the known value, and a present
//! partial component replaces its fields. Omitted components are cleared by
//! `decode::entity::entity_clear_list`.
use super::inventory::{container_uids, is_inventory_empty, merge_inventory_field};
use super::merge::{
    clear_partial, merge_combat_field, merge_flags_field, merge_metabolism_field,
    merge_parent_field, parent_boundary, push_clear,
};
use super::transform::SampleKind;
use super::{Normalizer, ObservationContext, Sink};
use crate::contract::{
    ComponentMap, ComponentName, ContractError, EntityKey, Event, PatchEvent, RemoveEvent,
    RemoveReason, SpawnEvent,
};
use crate::decode::{InventoryUpdate, PartialComponents};
use std::sync::Arc;

impl Normalizer {
    /// Emit a removal for a visible entity.
    ///
    /// Returns true when an entity was removed, so the caller refreshes the
    /// followers of the network ID.
    pub(super) fn observe_remove(
        &mut self,
        ctx: &ObservationContext,
        network: u64,
        mode: u8,
        sink: &mut impl Sink,
    ) -> Result<bool, ContractError> {
        self.inventory.forget(network, None);
        self.recorder.clear_if(network);
        self.pending.remove(network);
        let Some(key) = self.world.networks().get(&network).copied() else {
            return Ok(false);
        };
        self.links.drop_key(key);
        let event = Event::Remove(RemoveEvent {
            t_ms: ctx.t_ms,
            seq: self.next_seq(),
            source: Some(self.next_source(&ctx.source)),
            entity: key,
            raw_mode: mode,
            reason: RemoveReason::Unknown,
        });
        self.emit_one(event, sink)?;
        Ok(true)
    }

    /// Merge one entity observation.
    ///
    /// Returns true when the observation created an entity, so the caller
    /// refreshes the followers of the network ID.
    pub(super) fn observe_entity_state(
        &mut self,
        ctx: &ObservationContext,
        network: u64,
        mut supplied: PartialComponents,
        clear_names: Vec<ComponentName>,
        inventory_update: Option<InventoryUpdate>,
        sink: &mut impl Sink,
    ) -> Result<bool, ContractError> {
        self.apply_clear_requests(network, &clear_names);
        if !self.world.networks().contains_key(&network) {
            // A new lifetime starts from no state; role bindings tracked
            // before it are stale.
            self.inventory.forget(network, None);
        }
        self.absorb_inventory_update(ctx, network, &mut supplied, &clear_names, inventory_update)?;
        self.bind_recorder(network, &supplied);
        let key = self.world.networks().get(&network).copied();
        if key.is_none() && supplied.network.is_none() {
            self.buffer_prespawn(network, &supplied)?;
            return Ok(false);
        }
        // Drain buffered observations into the supplied update.
        self.pending.take_into(network, &mut supplied);
        let Some(key) = key else {
            let spawn_key = self.next_spawn_key(network)?;
            return self.spawn_entity(ctx, network, spawn_key, supplied, sink);
        };
        let empty = ComponentMap::default();
        let old = self
            .world
            .entities()
            .get(&key)
            .map_or(&empty, |arc| arc.as_ref());
        let mut clear = filter_live_clears(old, clear_names);
        let mut replacements = ComponentMap::default();
        self.recorder.merge_into(
            network,
            SampleKind::Entity,
            old,
            &mut supplied,
            &mut replacements,
        );
        merge_partial_fields(old, &mut supplied, &mut replacements, &mut clear);
        supplied.take_whole_into(&mut replacements);
        clear_empty_model_state(old, &mut replacements, &mut clear);
        self.links
            .resolve_observed(&self.world, key, &mut replacements, &clear);
        let mut changed = ComponentMap::default();
        let changed_any = replacements.take_changes_from(old, &mut changed);
        parent_boundary(old, &mut changed, &clear);
        if let Some(inventory) = changed.inventory.as_deref() {
            self.inventory
                .forget(network, Some(&container_uids(inventory)));
        }
        if !changed_any && clear.is_empty() {
            return Ok(false);
        }
        self.emit_patch(ctx, key, changed, clear, sink)?;
        Ok(false)
    }

    fn apply_clear_requests(&mut self, network: u64, clear_names: &[ComponentName]) {
        for name in clear_names {
            if *name == ComponentName::Player {
                self.recorder.clear_if(network);
            }
            if *name == ComponentName::Inventory {
                self.inventory.forget(network, None);
            }
            if let Some(entry) = self.pending.get_mut(network) {
                clear_partial(entry, *name);
                if entry.is_empty() {
                    self.pending.remove(network);
                }
            }
        }
    }

    fn absorb_inventory_update(
        &mut self,
        ctx: &ObservationContext,
        network: u64,
        supplied: &mut PartialComponents,
        clear_names: &[ComponentName],
        inventory_update: Option<InventoryUpdate>,
    ) -> Result<(), ContractError> {
        let Some(update) = inventory_update else {
            return Ok(());
        };
        if clear_names.contains(&ComponentName::Inventory) || supplied.inventory.is_some() {
            return Err(ContractError::conflict(
                "observation",
                "inventory RPC conflicts with supplied inventory or clear",
            ));
        }
        // An Arc clone keeps the borrow of the known inventory off `self`, so
        // the role update can take `&mut self`.
        let old_map = self
            .world
            .networks()
            .get(&network)
            .and_then(|key| self.world.entities().get(key))
            .map(Arc::clone);
        let old_inventory = old_map.as_ref().and_then(|map| map.inventory.as_deref());
        let replacement = self.inventory_update(network, update, old_inventory, ctx.t_ms)?;
        if is_inventory_empty(&replacement) {
            return Ok(());
        }
        supplied.inventory = Some(Box::new(replacement));
        Ok(())
    }

    fn buffer_prespawn(
        &mut self,
        network: u64,
        supplied: &PartialComponents,
    ) -> Result<(), ContractError> {
        if supplied.is_empty() {
            return Ok(());
        }
        self.pending.buffer(network, supplied)
    }

    fn next_spawn_key(&self, network: u64) -> Result<EntityKey, ContractError> {
        let generation = self
            .world
            .generations()
            .get(&network)
            .copied()
            .map_or(0, |generation| generation.saturating_add(1));
        EntityKey::new(network, generation)
            .map_err(|_| ContractError::syntax("entity", "invalid lifetime key"))
    }

    fn emit_patch(
        &mut self,
        ctx: &ObservationContext,
        key: EntityKey,
        changed: ComponentMap,
        clear: Vec<ComponentName>,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        let event = Event::Patch(PatchEvent {
            t_ms: ctx.t_ms,
            seq: self.next_seq(),
            source: Some(self.next_source(&ctx.source)),
            entity: key,
            set: changed,
            clear,
        });
        self.emit_one(event, sink)
    }

    /// Emit a spawn for a network ID that has no visible entity.
    ///
    /// Returns true when a spawn was emitted.
    fn spawn_entity(
        &mut self,
        ctx: &ObservationContext,
        network: u64,
        key: EntityKey,
        mut supplied: PartialComponents,
        sink: &mut impl Sink,
    ) -> Result<bool, ContractError> {
        let old = ComponentMap::default();
        let mut replacements = ComponentMap::default();
        let mut clear = Vec::new();
        self.recorder.merge_into(
            network,
            SampleKind::Entity,
            &old,
            &mut supplied,
            &mut replacements,
        );
        merge_partial_fields(&old, &mut supplied, &mut replacements, &mut clear);
        supplied.take_whole_into(&mut replacements);
        clear_empty_model_state(&old, &mut replacements, &mut clear);
        self.links
            .resolve_observed(&self.world, key, &mut replacements, &[]);
        if replacements.is_empty() {
            return Ok(false);
        }
        let event = Event::Spawn(SpawnEvent {
            t_ms: ctx.t_ms,
            seq: self.next_seq(),
            source: Some(self.next_source(&ctx.source)),
            entity: key,
            components: replacements,
        });
        self.emit_one(event, sink)?;
        Ok(true)
    }

    /// Bind the recorder network to the first live entity that claims the ID.
    ///
    /// Without a header ID, the first player that comes with its own main
    /// inventory names the recorder.
    ///
    /// A second live claim is a coverage gap; it does not move the binding.
    fn bind_recorder(&mut self, network: u64, supplied: &PartialComponents) {
        let local = if let Some(id) = self.recorder.local_id().filter(|id| *id != 0) {
            id
        } else {
            let Some(id) = own_inventory_owner(supplied) else {
                return;
            };
            self.recorder.adopt(id);
            id
        };
        let matches = supplied
            .player
            .as_ref()
            .is_some_and(|player| player.steam_id.0.is_some_and(|id| id.0 == local));
        if !matches {
            return;
        }
        if self
            .recorder
            .bound()
            .is_some_and(|bound| bound != network && self.world.networks().contains_key(&bound))
        {
            self.gaps
                .log(self.cursor.last_time(), super::GapKind::RecorderBinding);
            return;
        }
        self.recorder.set(network);
    }
}

/// Steam ID of a player that comes with its own main inventory.
///
/// The server sends the main container to its owner only; of other players a
/// client gets the belt and the worn items at most.
fn own_inventory_owner(supplied: &PartialComponents) -> Option<u64> {
    supplied.inventory.as_ref()?.main.as_ref()?;
    let id = supplied.player.as_ref()?.steam_id.0?.0;
    (id != 0).then_some(id)
}

fn filter_live_clears(old: &ComponentMap, clear_names: Vec<ComponentName>) -> Vec<ComponentName> {
    clear_names
        .into_iter()
        .filter(|name| old.has(*name))
        .collect()
}

fn merge_partial_fields(
    old: &ComponentMap,
    supplied: &mut PartialComponents,
    replacements: &mut ComponentMap,
    clear: &mut Vec<ComponentName>,
) {
    merge_parent_field(old, supplied, replacements, clear);
    merge_flags_field(old, supplied, replacements, clear);
    merge_combat_field(old, supplied, replacements, clear);
    merge_inventory_field(old, supplied, replacements, clear);
    merge_metabolism_field(old, supplied, replacements, clear);
}

/// A present but empty model state means no model state; clear the known one.
fn clear_empty_model_state(
    old: &ComponentMap,
    replacements: &mut ComponentMap,
    clear: &mut Vec<ComponentName>,
) {
    let Some(model) = replacements.model_state.as_ref() else {
        return;
    };
    let empty = model.water_level.0.is_none()
        && model.look_dir.0.is_none()
        && model.flags.0.is_none()
        && model.pose_type.0.is_none()
        && model.velocity.0.is_none()
        && model.ladder_type.0.is_none();
    if empty {
        replacements.model_state = None;
        push_clear(old, clear, ComponentName::ModelState);
    }
}

#[cfg(test)]
mod tests;
