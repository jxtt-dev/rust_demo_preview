//! Required viewer assets: the prefab, grade, skin, and model combinations a replay uses.

use rustc_hash::FxHashSet;

use crate::contract::{self, Event};
use crate::limits::MAX_MANIFEST_BYTES;
use crate::state::World;

/// Serialized byte budget for the required-asset list.
///
/// The manifest limit is 4 MiB ([`MAX_MANIFEST_BYTES`]). Decor reserves 2 MiB
/// (`terrain::decor`), so the indexes and the required assets share the other
/// 2 MiB. The required assets take half of that: 1 MiB.
pub(super) const ASSET_BYTE_BUDGET: usize = MAX_MANIFEST_BYTES / 4;

/// One required viewer asset combination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct RequiredAsset {
    /// Prefab identifier.
    pub(crate) prefab_id: u32,
    /// Building grade when the entity is a building.
    pub(crate) grade: Option<i32>,
    /// Skin identifier when set.
    pub(crate) skin_id: Option<u64>,
    /// Building model identifier when set.
    pub(crate) model_id: Option<u64>,
}

/// Required asset combinations with the serialized byte total.
#[derive(Debug, Default)]
pub(crate) struct RequiredAssets {
    /// Accepted combinations.
    seen: FxHashSet<RequiredAsset>,
    /// Serialized array bytes of `seen`, including the separators.
    bytes: usize,
    /// Distinct combinations that did not fit the byte budget.
    dropped: FxHashSet<RequiredAsset>,
}

impl RequiredAssets {
    /// Add one combination when it is new and fits the byte budget.
    pub(super) fn insert(&mut self, asset: RequiredAsset) {
        if self.seen.contains(&asset) {
            return;
        }
        let size = serialized_len(asset) + usize::from(!self.seen.is_empty());
        if self.bytes + size > ASSET_BYTE_BUDGET {
            self.dropped.insert(asset);
            return;
        }
        self.seen.insert(asset);
        self.bytes += size;
    }

    /// Sort the combinations and return the coverage warning when some were
    /// dropped.
    pub(super) fn into_manifest(self) -> (Vec<contract::RequiredAsset>, Option<String>) {
        let mut sorted: Vec<RequiredAsset> = self.seen.into_iter().collect();
        sorted.sort_unstable();
        let assets = sorted.into_iter().map(to_contract).collect();
        let warning = (!self.dropped.is_empty()).then(|| {
            format!(
                "{} required asset combination(s) dropped at the manifest byte budget.",
                self.dropped.len()
            )
        });
        (assets, warning)
    }
}

/// Record the asset combination of the spawned or patched entity.
pub(crate) fn observe_assets(assets: &mut RequiredAssets, world: &World, event: &Event) {
    let entity = match event {
        Event::Spawn(body) => body.entity,
        Event::Patch(body) => body.entity,
        _ => return,
    };
    let Some(live) = world.entities().get(&entity) else {
        return;
    };
    let Some(network) = live.network.as_ref() else {
        return;
    };
    let Some(prefab) = network.prefab_id.0 else {
        return;
    };
    let grade = live.building.as_ref().and_then(|building| building.grade.0);
    let skin = live.skin.as_ref().map(|skin| skin.id.0);
    let model = live
        .building
        .as_ref()
        .and_then(|building| building.model_id.0.as_ref().map(|v| v.0));
    assets.insert(RequiredAsset {
        prefab_id: prefab,
        grade,
        skin_id: skin,
        model_id: model,
    });
}

fn to_contract(item: RequiredAsset) -> contract::RequiredAsset {
    contract::RequiredAsset {
        prefab_id: item.prefab_id,
        grade: contract::Req(item.grade),
        skin_id: contract::Req(item.skin_id.map(contract::U64Str)),
        model_id: contract::Req(item.model_id.map(contract::U64Str)),
    }
}

fn serialized_len(item: RequiredAsset) -> usize {
    serde_json::to_vec(&to_contract(item))
        .expect("a required asset always serializes")
        .len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(prefab_id: u32) -> RequiredAsset {
        RequiredAsset {
            prefab_id,
            grade: Some(i32::MAX),
            skin_id: Some(u64::MAX),
            model_id: Some(u64::MAX),
        }
    }

    #[test]
    fn assets_stop_at_the_byte_budget_with_one_warning() {
        let total = 60_000_u32;
        let mut assets = RequiredAssets::default();
        // Each combination arrives twice, so a repeat of a dropped combination
        // must not count again.
        for _ in 0..2 {
            for prefab_id in 0..total {
                assets.insert(asset(prefab_id));
            }
        }
        let kept = assets.seen.len();
        assert!(kept > 0, "some assets fit the budget");
        assert!(kept < total as usize, "the budget stops the list");
        assert_eq!(assets.dropped.len(), total as usize - kept);
        assert!(
            assets.bytes <= ASSET_BYTE_BUDGET,
            "the list stays in budget"
        );
        let (list, warning) = assets.into_manifest();
        assert_eq!(list.len(), kept);
        assert_eq!(
            warning.expect("a capped list warns"),
            format!(
                "{} required asset combination(s) dropped at the manifest byte budget.",
                total as usize - kept
            )
        );
    }

    #[test]
    fn repeated_assets_do_not_charge_the_budget_twice() {
        let mut assets = RequiredAssets::default();
        assets.insert(asset(1));
        let bytes = assets.bytes;
        assets.insert(asset(1));
        assert_eq!(assets.bytes, bytes);
        assert_eq!(assets.seen.len(), 1);
        assert!(assets.dropped.is_empty());
    }
}
