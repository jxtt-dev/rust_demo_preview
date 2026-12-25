//! Observation reduction into timeline events.
//!
//! [`Normalizer`] merges partial decoder observations.

mod emit;
mod entity;
mod inventory;
mod links;
mod merge;
mod sink;
mod transform;

#[cfg(test)]
pub(crate) use sink::CollectSink;
pub(crate) use sink::{CatalogSink, DiscardSink, Sink, TransformPatch};

use self::inventory::InventoryRoles;
use self::links::LinkIndex;
use self::transform::{partial_from_position, partial_from_tick};
use super::world::World;
use crate::contract::{
    ComponentMap, ContractError, CoverageGap, EntityKey, Event, EventSource, PatchEvent,
    validate_event_fields,
};
use crate::decode::{
    Observation, ObservationBody, PartialComponents, PositionPayload, TickPayload,
};
use crate::demo::Header;
use crate::limits::MAX_COLLECTION;
use std::collections::BTreeMap;

/// Time and provenance shared by every event that one observation produces.
#[derive(Debug)]
pub(super) struct ObservationContext {
    pub(super) t_ms: u64,
    pub(super) source: EventSource,
}

/// Closed set of reducer coverage gaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum GapKind {
    /// The recorded Steam ID matched more than one live entity.
    RecorderBinding,
    /// A container UID has no unique player-role binding.
    InventoryBinding,
    /// A stale duplicate item UID was removed from an unsupplied role.
    InventoryConflict,
    /// A tick arrived before anything named the recorder.
    TickParent,
}

impl GapKind {
    fn contract(self) -> crate::contract::CoverageGapKind {
        match self {
            Self::RecorderBinding => crate::contract::CoverageGapKind::RecorderBinding,
            Self::InventoryBinding => crate::contract::CoverageGapKind::InventoryBinding,
            Self::InventoryConflict => crate::contract::CoverageGapKind::InventoryConflict,
            Self::TickParent => crate::contract::CoverageGapKind::TickParent,
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Self::RecorderBinding => {
                "Recorder binding is ambiguous across active identities; the first binding stays"
            }
            Self::InventoryBinding => {
                "Inventory container UID has no prior unique player-role binding; contents unavailable"
            }
            Self::InventoryConflict => {
                "Inventory item UID present in a supplied container was still in an unsupplied role; stale duplicate removed to keep unique item placement"
            }
            Self::TickParent => {
                "Unbound PlayerTick: neither the header nor an inventory has named the recorder"
            }
        }
    }
}

/// Merge explicit partial observations into complete component replacements.
///
/// Recorder translation keeps the recorder's own tick position authoritative
/// and drops alternate samples for the same entity. Each observation emits its
/// primary event first; materialization or removal then emits dependent
/// reference replacements in ASCII entity-key order.
#[derive(Debug)]
pub(crate) struct Normalizer {
    duration_ms: u64,
    world: World,
    cursor: SourceCursor,
    recorder: RecorderBinding,
    pending: PendingObservations,
    links: LinkIndex,
    inventory: InventoryRoles,
    gaps: GapLog,
    unbound_ticks: u64,
}

/// Replay position in the source record stream.
#[derive(Debug, Default)]
pub(super) struct SourceCursor {
    last_time: u64,
    source_record: Option<u64>,
    sub_event: u64,
}

impl SourceCursor {
    pub(super) fn last_time(&self) -> u64 {
        self.last_time
    }

    fn check(&self, t_ms: u64, duration_ms: u64) -> Result<(), ContractError> {
        if t_ms < self.last_time || t_ms > duration_ms {
            return Err(ContractError::conflict("observation", "invalid time/order"));
        }
        Ok(())
    }

    fn mark(&mut self, t_ms: u64) {
        self.last_time = t_ms;
    }

    /// Assign the next sub-event ordinal within one source record.
    fn source_for(&mut self, raw: &EventSource) -> EventSource {
        if self.source_record != Some(raw.record) {
            self.source_record = Some(raw.record);
            self.sub_event = 0;
        }
        let source = EventSource {
            record: raw.record,
            offset: raw.offset,
            raw_type: raw.raw_type,
            sub_event: self.sub_event,
        };
        self.sub_event = self.sub_event.saturating_add(1);
        source
    }
}

/// Recorder identity binding.
#[derive(Debug)]
pub(super) struct RecorderBinding {
    local_client_id: Option<u64>,
    recorder_network: Option<u64>,
    /// The header gave a usable ID, so nothing else may name the recorder.
    named_by_header: bool,
}

impl RecorderBinding {
    fn new(local_client_id: Option<u64>) -> Self {
        Self {
            local_client_id,
            recorder_network: None,
            named_by_header: local_client_id.is_some_and(|id| id != 0),
        }
    }

