//! World snapshots of one live session, stored without a copy of the world.
//!
//! The reducer keeps entity state behind [`Arc`] and copies it only on a
//! change. Two checkpoints that hold the same pointer hold the same state, so
//! the store keeps each version once and can answer with the difference between
//! any two checkpoints.

use std::cmp::Ordering;
use std::sync::Arc;

use crate::contract::{ComponentMap, EntityKey};

/// One entity state, shared by every checkpoint that holds it.
#[derive(Clone)]
pub(super) struct Version {
    pub(super) entity: EntityKey,
    pub(super) components: Arc<ComponentMap>,
}

/// Rows that turn one checkpoint into another.
pub(super) struct CheckpointDelta {
    /// Rows that are new or changed.
    pub(super) changed: Vec<Version>,
    /// Entities that are gone.
    pub(super) removed: Vec<EntityKey>,
}

/// Every checkpoint of one session; checkpoint 0 is the empty world.
pub(super) struct CheckpointStore {
    versions: Vec<Version>,
    /// Version numbers per checkpoint, in [`order`] of the entity key.
    lists: Vec<Box<[u32]>>,
}

/// Sort order of the stored lists. It only has to be total and fast.
fn order(left: EntityKey, right: EntityKey) -> Ordering {
    (left.network(), left.generation()).cmp(&(right.network(), right.generation()))
}

impl CheckpointStore {
    pub(super) fn new() -> Self {
        Self {
            versions: Vec::new(),
            lists: vec![Box::default()],
        }
    }

    /// Add the next checkpoint.
    pub(super) fn push(&mut self, mut records: Vec<(EntityKey, Arc<ComponentMap>)>) {
        records.sort_unstable_by(|left, right| order(left.0, right.0));
        let mut list = Vec::with_capacity(records.len());
        let previous = self
            .lists
            .last()
            .expect("the store starts with a checkpoint");
        let mut known = previous.iter().copied().peekable();
        for (entity, components) in records {
            while known
                .next_if(|id| order(self.versions[*id as usize].entity, entity).is_lt())
                .is_some()
            {}
            let same = known.next_if(|id| {
                let version = &self.versions[*id as usize];
                version.entity == entity && Arc::ptr_eq(&version.components, &components)
            });
            list.push(same.unwrap_or_else(|| {
                self.versions.push(Version { entity, components });
                u32::try_from(self.versions.len() - 1)
                    .expect("a session holds fewer than 2^32 entity versions")
            }));
        }
        self.lists.push(list.into());
    }

    /// Number of checkpoints, with the empty first one.
    pub(super) fn len(&self) -> usize {
        self.lists.len()
    }

    /// Difference from checkpoint `base` to checkpoint `index`.
    pub(super) fn delta(&self, base: usize, index: usize) -> Option<CheckpointDelta> {
        let (from, to) = (self.lists.get(base)?, self.lists.get(index)?);
        let mut delta = CheckpointDelta {
            changed: Vec::new(),
            removed: Vec::new(),
        };
        let mut old = from.iter().map(|id| (*id, self.version(*id))).peekable();
        for id in to {
            let version = self.version(*id);
            while let Some((_, gone)) =
                old.next_if(|(_, before)| order(before.entity, version.entity).is_lt())
            {
                delta.removed.push(gone.entity);
            }
            let before = old.next_if(|(_, before)| before.entity == version.entity);
            if before.is_none_or(|(before, _)| before != *id) {
                delta.changed.push(version.clone());
            }
        }
        delta.removed.extend(old.map(|(_, gone)| gone.entity));
        Some(delta)
    }

    /// Number of versions that start at each checkpoint, and every version in
    /// that order with the first checkpoint that no longer holds it.
    pub(super) fn lifetimes(&self) -> (Vec<usize>, Vec<(Version, u32)>) {
        let mut versions: Vec<(Version, u32)> =
            self.versions.iter().map(|v| (v.clone(), 0)).collect();
        let mut births = Vec::with_capacity(self.lists.len());
        let mut end = 0;
        for list in &self.lists {
            end += 1;
            let mut born = 0;
            for id in list {
                let version = &mut versions[*id as usize].1;
                born += usize::from(*version == 0);
                *version = end;
            }
            births.push(born);
        }
        (births, versions)
    }

    fn version(&self, id: u32) -> &Version {
        &self.versions[id as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(network: u64) -> EntityKey {
        EntityKey::new(network, 0).expect("key")
    }

    fn keys(rows: &[Version]) -> Vec<u64> {
        rows.iter().map(|row| row.entity.network()).collect()
    }

    #[test]
    fn a_delta_holds_only_changed_and_removed_rows() {
        let state = || Arc::new(ComponentMap::default());
        let (kept, old, new) = (state(), state(), state());
        let mut store = CheckpointStore::new();
        store.push(vec![
            (key(9), Arc::clone(&kept)),
            (key(2), Arc::clone(&old)),
            (key(1), state()),
        ]);
        store.push(vec![(key(2), new), (key(9), kept), (key(5), state())]);
        assert_eq!(store.versions.len(), 5, "the kept row is stored once");

        let forward = store.delta(1, 2).expect("both exist");
        assert_eq!(keys(&forward.changed), [2, 5]);
        assert_eq!(forward.removed, [key(1)]);
        let back = store.delta(2, 1).expect("both exist");
        assert_eq!(keys(&back.changed), [1, 2]);
        assert_eq!(back.removed, [key(5)]);
        let full = store.delta(0, 2).expect("both exist");
        assert_eq!(keys(&full.changed), [2, 5, 9]);
        assert_eq!(full.removed.len(), 0);
        assert!(store.delta(2, 2).expect("same").changed.is_empty());
        assert!(store.delta(0, 3).is_none());
    }
}
