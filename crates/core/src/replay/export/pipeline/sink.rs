//! Export-side sink: buffers reduction output for the archive thread.
//!
//! The sink buffers export records and activity rows, flushes due checkpoints
//! before the world applies each event, and queues batches for the archive thread.

use rustc_hash::FxHashSet;

use super::super::encode::ExportItem;
use super::super::writer::{ActivityRow, CheckpointJob};
use super::WriterMessage;
use crate::contract::{ContractError, EntityKey, Event};
use crate::limits::CHECKPOINT_INTERVAL_MS;
use crate::state::{self, Sink, TransformPatch, World};

/// Buffered export items that trigger a flush to the archive lane.
pub(super) const EVENT_BATCH_ITEMS: usize = 16_384;

/// Start of the items added by one observation.
///
/// A flush between the mark and the read keeps only the items that follow the
/// flush, so one observation must not span more than one flush.
#[derive(Debug, Clone, Copy)]
struct EventMark {
    /// Flush generation at the time of the mark.
    generation: u64,
    /// Buffered item count at the time of the mark.
    len: usize,
}

/// Export-side sink owning the reduction output in `run_export_pipeline`.
pub(crate) struct ExportSink {
    /// Buffered export records, pre-allocated to [`EVENT_BATCH_ITEMS`].
    pub(super) pending_events: Vec<ExportItem>,
    /// Buffered activity rows.
    pub(super) pending_activity: Vec<ActivityRow>,
    /// Reusable activity JSON buffer.
    activity_reuse: Vec<u8>,
    /// Lifetime keys already recorded as dead.
    died: FxHashSet<EntityKey>,
    /// Lifetime keys already recorded as disconnected.
    disconnected: FxHashSet<EntityKey>,
    /// Next activity sequence number.
    next_activity_seq: u64,
    /// Next checkpoint index to emit.
    checkpoints_meta: usize,
    /// Next checkpoint boundary in milliseconds.
    next_checkpoint: u64,
    /// Number of times `pending_events` was drained.
    flushes: u64,
    /// Mark of the observation that is currently running.
    observation_start: Option<EventMark>,
    /// Recording duration in milliseconds.
    duration_ms: u64,
    /// Queued reduction batches for the archive thread.
    out: Vec<WriterMessage>,
}

impl ExportSink {
    /// Create an empty sink for a recording of `duration_ms`.
    pub(crate) fn new(duration_ms: u64) -> Self {
        Self {
            pending_events: Vec::with_capacity(EVENT_BATCH_ITEMS),
            pending_activity: Vec::new(),
            activity_reuse: Vec::new(),
            died: FxHashSet::default(),
            disconnected: FxHashSet::default(),
            next_activity_seq: 0,
            checkpoints_meta: 1,
            next_checkpoint: CHECKPOINT_INTERVAL_MS,
            flushes: 0,
            observation_start: None,
            duration_ms,
            out: Vec::new(),
        }
    }

    /// Take the queued reduction batches, leaving an empty queue.
    pub(crate) fn drain(&mut self) -> Vec<WriterMessage> {
        std::mem::take(&mut self.out)
    }

    /// Mark the newest buffered event before an observation.
    pub(super) fn mark(&mut self) {
        self.observation_start = Some(EventMark {
            generation: self.flushes,
            len: self.pending_events.len(),
        });
    }

    /// Items buffered by the current observation, including items after a
    /// flush. Takes the mark, so each observation must call [`Self::mark`]
    /// first and read its items once.
    pub(super) fn new_items(&mut self) -> &[ExportItem] {
        let mark = self
            .observation_start
            .take()
            .expect("an observation marks the sink before it reads its items");
        let start = if mark.generation == self.flushes {
            mark.len
        } else {
            0
        };
        &self.pending_events[start..]
    }

    /// Queue buffered events and activity rows for the archive lane.
    pub(crate) fn flush_pending(&mut self) {
        if !self.pending_events.is_empty() {
            let batch = std::mem::replace(
                &mut self.pending_events,
                Vec::with_capacity(EVENT_BATCH_ITEMS),
            );
            self.out.push(WriterMessage::Events(batch));
            self.flushes += 1;
        }
        if !self.pending_activity.is_empty() {
            let act = std::mem::take(&mut self.pending_activity);
            self.out.push(WriterMessage::Activity(act));
        }
    }

    /// Queue every checkpoint boundary up to the end of the recording, then
    /// the buffered output.
    pub(crate) fn flush_to_end(&mut self, world: &World) {
        self.flush_checkpoints(world, u64::MAX);
        self.flush_pending();
    }

    /// Queue every checkpoint due at `t_ms`, flushing first.
    fn flush_checkpoints(&mut self, world: &World, t_ms: u64) {
        while self.next_checkpoint < t_ms && self.next_checkpoint <= self.duration_ms {
            let at = self.next_checkpoint;
            self.flush_pending();
            let arcs = world.snapshot_arcs_unsorted();
            self.out.push(WriterMessage::Checkpoint(CheckpointJob {
                checkpoint_index: self.checkpoints_meta,
                at,
                after_seq: world.after_seq(),
                entity_count: world.entities().len() as u64,
                records: arcs,
            }));
            self.checkpoints_meta += 1;
            self.next_checkpoint += CHECKPOINT_INTERVAL_MS;
        }
    }
}

impl Sink for ExportSink {
    fn before_event(&mut self, world: &World, event: &Event) -> Result<(), ContractError> {
        self.flush_checkpoints(world, event.t_ms());
        let mut died = std::mem::take(&mut self.died);
        let mut disconnected = std::mem::take(&mut self.disconnected);
        let mut next_seq = self.next_activity_seq;
        let derived = state::derive_activity(
            world.entities(),
            event,
            &mut died,
            &mut disconnected,
            &mut next_seq,
        );
        self.died = died;
        self.disconnected = disconnected;
        self.next_activity_seq = next_seq;
        for derived in derived {
            self.activity_reuse.clear();
            serde_json::to_writer(&mut self.activity_reuse, &derived)
                .map_err(|error| ContractError::json("activity", error.to_string()))?;
            self.activity_reuse.push(b'\n');
            let bytes = self.activity_reuse.clone();
            self.pending_activity.push(ActivityRow {
                t_ms: derived.t_ms,
                seq: derived.seq,
                bytes,
            });
        }
        Ok(())
    }

    fn event(&mut self, event: Event) {
        self.pending_events.push(ExportItem::Full(Box::new(event)));
    }

    fn transform_patch(&mut self, patch: TransformPatch) {
        self.pending_events
            .push(ExportItem::TransformPatch(Box::new(patch)));
    }
}
