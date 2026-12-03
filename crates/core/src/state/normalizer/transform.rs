//! Transform merge and live position reduction.
//!
//! Merges partial transforms and checks live patches.
use super::links::{PARENT_TOKEN, confirm_candidate, resolve_candidate};
use super::merge::parent_boundary;
use super::{Normalizer, RecorderBinding};
use crate::contract::{
    ComponentMap, EntityKey, ModelStateComponent, ParentComponent, PositionSource, Req,
    RotationSource, TransformComponent, U64Str,
};
use crate::decode::{
    PartialComponents, PartialParent, PartialTransform, PositionPayload, Supplied, TickPayload,
};
use std::sync::Arc;

/// Source form of a live sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SampleKind {
    /// A full entity message.
    Entity,
    /// A compact absolute position packet.
    Position,
    /// A recorder tick.
    Tick,
}

impl SampleKind {
    const fn is_tick(self) -> bool {
        matches!(self, Self::Tick)
    }

    const fn is_sample(self) -> bool {
        matches!(self, Self::Tick | Self::Position)
    }
}

/// Merged transform and whether the update carries a movement sample.
struct MergedTransform {
    component: TransformComponent,
    sample: bool,
}

/// Parent information carried by a live sample.
#[derive(Debug, Clone, Copy)]
enum ParentUpdate {
    /// The sample says nothing about the parent.
    None,
    /// Absolute parent network ID from a position sample.
    Raw(u64),
    /// The tick reports a zero parent ID.
    Clear,
}

/// The recorder tick owns the recorder position; other samples for the same
/// entity are alternates.
fn recorder_sample_loses(recorder: bool, kind: SampleKind, has_known_position: bool) -> bool {
    recorder && !kind.is_tick() && (kind == SampleKind::Position || has_known_position)
}

/// A base-entity sample never replaces an entity-position sample.
fn base_sample_loses(source_is_base: bool, previous: Option<PositionSource>) -> bool {
    source_is_base && previous == Some(PositionSource::EntityPosition)
}

impl RecorderBinding {
    /// Merges one supplied transform with the known transform.
    ///
    /// Priority: the recorder tick wins for the recorder entity, then an
    /// entity-position sample, then a base-entity sample. Fields that the
    /// update omits keep the known value.
    fn merge(
        &self,
        network: u64,
        kind: SampleKind,
        old: &ComponentMap,
        mut update: PartialTransform,
    ) -> Option<MergedTransform> {
        let previous = old.transform.as_ref();
        let prev_position = previous.map_or(Req::null(), |p| p.position.clone());
        let prev_rotation = previous.map_or(Req::null(), |p| p.rotation.clone());
        let prev_space = previous.map_or(crate::contract::TransformSpace::Unverified, |p| p.space);
        let prev_pos_source = previous.and_then(|p| p.position_source.0);
        let prev_rot_source = previous.and_then(|p| p.rotation_source.0);
        let prev_segment = previous.map_or(0, |p| p.segment);
        let recorder = Some(network) == self.recorder_network;
        let source_is_base = update.position_source == Some(PositionSource::BaseEntity);
        let discard = update.position.is_some()
            && (recorder_sample_loses(recorder, kind, prev_position.0.is_some())
                || (!recorder && base_sample_loses(source_is_base, prev_pos_source)));
        if discard {
            update.position = None;
            update.position_source = None;
        }
        if prev_position.0.is_some() && update.position.is_none() {
            // The space describes the position; drop it when the position is absent.
            update.space = None;
        }
        if update.position.is_none()
            && update.rotation.is_none()
            && update.position_source.is_none()
            && update.rotation_source.is_none()
            && update.space.is_none()
        {
            return None;
        }
        let sample = kind.is_sample() && update.position.is_some();
        let space = update.space.unwrap_or(prev_space);
        let selected = update.position_source.or(prev_pos_source);
        let changed =
            prev_position.0.is_some() && (space != prev_space || selected != prev_pos_source);
        Some(MergedTransform {
            component: TransformComponent {
                position: update.position.map_or(prev_position, |v| Req(Some(v))),
                rotation: update.rotation.map_or(prev_rotation, |v| Req(Some(v))),
                space,
                position_source: Req(selected),
                rotation_source: Req(update.rotation_source.or(prev_rot_source)),
                segment: prev_segment.saturating_add(u64::from(changed)),
                discontinuity: changed,
            },
            sample,
        })
    }

    /// Moves a supplied transform into complete replacements.
    pub(super) fn merge_into(
        &self,
        network: u64,
        kind: SampleKind,
        old: &ComponentMap,
        supplied: &mut PartialComponents,
        replacements: &mut ComponentMap,
    ) {
        let Some(update) = supplied.transform.take() else {
            return;
        };
        let Some(merged) = self.merge(network, kind, old, update) else {
            return;
        };
        replacements.transform = Some(merged.component);
    }
}

/// Build pending-style partial components from an absolute position payload.
pub(super) fn partial_from_position(pos: &PositionPayload) -> PartialComponents {
    let parent = pos.parent_id.map(|raw| PartialParent {
        network_id: Supplied::Value(U64Str(raw)),
        bone: Supplied::Absent,
    });
    PartialComponents {
        transform: Some(PartialTransform {
            position: Some(pos.position.map(Some)),
            rotation: Some(pos.rotation.map(Some)),
            position_source: Some(PositionSource::EntityPosition),
            rotation_source: Some(RotationSource::EntityPosition),
            space: None,
        }),
        parent,
        ..PartialComponents::default()
    }
}

