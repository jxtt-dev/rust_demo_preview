//! Checkpoint shard records: entity state at a checkpoint boundary.

use serde::{Deserialize, Serialize};

use crate::contract::{ComponentMap, EntityKey};

/// One detached checkpoint record: lifetime key plus owned components.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointRecord {
    /// Lifetime key in `network:generation` form.
    pub(crate) entity: EntityKey,
    /// Owned component state at the checkpoint.
    pub(crate) components: ComponentMap,
}
