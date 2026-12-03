//! Entity reference resolution and followers.
//!
//! A link is one raw network ID in a component slot. The index resolves it to a
//! lifetime key and refreshes the followers of a target when that target
//! appears, leaves, or respawns.
use super::super::world::World;
use super::merge::parent_boundary;
use super::{Normalizer, ObservationContext, Sink};
use crate::contract::{
    ComponentMap, ComponentName, ContractError, EntityKey, Event, PatchEvent, Req,
};
use rustc_hash::{FxHashMap, FxHashSet};

/// One reference slot of one component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct LinkToken {
    pub(super) component: ComponentName,
    /// Slot index: IO slot, mount index, or multi-reference position.
    pub(super) slot: u64,
    /// True for an IO output slot; false for an IO input slot and for every
    /// other component.
    pub(super) output: bool,
}

/// The parent reference token.
pub(super) const PARENT_TOKEN: LinkToken = LinkToken {
    component: ComponentName::Parent,
    slot: 0,
    output: false,
};

/// Resolved reference: the raw network ID and its live lifetime key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LinkBinding {
    pub(super) raw: u64,
    pub(super) bound: Option<EntityKey>,
}

type LinkMap = FxHashMap<LinkToken, LinkBinding>;
/// Owned link bindings plus derived follower edges.
///
/// `links` is the single source of truth: every reference of every visible
/// entity. `followers` maps a raw ID to the entities that reference it and is
/// rebuilt from `links` after each change. A raw ID used by several tokens of
/// one entity keeps its follower edge until the last of those tokens drops it.
#[derive(Debug, Default)]
pub(super) struct LinkIndex {
    links: FxHashMap<EntityKey, LinkMap>,
    followers: FxHashMap<u64, FxHashSet<EntityKey>>,
}

impl LinkIndex {
    fn set_link(&mut self, key: EntityKey, token: LinkToken, raw: u64, bound: Option<EntityKey>) {
        let old_raws = raws_of(&self.links, key);
        self.links
            .entry(key)
            .or_default()
            .insert(token, LinkBinding { raw, bound });
        resync_edges(&mut self.followers, &self.links, key, &old_raws);
    }

    /// Store a link and resolve it against the live world.
    pub(super) fn bind(
        &mut self,
        world: &World,
        key: EntityKey,
        token: LinkToken,
        raw: u64,
    ) -> Option<EntityKey> {
        let resolved = live_candidate(world, key, raw);
        self.set_link(key, token, raw, resolved);
        resolved
    }

    /// Drop the parent binding.
    pub(super) fn remove_parent(&mut self, key: EntityKey) {
        let old_raws = raws_of(&self.links, key);
        let Some(map) = self.links.get_mut(&key) else {
            return;
        };
        map.remove(&PARENT_TOKEN);
        if map.is_empty() {
            self.links.remove(&key);
        }
        resync_edges(&mut self.followers, &self.links, key, &old_raws);
    }

    /// Merge the links of one observed component replacement.
    pub(super) fn resolve_observed(
        &mut self,
        world: &World,
        key: EntityKey,
        replacements: &mut ComponentMap,
        clear: &[ComponentName],
    ) {
        if !self.links.contains_key(&key) && !replacements.has_links() && clear.is_empty() {
            return;
        }
        let old_raws = raws_of(&self.links, key);
        let replaced = replacements.mask();
        let cleared = ComponentName::mask_from_slice(clear);
        if let Some(map) = self.links.get_mut(&key) {
            map.retain(|token, _| {
                let bit = token.component.bit();
                (replaced & bit) == 0 && (cleared & bit) == 0
            });
        }
        self.bind_replacement_links(world, key, replacements);
        resync_edges(&mut self.followers, &self.links, key, &old_raws);
    }

    fn bind_replacement_links(
        &mut self,
        world: &World,
        key: EntityKey,
        replacements: &mut ComponentMap,
    ) {
        // Insert every token without an edge rebuild; the caller runs one
        // resync after the whole component set.
        replacements.visit_links(&mut |component, raw, resolved, slot, output| {
            let token = LinkToken {
                component,
                slot,
                output,
            };
            if raw == 0 {
                *resolved = Req::null();
            } else {
                let bound = live_candidate(world, key, raw);
                self.links
                    .entry(key)
                    .or_default()
                    .insert(token, LinkBinding { raw, bound });
                *resolved = Req(bound);
            }
        });
    }

    /// Drop every link of an entity that left the world.
    pub(super) fn drop_key(&mut self, key: EntityKey) {
        let Some(bindings) = self.links.remove(&key) else {
            return;
        };
        let raws: FxHashSet<u64> = bindings
            .values()
            .map(|binding| binding.raw)
            .filter(|raw| *raw != 0)
            .collect();
        for raw in raws {
            detach_follower_edge(&mut self.followers, raw, key);
        }
    }

    /// Live entities that reference `network`, sorted by key.
    pub(super) fn followers_of(&self, network: u64) -> Vec<EntityKey> {
        self.followers.get(&network).map_or_default(|set| {
            let mut keys: Vec<EntityKey> = set.iter().copied().collect();
            keys.sort();
            keys
        })
    }

    pub(super) fn parent_link(&self, key: EntityKey) -> Option<LinkBinding> {
        self.links
            .get(&key)
            .and_then(|map| map.get(&PARENT_TOKEN))
            .copied()
    }