    pub(super) fn named_by_header(&self) -> bool {
        self.named_by_header
    }

    /// Take `id` as the recorder, for a header that names none. The first
    /// identity stays; the player catalog reports a later, different one.
    pub(super) fn adopt(&mut self, id: u64) {
        self.local_client_id = Some(id);
    }

    pub(super) fn bound(&self) -> Option<u64> {
        self.recorder_network
    }

    pub(super) fn local_id(&self) -> Option<u64> {
        self.local_client_id
    }

    pub(super) fn clear_if(&mut self, network: u64) {
        if self.recorder_network == Some(network) {
            self.recorder_network = None;
        }
    }

    pub(super) fn set(&mut self, network: u64) {
        self.recorder_network = Some(network);
    }
}

/// Pre-spawn observations waiting for a network component.
#[derive(Debug, Default)]
pub(super) struct PendingObservations {
    inner: rustc_hash::FxHashMap<u64, PartialComponents>,
}

impl PendingObservations {
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.inner.len()
    }

    pub(super) fn remove(&mut self, network: u64) -> Option<PartialComponents> {
        self.inner.remove(&network)
    }

    pub(super) fn get_mut(&mut self, network: u64) -> Option<&mut PartialComponents> {
        self.inner.get_mut(&network)
    }

    /// Buffers a value for `network`, or rejects a new network at the limit.
    ///
    /// The limit check runs before any change, so a rejected insert leaves the
    /// map unchanged.
    fn try_insert(
        &mut self,
        network: u64,
        update: impl FnOnce(&mut PartialComponents),
    ) -> Result<(), ContractError> {
        if !self.inner.contains_key(&network) && self.inner.len() >= MAX_COLLECTION {
            return Err(ContractError::limit(
                "pending",
                "pending entities",
                MAX_COLLECTION as u64,
            ));
        }
        update(self.inner.entry(network).or_default());
        Ok(())
    }

    /// Buffers a newer observation; the newest value wins and older values
    /// fill only gaps.
    pub(super) fn buffer(
        &mut self,
        network: u64,
        supplied: &PartialComponents,
    ) -> Result<(), ContractError> {
        self.try_insert(network, |entry| {
            let previous = std::mem::take(entry);
            let mut latest = supplied.clone();
            latest.merge_from(&previous);
            *entry = latest;
        })
    }

    pub(super) fn take_into(&mut self, network: u64, target: &mut PartialComponents) {
        if let Some(entry) = self.inner.remove(&network) {
            entry.merge_into(target);
        }
    }
}

/// Coverage gaps keyed by kind; bounds are the first and last occurrence.
#[derive(Debug, Default)]
pub(super) struct GapLog {
    inner: BTreeMap<GapKind, (u64, u64)>,
}

impl GapLog {
    pub(super) fn log(&mut self, time: u64, kind: GapKind) {
        self.inner
            .entry(kind)
            .and_modify(|bounds| {
                bounds.0 = bounds.0.min(time);
                bounds.1 = bounds.1.max(time);
            })
            .or_insert((time, time));
    }

    /// Gaps sorted by kind, with first and last occurrence times.
    pub(super) fn coverage_gaps(&self) -> Vec<CoverageGap> {
        self.inner
            .iter()
            .map(|(kind, (from, to))| CoverageGap {
                kind: kind.contract(),
                from_ms: *from,
                to_ms: *to,
                detail: kind.detail().to_owned(),
            })
            .collect()
    }
}

impl Normalizer {
    /// Create a normalizer bound to `header` duration and recorder identity.
    pub(crate) fn new(header: &Header) -> Self {
        Self {
            duration_ms: header.duration_ms,
            world: World::new(),
            cursor: SourceCursor::default(),
            recorder: RecorderBinding::new(header.local_client_id),
            pending: PendingObservations::default(),
            links: LinkIndex::default(),
            inventory: InventoryRoles::default(),
            gaps: GapLog::default(),
            unbound_ticks: 0,
        }
    }

