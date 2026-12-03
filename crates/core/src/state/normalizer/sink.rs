//! Reduction output sinks.
//!
//! [`Sink`] receives timeline events around the world apply. [`CollectSink`]
//! keeps every event, [`CatalogSink`] keeps only the events that player and
//! chat queries need, and [`DiscardSink`] keeps none of them.
use super::super::world::World;
use crate::contract::{
    ComponentMap, ContractError, EntityKey, Event, EventSource, ModelStateComponent,
    ParentComponent, PatchEvent, TransformComponent,
};

/// Compact live transform update without a full [`ComponentMap`].
#[derive(Debug)]
pub(crate) struct TransformPatch {
    /// Event timestamp in milliseconds.
    pub(crate) t_ms: u64,
    /// Global timeline sequence number.
    pub(crate) seq: u64,
    /// Demo record provenance.
    pub(crate) source: EventSource,
    /// Target lifetime key.
    pub(crate) entity: EntityKey,
    /// Updated transform component when changed or sampled.
    pub(crate) transform: Option<TransformComponent>,
    /// Updated parent component when changed.
    pub(crate) parent: Option<ParentComponent>,
    /// Updated model state component when changed.
    pub(crate) model_state: Option<ModelStateComponent>,
}

/// Receives reduction output around the world apply.
pub(crate) trait Sink {
    /// Sees the pre-event world before the world applies `event`.
    ///
    /// # Errors
    ///
    /// Returns [`ContractError`] when the sink cannot accept the event.
    fn before_event(&mut self, world: &World, event: &Event) -> Result<(), ContractError>;
    /// Receives each event after the world applies it.
    fn event(&mut self, event: Event);
    /// Receives a live transform update after the world applies it.
    ///
    /// The default converts the patch to an `entity.patch` event.
    fn transform_patch(&mut self, patch: TransformPatch) {
        let event = Event::Patch(PatchEvent {
            t_ms: patch.t_ms,
            seq: patch.seq,
            source: Some(patch.source),
            entity: patch.entity,
            set: ComponentMap {
                transform: patch.transform,
                parent: patch.parent,
                model_state: patch.model_state,
                ..ComponentMap::default()
            },
            clear: Vec::new(),
        });
        self.event(event);
    }
}

fn take_events(events: &mut Vec<Event>) -> Vec<Event> {
    std::mem::take(events)
}

/// Keeps every reduced event in emission order.
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct CollectSink {
    events: Vec<Event>,
}

#[cfg(test)]
impl CollectSink {
    /// Takes the buffered events, leaving an empty buffer.
    pub(crate) fn take_events(&mut self) -> Vec<Event> {
        take_events(&mut self.events)
    }
}

#[cfg(test)]
impl Sink for CollectSink {
    fn before_event(&mut self, _world: &World, _event: &Event) -> Result<(), ContractError> {
        Ok(())
    }

    fn event(&mut self, event: Event) {
        self.events.push(event);
    }
}

/// Drops every event while the world still advances.
///
/// Use it when a caller needs only the resulting world state, as the trim
/// pre-window pass does.
#[derive(Debug, Default)]
pub(crate) struct DiscardSink;

impl Sink for DiscardSink {
    fn before_event(&mut self, _world: &World, _event: &Event) -> Result<(), ContractError> {
        Ok(())
    }

    fn event(&mut self, _event: Event) {}

    fn transform_patch(&mut self, _patch: TransformPatch) {}
}

/// Keeps spawn, patch, remove, chat, and stat events for queries.
///
/// Live transform patches and timeline-only events still advance the world;
/// they carry no catalog data, so the sink drops them.
#[derive(Debug, Default)]
pub(crate) struct CatalogSink {
    events: Vec<Event>,
}

impl CatalogSink {
    /// Takes the buffered events, leaving an empty buffer.
    pub(crate) fn take_events(&mut self) -> Vec<Event> {
        take_events(&mut self.events)
    }
}

impl Sink for CatalogSink {
    fn before_event(&mut self, _world: &World, _event: &Event) -> Result<(), ContractError> {
        Ok(())
    }

    fn event(&mut self, event: Event) {
        // Allow list: a new event kind stays out of the catalog until it is
        // added here on purpose.
        if matches!(
            event,
            Event::Spawn(_) | Event::Patch(_) | Event::Remove(_) | Event::Chat(_) | Event::Stat(_)
        ) {
            self.events.push(event);
        }
    }

    fn transform_patch(&mut self, _patch: TransformPatch) {}
}
