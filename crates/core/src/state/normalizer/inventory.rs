//! Inventory role binding from RPC updates.
//!
//! Tracks unbound containers and repairs duplicate item UIDs.

use super::Normalizer;
use crate::contract::{
    ComponentMap, ComponentName, Container, ContractError, InventoryComponent, Item, Req,
};
use crate::decode::{InventoryUpdate, PartialComponents, PartialInventory};
use crate::limits::MAX_COLLECTION;
use rustc_hash::{FxHashMap, FxHashSet};

pub(super) fn is_inventory_empty(inventory: &PartialInventory) -> bool {
    inventory.main.is_none() && inventory.belt.is_none() && inventory.wear.is_none()
}

/// Container slot on a player inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Main,
    Belt,
    Wear,
}

impl Role {
    const ALL: [Self; 3] = [Self::Main, Self::Belt, Self::Wear];

    fn component(self, inventory: &InventoryComponent) -> Option<&Container> {
        match self {
            Self::Main => inventory.main.0.as_ref(),
            Self::Belt => inventory.belt.0.as_ref(),
            Self::Wear => inventory.wear.0.as_ref(),
        }
    }

    fn partial(self, partial: &PartialInventory) -> Option<&Container> {
        match self {
            Self::Main => partial.main.as_ref(),
            Self::Belt => partial.belt.as_ref(),
            Self::Wear => partial.wear.as_ref(),
        }
    }

    fn partial_mut(self, partial: &mut PartialInventory) -> &mut Option<Container> {
        match self {
            Self::Main => &mut partial.main,
            Self::Belt => &mut partial.belt,
            Self::Wear => &mut partial.wear,
        }
    }
}

/// Owned inventory role bindings for unbound RPC containers.
#[derive(Debug, Default)]
pub(super) struct InventoryRoles {
    unbound: FxHashMap<u64, FxHashSet<Option<u64>>>,
    /// Total number of tracked UIDs across every network. Kept in step with
    /// the sets so that the limit check does not scan them.
    total: usize,
}

impl InventoryRoles {
    pub(super) fn forget(&mut self, network: u64, known: Option<&FxHashSet<u64>>) {
        let Some(pending) = self.unbound.get_mut(&network) else {
            return;
        };
        let before = pending.len();
        if let Some(known) = known {
            pending.retain(|uid| !uid.is_some_and(|value| known.contains(&value)));
            self.total -= before - pending.len();
            if !pending.is_empty() {
                return;
            }
        } else {
            pending.clear();
            self.total -= before;
        }
        self.unbound.remove(&network);
    }

    pub(super) fn track_unbound(
        &mut self,
        network: u64,
        uid: Option<u64>,
    ) -> Result<(), ContractError> {
        if self.count() >= MAX_COLLECTION && !self.contains(network, uid) {
            return Err(ContractError::limit(
                "inventory",
                "unbound inventory UIDs",
                MAX_COLLECTION as u64,
            ));
        }
        if self.unbound.entry(network).or_default().insert(uid) {
            self.total += 1;
        }
        Ok(())
    }

    fn contains(&self, network: u64, uid: Option<u64>) -> bool {
        self.unbound
            .get(&network)
            .is_some_and(|pending| pending.contains(&uid))
    }

    fn count(&self) -> usize {
        self.total
    }
}

pub(super) fn merge_inventory_field(
    old: &ComponentMap,
    supplied: &mut PartialComponents,
    replacements: &mut ComponentMap,
    clear: &mut Vec<ComponentName>,
) {
    let Some(update) = supplied.inventory.take() else {
        return;
    };
    let inventory = crate::contract::InventoryComponent {
        main: Req(update.main),
        belt: Req(update.belt),
        wear: Req(update.wear),
    };
    if inventory.main.0.is_none() && inventory.belt.0.is_none() && inventory.wear.0.is_none() {
        super::merge::push_clear(old, clear, ComponentName::Inventory);
        return;
    }
    replacements.inventory = Some(Box::new(inventory));
}