    /// Refresh the links of one follower against one target network ID.
    pub(super) fn apply_for(
        &mut self,
        key: EntityKey,
        network: u64,
        world: &World,
        components: &mut ComponentMap,
        changed: &mut ComponentMap,
    ) {
        if let Some(links) = self.links.get_mut(&key) {
            apply_follower_links(links, key, network, world, components, changed);
        }
    }
}

/// Raw IDs that an entity currently references; zero means no reference.
fn raws_of(links: &FxHashMap<EntityKey, LinkMap>, key: EntityKey) -> FxHashSet<u64> {
    links.get(&key).map_or_default(|map| {
        map.values()
            .map(|binding| binding.raw)
            .filter(|raw| *raw != 0)
            .collect()
    })
}

/// Rebuild the follower edges of one entity from its links.
fn resync_edges(
    followers: &mut FxHashMap<u64, FxHashSet<EntityKey>>,
    links: &FxHashMap<EntityKey, LinkMap>,
    key: EntityKey,
    old_raws: &FxHashSet<u64>,
) {
    let new_raws = raws_of(links, key);
    for raw in old_raws.difference(&new_raws) {
        detach_follower_edge(followers, *raw, key);
    }
    for raw in new_raws.difference(old_raws) {
        attach_follower_edge(followers, *raw, key);
    }
}

fn detach_follower_edge(
    followers: &mut FxHashMap<u64, FxHashSet<EntityKey>>,
    raw: u64,
    key: EntityKey,
) {
    if let Some(set) = followers.get_mut(&raw) {
        set.remove(&key);
        if set.is_empty() {
            followers.remove(&raw);
        }
    }
}

fn attach_follower_edge(
    followers: &mut FxHashMap<u64, FxHashSet<EntityKey>>,
    raw: u64,
    key: EntityKey,
) {
    followers.entry(raw).or_default().insert(key);
}

/// Resolve a raw network ID to a lifetime key.
///
/// A raw ID equal to the owner is the owner. Otherwise only a live target
/// binds; a removed target stays unbound until it respawns.
pub(super) fn resolve_candidate(world: &World, key: EntityKey, raw: u64) -> Option<EntityKey> {
    if raw == 0 {
        None
    } else if raw == key.network() {
        Some(key)
    } else {
        world.networks().get(&raw).copied()
    }
}

/// Keep a candidate only when its lifetime is visible in the world.
pub(super) fn confirm_candidate(
    world: &World,
    key: EntityKey,
    candidate: Option<EntityKey>,
) -> Option<EntityKey> {
    candidate.filter(|candidate| *candidate == key || world.entities().contains_key(candidate))
}

/// Confirm a raw ID against the live world.
fn live_candidate(world: &World, key: EntityKey, raw: u64) -> Option<EntityKey> {
    confirm_candidate(world, key, resolve_candidate(world, key, raw))
}

fn collect_tokens_for(links: &LinkMap, network: u64) -> Vec<LinkToken> {
    links
        .iter()
        .filter_map(|(token, binding)| (binding.raw == network).then_some(*token))
        .collect()
}

fn refresh_token_link(
    links: &mut LinkMap,
    token: LinkToken,
    key: EntityKey,
    network: u64,
    world: &World,
    components: &mut ComponentMap,
    changed: &mut ComponentMap,
) {
    let Some(binding) = links.get_mut(&token) else {
        return;
    };
    if binding.raw != network {
        return;
    }
    // Re-resolve on every refresh, so a removed target rebinds after a respawn
    // with the same raw ID and a stale key never survives.
    binding.bound = live_candidate(world, key, network);
    let resolved = binding.bound;
    if components.set_link_by_token(token.component, token.slot, token.output, resolved) {
        components.copy_one_to(changed, token.component);
    }
}

fn apply_follower_links(
    links: &mut LinkMap,
    key: EntityKey,
    network: u64,
    world: &World,
    components: &mut ComponentMap,
    changed: &mut ComponentMap,
) {
    for token in collect_tokens_for(links, network) {
        refresh_token_link(links, token, key, network, world, components, changed);
    }
}

impl Normalizer {
    pub(super) fn refresh_followers(
        &mut self,
        ctx: &ObservationContext,
        network: u64,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        for key in self.links.followers_of(network) {
            self.refresh_single_follower(ctx, key, network, sink)?;
        }
        Ok(())
    }

    fn refresh_single_follower(
        &mut self,
        ctx: &ObservationContext,
        key: EntityKey,
        network: u64,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        let Some(old) = self.world.entities().get(&key).cloned() else {
            return Ok(());
        };
        let mut components = old.follower_subset();
        let mut changed = ComponentMap::default();
        self.links
            .apply_for(key, network, &self.world, &mut components, &mut changed);
        if changed.is_empty() {
            return Ok(());
        }
        parent_boundary(old.as_ref(), &mut changed, &[]);
        let event = Event::Patch(PatchEvent {
            t_ms: ctx.t_ms,
            seq: self.next_seq(),
            source: Some(self.next_source(&ctx.source)),
            entity: key,
            set: changed,
            clear: Vec::new(),
        });
        self.emit_one(event, sink)
    }
}

#[cfg(test)]
mod tests;
