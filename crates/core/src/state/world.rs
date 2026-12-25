//! Visible entity state and replay cursor.
//!
//! [`World`] validates and applies timeline events.
use crate::contract::{
    Checkpoint, CheckpointRecord, ComponentMap, ComponentName, ContractError, EntityKey, Event,
    PatchEvent, SpawnEvent,
};
use crate::limits::{ENTITY_KEY_ASCII_BYTES, MAX_ACTIVE_ENTITIES, MAX_NETWORK_IDENTITIES};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A detached world snapshot: cursor plus sorted checkpoint records.
///
/// The JSON shape is the checkpoint record shape: `{"tMs": <u64>,
/// "afterSeq": <i64>, "entities": [{"entity": "<network>:<generation>",
/// "components": {...}}]}` with records in ASCII key order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Snapshot {
    /// Snapshot time in milliseconds.
    #[serde(rename = "tMs")]
    t_ms: u64,
    /// Last applied sequence, or -1 before any event.
    after_seq: i64,
    /// Records sorted in ASCII `network:generation` order.
    entities: Vec<CheckpointRecord>,
}

impl Snapshot {
    /// Snapshot time in milliseconds.
    #[must_use]
    pub fn t_ms(&self) -> u64 {
        self.t_ms
    }

    /// Last applied sequence, or -1 before any event.
    #[must_use]
    pub fn after_seq(&self) -> i64 {
        self.after_seq
    }

    /// Number of entity records in the snapshot.
    #[must_use]
    pub fn entity_count(&self) -> usize {
        self.entities.len()
    }
}

/// Current visible entity state and replay cursor.
///
/// `entities` maps a lifetime key to owned components. `networks` maps a
/// live network ID to its current key and `generations` tracks the highest
/// generation seen per network ID.
#[derive(Debug)]
pub(crate) struct World {
    entities: FxHashMap<EntityKey, Arc<ComponentMap>>,
    networks: FxHashMap<u64, EntityKey>,
    generations: FxHashMap<u64, u64>,
    after_seq: i64,
    t_ms: u64,
    /// True only while a checkpoint replays, so restored generations and
    /// forward references are accepted.
    restoring: bool,
    /// True after a checkpoint with a non-negative cursor. A network first
    /// seen after the restore can start at any generation, because its earlier
    /// lifetimes are not part of the visible checkpoint.
    restored: bool,
}

impl Default for World {
    fn default() -> Self {
        Self {
            entities: FxHashMap::default(),
            networks: FxHashMap::default(),
            generations: FxHashMap::default(),
            after_seq: -1,
            t_ms: 0,
            restoring: false,
            restored: false,
        }
    }
}

impl World {
    /// Create an empty world with the initial cursor.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Borrow visible entities by lifetime key.
    pub(crate) fn entities(&self) -> &FxHashMap<EntityKey, Arc<ComponentMap>> {
        &self.entities
    }

    /// Borrow live network ID to lifetime key mapping.
    pub(crate) fn networks(&self) -> &FxHashMap<u64, EntityKey> {
        &self.networks
    }

    /// Borrow highest generation seen per network ID.
    pub(crate) fn generations(&self) -> &FxHashMap<u64, u64> {
        &self.generations
    }

    /// Last applied sequence, -1 before any event.
    pub(crate) fn after_seq(&self) -> i64 {
        self.after_seq
    }

    /// Sequence number required for the next event.
    ///
    /// The sequence range ends at `i64::MAX`; at that limit the result repeats
    /// and [`Self::apply_validated`] rejects the next event.
    pub(crate) fn next_seq(&self) -> u64 {
        // `after_seq` is at least -1, so the result is nonnegative.
        u64::try_from(self.after_seq.saturating_add(1)).unwrap_or(0)
    }

    /// Last applied event time in milliseconds.
    #[cfg(test)]
    pub(crate) fn t_ms(&self) -> u64 {
        self.t_ms
    }