/// Container UIDs of a complete inventory, used to forget repaired entries.
pub(super) fn container_uids(inventory: &InventoryComponent) -> FxHashSet<u64> {
    let mut known = FxHashSet::default();
    for role in Role::ALL {
        if let Some(uid) = role.component(inventory).and_then(|c| c.uid.0) {
            known.insert(uid.0);
        }
    }
    known
}

impl Normalizer {
    pub(super) fn inventory_update(
        &mut self,
        network: u64,
        update: InventoryUpdate,
        inventory: Option<&crate::contract::InventoryComponent>,
        time: u64,
    ) -> Result<PartialInventory, ContractError> {
        let mut seen: FxHashSet<u64> = FxHashSet::default();
        let mut replacements = PartialInventory::default();
        let mut supplied_items: FxHashSet<u64> = FxHashSet::default();
        for container in update.containers {
            let uid = container.uid.0.map(|value| value.0);
            // Two absent container UIDs are both unknown; only a repeated
            // known UID is a conflict.
            if let Some(uid) = uid
                && !seen.insert(uid)
            {
                return Err(ContractError::conflict(
                    "inventory",
                    "duplicate inventory container UID in RPC",
                ));
            }
            if let Some(role) = unique_role(inventory, uid) {
                for item in &container.items {
                    if let Some(uid) = item.uid.0 {
                        supplied_items.insert(uid.0);
                    }
                }
                *role.partial_mut(&mut replacements) = Some(container);
            } else {
                self.inventory.track_unbound(network, uid)?;
                self.gaps.log(time, super::GapKind::InventoryBinding);
            }
        }
        self.repair_unsupplied(inventory, &mut replacements, &supplied_items, time);
        Ok(replacements)
    }

    /// Completes an RPC inventory update into a full replacement.
    ///
    /// An RPC carries only the containers it changes. The known containers fill
    /// the roles it did not supply, with stale duplicate items removed. The
    /// result replaces the known inventory as one complete value.
    fn repair_unsupplied(
        &mut self,
        inventory: Option<&crate::contract::InventoryComponent>,
        replacements: &mut PartialInventory,
        supplied_items: &FxHashSet<u64>,
        time: u64,
    ) {
        let Some(inventory) = inventory else {
            return;
        };
        for role in Role::ALL {
            if role.partial(replacements).is_some() {
                continue;
            }
            let Some(container) = role.component(inventory) else {
                continue;
            };
            let kept: Vec<Item> = container
                .items
                .iter()
                .filter(|item| {
                    item.uid
                        .0
                        .is_none_or(|uid| !supplied_items.contains(&uid.0))
                })
                .cloned()
                .collect();
            if kept.len() != container.items.len() {
                self.gaps.log(time, super::GapKind::InventoryConflict);
            }
            *role.partial_mut(replacements) = Some(Container {
                uid: container.uid.clone(),
                slots: container.slots.clone(),
                items: kept,
            });
        }
    }
}

