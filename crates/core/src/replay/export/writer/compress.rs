//! Shard compression on the thread pool, off the archive thread.
//!
//! The archive thread hands every sealed shard to the pool and goes on with the
//! next batch. Results come back in the order the shards were handed over, and
//! the number of shards in flight is bounded, so memory stays bounded too.
//!
//! The buffer of a compressed shard comes back with its result and is used for
//! a later shard. Shards are several megabytes, and a fresh allocation of that
//! size faults in every page again.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, sync_channel};

use zip::CompressionMethod;

use super::super::shard::ShardEntry;
use crate::replay::zip::{FAST_DEFLATE_LEVEL, PreparedEntry, compress_entry};
use crate::replay::{PipelineError, ReplayError};

/// Most emptied buffers kept for reuse; further ones are freed.
const MAX_SPARE_BUFFERS: usize = 4;

/// Most shards that are compressing or compressed but not yet collected.
const MAX_SHARDS_IN_FLIGHT: usize = 16;

/// Result of one compression task: the entry and the emptied input buffer.
type Compressed = (Result<PreparedEntry, ReplayError>, Vec<u8>);

/// Bounded, ordered queue of shards that the thread pool compresses.
#[derive(Default)]
pub(super) struct ShardCompressor {
    /// One result lane per shard in flight, oldest first.
    in_flight: VecDeque<Receiver<Compressed>>,
    /// Empty buffers of collected shards.
    spare: Vec<Vec<u8>>,
}

impl ShardCompressor {
    /// Number of shards that were handed over and not yet collected.
    pub(super) fn len(&self) -> usize {
        self.in_flight.len()
    }

    /// Give `buffer` an already used allocation when it has none.
    pub(super) fn refill(&mut self, buffer: &mut Vec<u8>) {
        if buffer.capacity() == 0
            && let Some(spare) = self.spare.pop()
        {
            *buffer = spare;
        }
    }

    /// Take every spare buffer; [`Self::give_back`] returns the unused ones.
    pub(super) fn take_spares(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.spare)
    }

    /// Return buffers from [`Self::take_spares`].
    pub(super) fn give_back(&mut self, buffers: Vec<Vec<u8>>) {
        self.spare.extend(buffers);
    }

    /// Start compressing `entry`.
    ///
    /// Returns the oldest finished shard, after waiting for it, when the queue
    /// is full.
    pub(super) fn push(&mut self, entry: ShardEntry) -> Result<Option<PreparedEntry>, ReplayError> {
        let oldest = if self.in_flight.len() >= MAX_SHARDS_IN_FLIGHT {
            self.pop()?
        } else {
            None
        };
        let (sender, receiver) = sync_channel(1);
        rayon::spawn(move || {
            // A panic must not abort the process; it drops the sender, and
            // `pop` reports it.
            let _ = catch_unwind(AssertUnwindSafe(move || {
                let ShardEntry { path, mut bytes } = entry;
                let result = compress_entry(
                    path,
                    &bytes,
                    CompressionMethod::Deflated,
                    FAST_DEFLATE_LEVEL,
                );
                bytes.clear();
                // The receiver is gone after an earlier error, which wins.
                let _ = sender.send((result, bytes));
            }));
        });
        self.in_flight.push_back(receiver);
        Ok(oldest)
    }

    /// Wait for the oldest shard in flight; `None` when the queue is empty.
    pub(super) fn pop(&mut self) -> Result<Option<PreparedEntry>, ReplayError> {
        let Some(receiver) = self.in_flight.pop_front() else {
            return Ok(None);
        };
        let (result, buffer) = receiver
            .recv()
            .map_err(|_| PipelineError::StagePanicked { stage: "archive" })?;
        if self.spare.len() < MAX_SPARE_BUFFERS {
            self.spare.push(buffer);
        }
        result.map(Some)
    }
}