    /// Validate an event, then apply it. Only tests need the extra validation;
    /// production callers validate first and call [`Self::apply_validated`].
    ///
    /// # Errors
    ///
    /// Returns [`ContractError`] when the event or cursor is invalid.
    #[cfg(test)]
    pub(crate) fn apply(&mut self, event: &Event, duration_ms: u64) -> Result<(), ContractError> {
        crate::contract::validate_event_fields(event, duration_ms)?;
        self.apply_validated(event)
    }

    /// Apply an already-validated event without re-validating it.
    ///
    /// # Errors
    ///
    /// Returns [`ContractError`] on sequence gaps, time regression, invalid
    /// lifetimes, budget overruns, or dangling references.
    pub(crate) fn apply_validated(&mut self, event: &Event) -> Result<(), ContractError> {
        if self.after_seq == i64::MAX {
            return Err(ContractError::range("event", "sequence range is exhausted"));
        }
        let after_seq = i64::try_from(event.seq()).map_err(|_| {
            ContractError::range("event", "sequence exceeds the signed cursor range")
        })?;
        if event.seq() != self.next_seq() || event.t_ms() < self.t_ms {
            return Err(ContractError::conflict(
                "event",
                "sequence gap or time regression",
            ));
        }
        match event {
            Event::Spawn(body) => self.apply_spawn(body)?,
            Event::Patch(body) => self.apply_patch(body)?,
            Event::Remove(body) => {
                let key = body.entity;
                if self.entities.remove(&key).is_none() {
                    return Err(ContractError::conflict(
                        &key.to_string(),
                        "lifetime is not visible",
                    ));
                }
                self.networks.remove(&key.network());
            }
            _ => {}
        }
        self.after_seq = after_seq;
        self.t_ms = event.t_ms();
        Ok(())
    }

    fn apply_patch(&mut self, body: &PatchEvent) -> Result<(), ContractError> {
        let key = body.entity;
        // Live samples change only the transform family. The fast path skips
        // the full component merge, which is the common case for a moving
        // entity and keeps the normalizer's per-sample cost small.
        if body.clear.is_empty() && is_live_sample_patch(&body.set) {
            self.apply_live_sample_patch(body, key)
        } else {
            self.apply_full_patch(body, key)
        }
    }

    fn apply_live_sample_patch(
        &mut self,
        body: &PatchEvent,
        key: EntityKey,
    ) -> Result<(), ContractError> {
        if body.set.has_links() {
            self.known_references(&body.set, None)?;
        }
        let Some(slot) = self.entities.get_mut(&key) else {
            return Err(ContractError::conflict(
                &key.to_string(),
                "lifetime is not visible",
            ));
        };
        let map = Arc::make_mut(slot);
        if body.set.transform.is_some() {
            map.transform.clone_from(&body.set.transform);
        }
        if body.set.parent.is_some() {
            map.parent.clone_from(&body.set.parent);
        }
        if body.set.model_state.is_some() {
            map.model_state.clone_from(&body.set.model_state);
        }
        Ok(())
    }

    fn apply_full_patch(&mut self, body: &PatchEvent, key: EntityKey) -> Result<(), ContractError> {
        if body.set.has_links() {
            self.known_references(&body.set, None)?;
        }
        let Some(slot) = self.entities.get_mut(&key) else {
            return Err(ContractError::conflict(
                &key.to_string(),
                "lifetime is not visible",
            ));
        };
        let map = Arc::make_mut(slot);
        map.merge_from(&body.set);
        for name in &body.clear {
            map.clear(*name);
        }
        Ok(())
    }