/// Build pending-style partial components from a recorder tick payload.
pub(super) fn partial_from_tick(tick: &TickPayload) -> PartialComponents {
    let transform = tick.position.map(|position| PartialTransform {
        position: Some(position),
        rotation: None,
        position_source: Some(PositionSource::PlayerTick),
        rotation_source: None,
        space: None,
    });
    let parent = tick.parent.map(|raw| PartialParent {
        network_id: Supplied::Value(U64Str(raw)),
        bone: Supplied::Absent,
    });
    PartialComponents {
        transform,
        model_state: tick.model_state.clone(),
        parent,
        ..PartialComponents::default()
    }
}

impl Normalizer {
    /// Computes the component set for a live position sample on a spawned entity.
    pub(super) fn live_position_set(
        &mut self,
        network: u64,
        key: EntityKey,
        sample: &PositionPayload,
    ) -> ComponentMap {
        let update = PartialTransform {
            position: Some(sample.position.map(Some)),
            rotation: Some(sample.rotation.map(Some)),
            position_source: Some(PositionSource::EntityPosition),
            rotation_source: Some(RotationSource::EntityPosition),
            space: None,
        };
        let parent = sample
            .parent_id
            .map_or(ParentUpdate::None, ParentUpdate::Raw);
        self.live_set(
            network,
            key,
            SampleKind::Position,
            Some(update),
            None,
            parent,
        )
    }

    /// Computes the component set for a recorder tick on the recorder entity.
    pub(super) fn live_tick_set(
        &mut self,
        network: u64,
        key: EntityKey,
        tick: &TickPayload,
    ) -> ComponentMap {
        let update = tick.position.map(|position| PartialTransform {
            position: Some(position),
            rotation: None,
            position_source: Some(PositionSource::PlayerTick),
            rotation_source: None,
            space: None,
        });
        let parent = match tick.parent {
            Some(0) => ParentUpdate::Clear,
            Some(raw) => ParentUpdate::Raw(raw),
            None => ParentUpdate::None,
        };
        self.live_set(
            network,
            key,
            SampleKind::Tick,
            update,
            tick.model_state.clone(),
            parent,
        )
    }

    /// The one merge-and-emit rule for live samples.
    fn live_set(
        &mut self,
        network: u64,
        key: EntityKey,
        kind: SampleKind,
        update: Option<PartialTransform>,
        model_state: Option<ModelStateComponent>,
        parent: ParentUpdate,
    ) -> ComponentMap {
        let Some(old_arc) = self.world.entities().get(&key).map(Arc::clone) else {
            return ComponentMap::default();
        };
        let old = old_arc.as_ref();
        let mut set = ComponentMap::default();
        if let Some(update) = update
            && let Some(merged) = self.recorder.merge(network, kind, old, update)
            && (merged.sample || Some(&merged.component) != old.transform.as_ref())
        {
            set.transform = Some(merged.component);
        }
        if let Some(next) = model_state
            && Some(&next) != old.model_state.as_ref()
        {
            set.model_state = Some(next);
        }
        if let Some(parent) = self.resolve_parent_change(key, old, parent) {
            set.parent = Some(parent);
        }
        if set.is_empty() {
            return ComponentMap::default();
        }
        parent_boundary(old, &mut set, &[]);
        set
    }

    fn resolve_parent_change(
        &mut self,
        key: EntityKey,
        old: &ComponentMap,
        update: ParentUpdate,
    ) -> Option<ParentComponent> {
        match update {
            ParentUpdate::None => None,
            ParentUpdate::Clear => {
                let candidate = ParentComponent {
                    network_id: Req(Some(U64Str(0))),
                    entity: Req::null(),
                    bone: Req::null(),
                };
                if Some(&candidate) == old.parent.as_ref() {
                    return None;
                }
                self.links.remove_parent(key);
                Some(candidate)
            }
            ParentUpdate::Raw(raw) => self.resolve_parent_link(key, old, raw),
        }
    }

    fn resolve_parent_link(
        &mut self,
        key: EntityKey,
        old: &ComponentMap,
        raw: u64,
    ) -> Option<ParentComponent> {
        let previous = old.parent.as_ref();
        // A new parent has a new bone frame; keep the old bone only for an
        // unchanged network ID.
        let same_network = previous.and_then(|p| p.network_id.0) == Some(U64Str(raw));
        let bone = if same_network {
            previous.and_then(|p| p.bone.0)
        } else {
            None
        };
        let resolved =
            confirm_candidate(&self.world, key, resolve_candidate(&self.world, key, raw));
        let candidate = ParentComponent {
            network_id: Req(Some(U64Str(raw))),
            entity: Req(resolved),
            bone: Req(bone),
        };
        if Some(&candidate) == previous {
            return None;
        }
        let bound_same = self
            .links
            .parent_link(key)
            .is_some_and(|link| link.raw == raw && link.bound == resolved);
        if bound_same {
            return Some(candidate);
        }
        if raw == 0 {
            self.links.remove_parent(key);
            return Some(candidate);
        }
        let bound = self.links.bind(&self.world, key, PARENT_TOKEN, raw);
        Some(ParentComponent {
            network_id: Req(Some(U64Str(raw))),
            entity: Req(bound),
            bone: Req(bone),
        })
    }
}

#[cfg(test)]
mod tests;