/// The one role whose bound container has the given UID. Zero and absent UIDs
/// match nothing, and a UID that several roles claim is not unique.
fn unique_role(inventory: Option<&InventoryComponent>, uid: Option<u64>) -> Option<Role> {
    let inventory = inventory?;
    let uid = uid.filter(|uid| *uid != 0)?;
    let mut found = None;
    for role in Role::ALL {
        if role
            .component(inventory)
            .is_some_and(|known| known.uid.0.is_some_and(|known| known.0 == uid))
        {
            if found.is_some() {
                return None;
            }
            found = Some(role);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{Container, Event, Item, ItemUid, PlayerComponent, SteamId, U64Str};
    use crate::decode::PartialInventory;
    use crate::state::CollectSink;
    use crate::state::test_helpers::*;

    fn test_item(uid: u64, item_id: i32, slot: i32, amount: i32) -> Item {
        Item {
            uid: Req(Some(ItemUid(uid))),
            item_id: Req(Some(item_id)),
            slot: Req(Some(slot)),
            amount: Req(Some(amount)),
            skin_id: Req(Some(U64Str(0))),
            shortname: Req::null(),
            display_name: Req::null(),
        }
    }

    fn test_container(uid: u64, slots: i32, items: Vec<Item>) -> Container {
        Container {
            uid: Req(Some(U64Str(uid))),
            slots: Req(Some(slots)),
            items,
        }
    }

    fn player_with_inventory(parts: &mut PartialComponents) {
        parts.player = Some(Box::new(PlayerComponent {
            steam_id: Req(Some(SteamId(7))),
            name: Req(Some("Rec".to_owned())),
        }));
    }

    #[test]
    fn inventory_rpc_binds_the_supplied_container_to_its_role() {
        let mut normalizer = Normalizer::new(&test_header(31_000, None));
        let mut sink = CollectSink::default();
        let mut parts = network_only(42);
        player_with_inventory(&mut parts);
        parts.inventory = Some(Box::new(PartialInventory {
            main: Some(test_container(100, 24, vec![test_item(1000, 1, 0, 1)])),
            belt: Some(test_container(101, 6, Vec::new())),
            wear: None,
        }));
        normalizer
            .observe(entity_observation(0, 1, parts), &mut sink)
            .expect("inventory spawn");
        assert_eq!(sink.take_events().len(), 1);
        let update = InventoryUpdate {
            containers: vec![test_container(
                100,
                24,
                vec![test_item(1000, 1, 1, 2), test_item(1001, 2, 0, 1)],
            )],
        };
        normalizer
            .observe(
                entity_with_inventory(1, 1, PartialComponents::default(), update),
                &mut sink,
            )
            .expect("rpc patch");
        let patched = sink.take_events();
        assert_eq!(patched.len(), 1);
        let Event::Patch(body) = &patched[0] else {
            panic!("expected patch");
        };
        let inventory = body.set.inventory.as_ref().expect("inventory set");
        assert_eq!(
            inventory.main.0.as_ref().expect("main container").uid.0,
            Some(U64Str(100))
        );
        assert_eq!(inventory.main.0.as_ref().expect("main").items.len(), 2);
        assert_eq!(
            inventory.belt.0.as_ref().expect("belt stays known").uid.0,
            Some(U64Str(101)),
            "the RPC carries only the main container"
        );
    }

    #[test]
    fn inventory_rpc_reports_an_unbound_container_as_a_gap() {
        let mut normalizer = Normalizer::new(&test_header(31_000, None));
        let mut sink = CollectSink::default();
        let mut parts = network_only(42);
        player_with_inventory(&mut parts);
        parts.inventory = Some(Box::new(PartialInventory {
            main: Some(test_container(100, 24, Vec::new())),
            belt: None,
            wear: None,
        }));
        normalizer
            .observe(entity_observation(0, 1, parts), &mut sink)
            .expect("inventory spawn");
        assert_eq!(sink.take_events().len(), 1);
        let unknown = InventoryUpdate {
            containers: vec![test_container(999, 6, Vec::new())],
        };
        normalizer
            .observe(
                entity_with_inventory(1, 1, PartialComponents::default(), unknown),
                &mut sink,
            )
            .expect("unbound rpc");
        assert_eq!(sink.take_events().len(), 0);
        let gaps = normalizer.coverage_gaps();
        assert_eq!(gaps.len(), 1);
        assert_eq!((gaps[0].from_ms, gaps[0].to_ms), (1, 1));
        assert_eq!(
            gaps[0].detail,
            super::super::GapKind::InventoryBinding.detail()
        );
    }

    #[test]
    fn inventory_rpc_conflicts_with_supplied_inventory() {
        let mut normalizer = Normalizer::new(&test_header(31_000, None));
        let mut sink = CollectSink::default();
        let mut parts = network_only(42);
        player_with_inventory(&mut parts);
        parts.inventory = Some(Box::new(PartialInventory {
            main: Some(test_container(100, 24, Vec::new())),
            belt: None,
            wear: None,
        }));
        normalizer
            .observe(entity_observation(0, 1, parts), &mut sink)
            .expect("inventory spawn");
        assert_eq!(sink.take_events().len(), 1);
        let update = InventoryUpdate {
            containers: vec![test_container(100, 24, Vec::new())],
        };
        let mut supplied = network_only(42);
        supplied.inventory = Some(Box::new(PartialInventory {
            main: Some(test_container(100, 24, Vec::new())),
            belt: None,
            wear: None,
        }));
        let error = normalizer
            .observe(entity_with_inventory(1, 1, supplied, update), &mut sink)
            .expect_err("rpc with supplied inventory conflicts");
        assert!(
            matches!(error, ContractError::Conflict { .. }),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn repair_unsupplied_removes_a_stale_duplicate_item() {
        let mut normalizer = Normalizer::new(&test_header(31_000, None));
        let inventory = InventoryComponent {
            main: Req(Some(test_container(100, 24, Vec::new()))),
            belt: Req(Some(test_container(
                101,
                6,
                vec![test_item(1000, 1, 0, 1), test_item(1001, 2, 1, 1)],
            ))),
            wear: Req::null(),
        };
        let mut replacements = PartialInventory {
            main: Some(test_container(
                100,
                24,
                vec![test_item(1000, 1, 0, 1), test_item(1002, 3, 1, 1)],
            )),
            ..PartialInventory::default()
        };
        let mut supplied_items = FxHashSet::default();
        supplied_items.insert(1000);
        normalizer.repair_unsupplied(Some(&inventory), &mut replacements, &supplied_items, 0);
        let belt = replacements.belt.expect("the belt is repaired");
        assert_eq!(
            belt.items
                .iter()
                .filter_map(|item| item.uid.0)
                .collect::<Vec<_>>(),
            vec![ItemUid(1001)],
            "the item supplied by main leaves its old belt slot"
        );
        assert_ne!(normalizer.coverage_gaps().len(), 0);
    }

    #[test]
    fn unbound_container_tracking_rejects_a_repeated_uid_without_error() {
        let mut roles = InventoryRoles::default();
        roles.track_unbound(1, None).expect("first absent UID");
        roles
            .track_unbound(1, None)
            .expect("a second absent UID is not a duplicate");
        roles.track_unbound(1, Some(5)).expect("known UID");
        roles
            .track_unbound(1, Some(5))
            .expect("the same UID is already tracked");
        assert_eq!(roles.count(), 2);
    }

    #[test]
    fn unbound_container_tracking_counts_across_many_networks() {
        let mut roles = InventoryRoles::default();
        for network in 1..=1_000u64 {
            roles.track_unbound(network, Some(network)).expect("insert");
        }
        assert_eq!(roles.count(), 1_000);
        roles.forget(1, None);
        assert_eq!(roles.count(), 999, "a cleared network leaves the total");
        let known = FxHashSet::from_iter([500u64]);
        roles.forget(500, Some(&known));
        assert_eq!(roles.count(), 998, "a forgotten UID leaves the total");
        roles.forget(500, Some(&known));
        assert_eq!(roles.count(), 998, "a second forget removes nothing");
    }

    #[test]
    fn unbound_container_tracking_stops_at_the_limit_without_growing() {
        let mut roles = InventoryRoles::default();
        for uid in 1..=MAX_COLLECTION as u64 {
            roles.track_unbound(1, Some(uid)).expect("below the limit");
        }
        let error = roles
            .track_unbound(1, Some(MAX_COLLECTION as u64 + 1))
            .expect_err("the limit stops the insert");
        assert!(matches!(error, ContractError::Limit { .. }), "{error}");
        assert_eq!(roles.count(), MAX_COLLECTION);
    }
}
