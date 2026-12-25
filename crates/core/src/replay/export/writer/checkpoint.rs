//! Checkpoint line cache.
//!
//! A checkpoint holds every visible entity, and most entities do not change
//! between two checkpoints. The world shares each component map through an
//! [`Arc`] and copies it before a change, so a map that is still the same
//! allocation also has the same content and the same encoded line.

use std::sync::Arc;

use rayon::prelude::*;
use rustc_hash::FxHashMap;

use super::super::encode::encode_checkpoint_line;
use crate::contract::{ComponentMap, EntityKey};
use crate::replay::ReplayError;

/// One encoded checkpoint record and the state that it was encoded from.
pub(super) struct CheckpointLine {
    /// Lifetime key.
    entity: EntityKey,
    /// Encoded state. Holding it forces the world to copy it before a change,
    /// which keeps the pointer comparison sound.
    components: Arc<ComponentMap>,
    /// The `\n`-terminated JSONL line.
    pub(super) bytes: Vec<u8>,
}

/// Encoded lines of the previous checkpoint, by entity.
#[derive(Default)]
pub(super) struct CheckpointCache {
    lines: FxHashMap<EntityKey, CheckpointLine>,
}

impl CheckpointCache {
    /// Encode `records` in their order, in parallel for the changed entities.
    ///
    /// Takes the cached lines, so [`Self::store`] must receive the result
    /// before the next call reuses them.
    pub(super) fn encode(
        &mut self,
        records: Vec<(EntityKey, Arc<ComponentMap>)>,
        checkpoint_index: usize,
    ) -> Result<Vec<CheckpointLine>, ReplayError> {
        let mut previous = std::mem::take(&mut self.lines);
        let matched: Vec<_> = records
            .into_iter()
            .map(|(entity, components)| {
                let reused = previous
                    .remove(&entity)
                    .filter(|line| Arc::ptr_eq(&line.components, &components));
                (entity, components, reused)
            })
            .collect();
        matched
            .into_par_iter()
            .map(|(entity, components, reused)| {
                if let Some(line) = reused {
                    return Ok(line);
                }
                let bytes = encode_checkpoint_line(entity, &components, checkpoint_index)?;
                Ok(CheckpointLine {
                    entity,
                    components,
                    bytes,
                })
            })
            .collect()
    }

    /// Keep the lines of one checkpoint for the next one.
    pub(super) fn store(&mut self, lines: Vec<CheckpointLine>) {
        self.lines = lines.into_iter().map(|line| (line.entity, line)).collect();
    }
}