    fn apply_spawn(&mut self, body: &SpawnEvent) -> Result<(), ContractError> {
        let key = body.entity;
        if self.networks.contains_key(&key.network()) {
            return Err(ContractError::conflict(
                &key.to_string(),
                "network ID is already visible",
            ));
        }
        let previous = self.generations.get(&key.network()).copied();
        if let Some(generation) = previous {
            if key.generation() != generation.saturating_add(1) {
                return Err(ContractError::range(&key.to_string(), "invalid generation"));
            }
        } else {
            if !self.restoring && !self.restored && key.generation() != 0 {
                return Err(ContractError::range(
                    &key.to_string(),
                    "first generation must be zero",
                ));
            }
            if self.generations.len() >= MAX_NETWORK_IDENTITIES {
                return Err(ContractError::limit(
                    "world",
                    "historical network identities",
                    MAX_NETWORK_IDENTITIES as u64,
                ));
            }
        }
        if self.entities.len() >= MAX_ACTIVE_ENTITIES {
            return Err(ContractError::limit(
                "world",
                "active entities",
                MAX_ACTIVE_ENTITIES as u64,
            ));
        }
        self.known_references(&body.components, Some(key))?;
        self.entities.insert(key, Arc::new(body.components.clone()));
        self.networks.insert(key.network(), key);
        self.generations.insert(key.network(), key.generation());
        Ok(())
    }