    /// Normalize one observation, sending its events to `sink`.
    ///
    /// The world advances identically for every sink; each sink keeps what it
    /// needs. Live position and tick samples on spawned entities emit a
    /// compact transform patch instead of a full event.
    ///
    /// # Errors
    ///
    /// Returns [`ContractError`] on out-of-order observations or invalid data.
    pub(crate) fn observe(
        &mut self,
        observation: Observation,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        self.cursor.check(observation.t_ms, self.duration_ms)?;
        self.cursor.mark(observation.t_ms);
        let Observation { t_ms, source, body } = observation;
        let ctx = ObservationContext { t_ms, source };
        match body {
            ObservationBody::Chat(payload) => self.emit_chat(&ctx, payload, sink)?,
            ObservationBody::Stat(payload) => self.emit_stat(&ctx, payload, sink)?,
            ObservationBody::Effect(payload) => self.emit_effect(&ctx, payload, sink)?,
            ObservationBody::Convar(payload) => self.emit_convar(&ctx, payload, sink)?,
            ObservationBody::Flags(payload) => self.emit_flags(&ctx, &payload, sink)?,
            ObservationBody::Sync(payload) => self.emit_sync(&ctx, &payload, sink)?,
            ObservationBody::Group(payload) => self.emit_group(&ctx, &payload, sink)?,
            ObservationBody::Token(payload) => self.emit_token(&ctx, &payload, sink)?,
            ObservationBody::Voice(payload) => self.emit_voice(&ctx, payload, sink)?,
            ObservationBody::Tick(tick) => self.reduce_tick(&ctx, &tick, sink)?,
            ObservationBody::Remove { network, mode } => {
                let network = network.get();
                if self.observe_remove(&ctx, network, mode, sink)? {
                    self.refresh_followers(&ctx, network, sink)?;
                }
            }
            ObservationBody::Entity(mut update) => {
                let network = update.network.get();
                let supplied = update.components.take();
                let cleared = std::mem::take(&mut update.clear);
                let rpc = update.inventory_update.take();
                let parts = supplied.map_or_default(|boxed| *boxed);
                if self.observe_entity_state(&ctx, network, parts, cleared, rpc, sink)? {
                    self.refresh_followers(&ctx, network, sink)?;
                }
            }
            ObservationBody::Position { network, sample } => {
                self.reduce_position(&ctx, network.get(), &sample, sink)?;
            }
        }
        Ok(())
    }

    fn reduce_tick(
        &mut self,
        ctx: &ObservationContext,
        tick: &TickPayload,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        let Some(network) = self.recorder.bound() else {
            self.unbound_ticks = self.unbound_ticks.saturating_add(1);
            if !self.recorder.named_by_header() {
                self.gaps.log(ctx.t_ms, GapKind::TickParent);
            }
            return Ok(());
        };
        if let Some(key) = self.world.networks().get(&network).copied() {
            let set = self.live_tick_set(network, key, tick);
            self.emit_live_patch(ctx, key, set, sink)?;
        } else {
            let supplied = partial_from_tick(tick);
            self.observe_entity_state(ctx, network, supplied, Vec::new(), None, sink)?;
        }
        Ok(())
    }

    fn reduce_position(
        &mut self,
        ctx: &ObservationContext,
        network: u64,
        sample: &PositionPayload,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        if let Some(key) = self.world.networks().get(&network).copied() {
            let set = self.live_position_set(network, key, sample);
            self.emit_live_patch(ctx, key, set, sink)?;
        } else {
            let supplied = partial_from_position(sample);
            self.observe_entity_state(ctx, network, supplied, Vec::new(), None, sink)?;
        }
        Ok(())
    }

    fn emit_live_patch(
        &mut self,
        ctx: &ObservationContext,
        key: EntityKey,
        set: ComponentMap,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        if set.is_empty() {
            return Ok(());
        }
        let seq = self.next_seq();
        let source = self.next_source(&ctx.source);
        let patch = TransformPatch {
            t_ms: ctx.t_ms,
            seq,
            source: source.clone(),
            entity: key,
            transform: set.transform.clone(),
            parent: set.parent.clone(),
            model_state: set.model_state.clone(),
        };
        let event = Event::Patch(PatchEvent {
            t_ms: ctx.t_ms,
            seq,
            source: Some(source),
            entity: key,
            set,
            clear: Vec::new(),
        });
        validate_event_fields(&event, self.duration_ms)?;
        sink.before_event(&self.world, &event)?;
        self.world.apply_validated(&event)?;
        sink.transform_patch(patch);
        Ok(())
    }

    /// Coverage gaps sorted by kind, with first and last occurrence times.
    pub(crate) fn coverage_gaps(&self) -> Vec<CoverageGap> {
        self.gaps.coverage_gaps()
    }

    /// Rejection notes that the gaps and events do not carry.
    pub(crate) fn warning_diagnostics(&self) -> Vec<String> {
        if self.unbound_ticks == 0 {
            return Vec::new();
        }
        vec![format!(
            "{} tick(s) dropped while no recorder network was bound.",
            self.unbound_ticks
        )]
    }

    /// Borrow the current visible world state.
    pub(crate) fn world(&self) -> &World {
        &self.world
    }

    /// Mutable world access for test drivers that replay finished events.
    #[cfg(test)]
    pub(crate) fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

#[cfg(test)]
mod tests;