    fn known_references(
        &self,
        components: &ComponentMap,
        spawning: Option<EntityKey>,
    ) -> Result<(), ContractError> {
        if !components.has_links() {
            return Ok(());
        }
        let mut keys: Vec<EntityKey> = Vec::new();
        components.collect_references(&mut keys);
        for key in keys {
            if Some(key) == spawning {
                continue;
            }
            match self.generations.get(&key.network()).copied() {
                None => {
                    if self.restoring {
                        continue;
                    }
                    return Err(ContractError::conflict(
                        &key.to_string(),
                        "reference points to an unknown or future lifetime",
                    ));
                }
                Some(known) => {
                    if key.generation() > known {
                        return Err(ContractError::conflict(
                            &key.to_string(),
                            "reference points to an unknown or future lifetime",
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// Return cheap `Arc` snapshots in arbitrary hash-map order.
    ///
    /// Pair with [`Self::sort_snapshot_arcs`] when ASCII ordering is needed.
    pub(crate) fn snapshot_arcs_unsorted(&self) -> Vec<(EntityKey, Arc<ComponentMap>)> {
        self.entities
            .iter()
            .map(|(key, components)| (*key, Arc::clone(components)))
            .collect()
    }

    /// Sort detached snapshot records in ASCII `network:generation` order.
    pub(crate) fn sort_snapshot_arcs(records: &mut [(EntityKey, Arc<ComponentMap>)]) {
        use rayon::prelude::*;
        // The order of the ASCII text is the order of the zero-padded text
        // buffer, so each key is formatted once instead of at every
        // comparison. Keys are unique, so the sort needs no stability.
        records.par_sort_by_cached_key(|(key, _)| {
            let mut text = [0_u8; ENTITY_KEY_ASCII_BYTES];
            key.encode_ascii(&mut text);
            text
        });
    }

    /// Return detached records sorted in ASCII `network:generation` order.
    pub(crate) fn records(&self) -> Vec<CheckpointRecord> {
        let mut out: Vec<CheckpointRecord> = self
            .entities
            .iter()
            .map(|(key, components)| CheckpointRecord {
                entity: *key,
                components: components.as_ref().clone(),
            })
            .collect();
        out.sort_unstable_by_key(|record| record.entity);
        out
    }

    /// Restore a checkpoint by replaying its sorted spawn records.
    ///
    /// # Errors
    ///
    /// Returns [`ContractError`] on out-of-order records, entity count
    /// mismatch, or dangling references.
    pub(crate) fn restore(
        &mut self,
        checkpoint: &Checkpoint,
        records: impl Iterator<Item = Result<CheckpointRecord, ContractError>>,
    ) -> Result<(), ContractError> {
        let mut staged = Self::new();
        // Checkpoint records may start at any generation and may point forward
        // to records that replay later.
        staged.restoring = true;
        let mut previous: Option<EntityKey> = None;
        for record in records {
            previous = Some(staged.replay_record(record?, previous)?);
        }
        staged.restoring = false;
        staged.verify_entity_count(checkpoint)?;
        staged.verify_restored_links()?;
        staged.restored = checkpoint.after_seq >= 0;
        staged.after_seq = checkpoint.after_seq;
        staged.t_ms = checkpoint.t_ms;
        *self = staged;
        Ok(())
    }

    fn replay_record(
        &mut self,
        record: CheckpointRecord,
        previous: Option<EntityKey>,
    ) -> Result<EntityKey, ContractError> {
        if let Some(previous) = previous
            && record.entity <= previous
        {
            return Err(ContractError::conflict(
                "checkpoint",
                "invalid record or key order",
            ));
        }
        let seq = self.next_seq();
        let entity = record.entity;
        let event = Event::Spawn(SpawnEvent {
            t_ms: 0,
            seq,
            source: None,
            entity,
            components: record.components,
        });
        // Checkpoint lines are already bounded on read; only the cursor and
        // the references need a check.
        self.apply_validated(&event)?;
        Ok(entity)
    }

    fn verify_entity_count(&self, checkpoint: &Checkpoint) -> Result<(), ContractError> {
        let want = usize::try_from(checkpoint.entities).unwrap_or(usize::MAX);
        if self.entities.len() != want {
            return Err(ContractError::conflict(
                "checkpoint",
                "entity count mismatch",
            ));
        }
        Ok(())
    }

    fn verify_restored_links(&self) -> Result<(), ContractError> {
        for components in self.entities.values() {
            self.known_references(components, None)?;
        }
        Ok(())
    }

    /// Build a detached snapshot at `t_ms` with sorted records.
    ///
    /// `t_ms` must not be earlier than the last applied event.
    pub(crate) fn snapshot(&self, t_ms: u64) -> Snapshot {
        debug_assert!(
            t_ms >= self.t_ms,
            "snapshot time must not be earlier than the applied state"
        );
        Snapshot {
            t_ms,
            after_seq: self.after_seq,
            entities: self.records(),
        }
    }
}

/// True when a patch carries only live-sample components.
///
/// Any other component must take the full merge; otherwise the fast path would
/// silently drop it from the world while the normalizer's link index and the
/// emitted event still carry it.
fn is_live_sample_patch(map: &ComponentMap) -> bool {
    let allowed = ComponentName::Transform.bit()
        | ComponentName::Parent.bit()
        | ComponentName::ModelState.bit();
    let mask = map.mask();
    mask & allowed != 0 && mask & !allowed == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{ComponentName, NetworkComponent, Req};
    use crate::limits::MAX_DURATION_MS;
    use crate::state::CollectSink;
    use crate::state::Normalizer;
    use crate::state::test_helpers::*;

    fn network_components() -> ComponentMap {
        ComponentMap {
            network: Some(NetworkComponent {
                prefab_id: Req(Some(1)),
                group: Req(Some(0)),
            }),
            ..ComponentMap::default()
        }
    }

    #[test]
    fn checkpoint_restore_equals_forward_replay() {
        let mut forward = Normalizer::new(&test_header(31_000, None));
        let mut sink = CollectSink::default();
        for (time, network) in [(0_u64, 1_u64), (1, 2)] {
            forward
                .observe(
                    entity_observation(time, network, network_only(42)),
                    &mut sink,
                )
                .expect("spawn");
        }
        let events = sink.take_events();
        let checkpoint = Checkpoint {
            t_ms: 1,
            after_seq: i64::try_from(events.len()).expect("small test history") - 1,
            entities: 2,
            entries: Vec::new(),
        };
        let world = forward.world();
        assert_eq!(world.entities().len(), 2);
        let mut restored = World::new();
        let records = world.records().into_iter().map(Ok);
        restored
            .restore(&checkpoint, records)
            .expect("restore replays spawns");
        assert_eq!(restored.entities(), forward.world().entities());
        assert_eq!(restored.after_seq(), forward.world().after_seq());
        assert_eq!(restored.t_ms(), forward.world().t_ms());
        // ASCII order, not numeric order: "10:0" sorts before "9:0".
        let mut ordered = World::new();
        for (seq, network) in [9_u64, 10].iter().enumerate() {
            let key = EntityKey::new(*network, 0).expect("key");
            let seq = u64::try_from(seq).expect("small seq fits");
            ordered
                .apply(
                    &spawn_event(seq, key, network_components()),
                    MAX_DURATION_MS,
                )
                .expect("apply");
        }
        let keys: Vec<String> = ordered
            .records()
            .iter()
            .map(|record| record.entity.to_string())
            .collect();
        assert_eq!(keys, vec!["10:0".to_owned(), "9:0".to_owned()]);
        let mut arcs = ordered.snapshot_arcs_unsorted();
        World::sort_snapshot_arcs(&mut arcs);
        let keys: Vec<String> = arcs.iter().map(|(key, _)| key.to_string()).collect();
        assert_eq!(keys, vec!["10:0".to_owned(), "9:0".to_owned()]);
    }

    #[test]
    fn world_rejects_bad_cursors_and_lifetimes() {
        let mut world = World::new();
        let key = EntityKey::new(1, 0).expect("key");
        let components = network_components();
        let gap = ContractError::Conflict {
            path: "event".to_owned(),
            rule: "sequence gap or time regression",
        };
        let mut bad_seq = spawn_event(1, key, components.clone());
        assert_eq!(world.apply(&bad_seq, MAX_DURATION_MS), Err(gap.clone()));
        let bad_generation = spawn_event(0, EntityKey::new(1, 1).expect("key"), components.clone());
        assert!(matches!(
            world.apply(&bad_generation, MAX_DURATION_MS),
            Err(ContractError::Range {
                rule: "first generation must be zero",
                ..
            })
        ));
        bad_seq = spawn_event(0, key, components);
        world.apply(&bad_seq, MAX_DURATION_MS).expect("spawn");
        assert_eq!(world.apply(&bad_seq, MAX_DURATION_MS), Err(gap));
    }

    #[test]
    fn a_restored_world_allows_a_first_seen_generation_for_a_new_network() {
        let target = EntityKey::new(20, 3).expect("key");
        let checkpoint = Checkpoint {
            t_ms: 0,
            after_seq: 0,
            entities: 1,
            entries: Vec::new(),
        };
        let record = CheckpointRecord {
            entity: target,
            components: network_components(),
        };
        let mut world = World::new();
        world
            .restore(&checkpoint, std::iter::once(Ok(record)))
            .expect("a restored generation may be nonzero");
        let fresh = EntityKey::new(30, 4).expect("key");
        world
            .apply(
                &spawn_event(1, fresh, network_components()),
                MAX_DURATION_MS,
            )
            .expect("a restored world accepts a first-seen generation");
        let removal = Event::Remove(crate::contract::RemoveEvent {
            t_ms: 1,
            seq: 2,
            source: None,
            entity: fresh,
            raw_mode: 0,
            reason: crate::contract::RemoveReason::Unknown,
        });
        world.apply(&removal, MAX_DURATION_MS).expect("remove");
        let out_of_order = EntityKey::new(30, 6).expect("key");
        let bad_spawn = Event::Spawn(SpawnEvent {
            t_ms: 2,
            seq: 3,
            source: None,
            entity: out_of_order,
            components: network_components(),
        });
        let error = world
            .apply(&bad_spawn, MAX_DURATION_MS)
            .expect_err("a known network still needs the next generation");
        assert!(
            matches!(
                error,
                ContractError::Range {
                    rule: "invalid generation",
                    ..
                }
            ),
            "{error}"
        );
    }

    #[test]
    fn a_network_removed_before_a_restore_can_respawn_after_it() {
        let mut world = World::new();
        let first = EntityKey::new(1, 0).expect("key");
        world
            .apply(
                &spawn_event(0, first, network_components()),
                MAX_DURATION_MS,
            )
            .expect("spawn");
        let removal = Event::Remove(crate::contract::RemoveEvent {
            t_ms: 1,
            seq: 1,
            source: None,
            entity: first,
            raw_mode: 0,
            reason: crate::contract::RemoveReason::Unknown,
        });
        world.apply(&removal, MAX_DURATION_MS).expect("remove");
        let checkpoint = Checkpoint {
            t_ms: 2,
            after_seq: 1,
            entities: 0,
            entries: Vec::new(),
        };
        let mut restored = World::new();
        restored
            .restore(&checkpoint, std::iter::empty())
            .expect("an empty checkpoint restores");
        let second = EntityKey::new(1, 1).expect("key");
        let respawn = Event::Spawn(SpawnEvent {
            t_ms: 3,
            seq: 2,
            source: None,
            entity: second,
            components: network_components(),
        });
        restored
            .apply(&respawn, MAX_DURATION_MS)
            .expect("a removed network respawns after the restore");
        assert!(restored.entities().contains_key(&second));
        assert_eq!(restored.generations().get(&1), Some(&1));
    }

    #[test]
    fn restore_rejects_an_unordered_record_list() {
        let key = EntityKey::new(2, 0).expect("key");
        let checkpoint = Checkpoint {
            t_ms: 0,
            after_seq: 0,
            entities: 2,
            entries: Vec::new(),
        };
        let records = [
            Ok(CheckpointRecord {
                entity: key,
                components: network_components(),
            }),
            Ok(CheckpointRecord {
                entity: EntityKey::new(1, 0).expect("key"),
                components: network_components(),
            }),
        ];
        let mut world = World::new();
        let error = world
            .restore(&checkpoint, records.into_iter())
            .expect_err("records must be in key order");
        assert!(matches!(error, ContractError::Conflict { .. }), "{error}");
    }

    #[test]
    fn a_transform_only_patch_keeps_the_other_components() {
        let key = EntityKey::new(1, 0).expect("key");
        let mut world = World::new();
        let mut components = network_components();
        components.model_state = Some(crate::contract::ModelStateComponent {
            water_level: Req(Some(crate::contract::F32::ZERO)),
            look_dir: Req::null(),
            flags: Req::null(),
            pose_type: Req::null(),
            velocity: Req::null(),
            ladder_type: Req::null(),
        });
        world
            .apply(&spawn_event(0, key, components), MAX_DURATION_MS)
            .expect("spawn");
        let event = Event::Patch(PatchEvent {
            t_ms: 1,
            seq: 1,
            source: None,
            entity: key,
            set: ComponentMap {
                parent: Some(crate::contract::ParentComponent {
                    network_id: Req(Some(crate::contract::U64Str(0))),
                    entity: Req::null(),
                    bone: Req::null(),
                }),
                ..ComponentMap::default()
            },
            clear: Vec::new(),
        });
        world.apply(&event, MAX_DURATION_MS).expect("patch");
        let entity = world.entities().get(&key).expect("entity");
        assert!(entity.parent.is_some(), "the parent patch applies");
        assert!(
            entity.model_state.is_some(),
            "the fast path keeps the other components"
        );
    }

    #[test]
    fn a_patch_with_a_transform_and_a_link_applies_every_component() {
        let key = EntityKey::new(1, 0).expect("key");
        let mut world = World::new();
        world
            .apply(&spawn_event(0, key, network_components()), MAX_DURATION_MS)
            .expect("spawn");
        let event = Event::Patch(PatchEvent {
            t_ms: 1,
            seq: 1,
            source: None,
            entity: key,
            set: ComponentMap {
                transform: Some(crate::contract::TransformComponent {
                    position: Req(Some([crate::contract::F32::ZERO; 3].map(Some))),
                    rotation: Req::null(),
                    space: crate::contract::TransformSpace::Unverified,
                    position_source: Req(Some(crate::contract::PositionSource::BaseEntity)),
                    rotation_source: Req::null(),
                    segment: 0,
                    discontinuity: false,
                }),
                io: Some(Box::new(crate::contract::IoComponent {
                    inputs: vec![io_slot(0, 30)],
                    outputs: Vec::new(),
                })),
                ..ComponentMap::default()
            },
            clear: Vec::new(),
        });
        world.apply(&event, MAX_DURATION_MS).expect("mixed patch");
        let entity = world.entities().get(&key).expect("entity");
        assert!(entity.transform.is_some(), "the transform applies");
        let io = entity.io.as_ref().expect("the link component applies");
        assert_eq!(
            io.inputs[0].connected_id.0,
            Some(crate::contract::U64Str(30))
        );
    }

    #[test]
    fn a_patch_clear_drops_the_named_component() {
        let key = EntityKey::new(1, 0).expect("key");
        let mut world = World::new();
        let mut components = network_components();
        components.model_state = Some(crate::contract::ModelStateComponent {
            water_level: Req(Some(crate::contract::F32::ZERO)),
            look_dir: Req::null(),
            flags: Req::null(),
            pose_type: Req::null(),
            velocity: Req::null(),
            ladder_type: Req::null(),
        });
        world
            .apply(&spawn_event(0, key, components), MAX_DURATION_MS)
            .expect("spawn");
        let event = Event::Patch(PatchEvent {
            t_ms: 1,
            seq: 1,
            source: None,
            entity: key,
            set: ComponentMap::default(),
            clear: vec![ComponentName::ModelState],
        });
        world.apply(&event, MAX_DURATION_MS).expect("clear patch");
        assert!(
            world
                .entities()
                .get(&key)
                .expect("entity")
                .model_state
                .is_none()
        );
    }

    #[test]
    fn a_reference_to_an_unknown_lifetime_names_the_reference() {
        let key = EntityKey::new(1, 0).expect("key");
        let target = EntityKey::new(20, 0).expect("key");
        let mut components = network_components();
        components.parent = Some(crate::contract::ParentComponent {
            network_id: Req(Some(crate::contract::U64Str(20))),
            entity: Req(Some(target)),
            bone: Req::null(),
        });
        let mut world = World::new();
        let error = world
            .apply(&spawn_event(0, key, components), MAX_DURATION_MS)
            .expect_err("a dangling reference is rejected");
        assert!(
            error.to_string().contains("20:0"),
            "the error names the reference: {error}"
        );
    }

    #[test]
    fn snapshot_reports_the_requested_time_and_sorted_entities() {
        let mut world = World::new();
        for (seq, network) in [2_u64, 1].iter().enumerate() {
            let key = EntityKey::new(*network, 0).expect("key");
            let seq = u64::try_from(seq).expect("small seq fits");
            world
                .apply(
                    &spawn_event(seq, key, network_components()),
                    MAX_DURATION_MS,
                )
                .expect("spawn");
        }
        let snapshot = world.snapshot(9);
        assert_eq!(snapshot.t_ms(), 9);
        assert_eq!(snapshot.after_seq(), 1);
        let keys: Vec<String> = snapshot
            .entities
            .iter()
            .map(|record| record.entity.to_string())
            .collect();
        assert_eq!(keys, vec!["1:0".to_owned(), "2:0".to_owned()]);
    }

    #[test]
    fn next_seq_follows_the_applied_cursor() {
        let mut world = World::new();
        assert_eq!(world.next_seq(), 0);
        let key = EntityKey::new(1, 0).expect("key");
        world
            .apply(&spawn_event(0, key, network_components()), MAX_DURATION_MS)
            .expect("spawn");
        assert_eq!(world.next_seq(), 1);
        assert_eq!(world.after_seq(), 0);
    }
}
