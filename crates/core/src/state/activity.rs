//! Player activity derived from timeline events.
//!
//! [`derive_activity`] reports deaths, disconnects, and leaves of players.

use crate::contract::{
    ActivityEvent, ActivityKind, ComponentMap, ComponentName, EntityKey, Event, I64Str,
    PlayerComponent, Req, SteamId,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

/// Raw player flag bit marking a connected player.
///
/// Source not recorded; the activity rows are heuristic.
const PLAYER_CONNECTED_FLAG: i32 = 256;
/// Combat state value of a dead entity.
///
/// Source not recorded.
const COMBAT_STATE_DEAD: i32 = 1;

/// Identity and clan for a row, preferring values that the event itself carries.
///
/// A patch can carry a player component with null fields. The known pre-event
/// values then stay in the row.
fn merged_identity(
    pre: &ComponentMap,
    set: Option<&ComponentMap>,
) -> (Req<SteamId>, Req<String>, Req<I64Str>) {
    fn player_of(map: &ComponentMap) -> Option<&PlayerComponent> {
        map.player.as_deref()
    }
    let steam = set
        .and_then(player_of)
        .and_then(|player| player.steam_id.0)
        .or_else(|| pre.player.as_ref().and_then(|player| player.steam_id.0));
    let name = set
        .and_then(player_of)
        .and_then(|player| player.name.0.clone())
        .or_else(|| pre.player.as_ref().and_then(|player| player.name.0.clone()));
    let clan = set
        .and_then(|map| map.affiliation.as_ref())
        .and_then(|affiliation| affiliation.clan_id.0)
        .or_else(|| {
            pre.affiliation
                .as_ref()
                .and_then(|affiliation| affiliation.clan_id.0)
        });
    (Req(steam), Req(name), Req(clan))
}

/// Build one activity row. This is the single construction site for [`ActivityEvent`].
fn build_activity_row(
    t_ms: u64,
    seq: u64,
    kind: ActivityKind,
    pre: &ComponentMap,
    set: Option<&ComponentMap>,
) -> ActivityEvent {
    let (steam_id, name, clan_id) = merged_identity(pre, set);
    ActivityEvent {
        t_ms,
        seq,
        kind,
        steam_id,
        name,
        clan_id,
    }
}

/// True when the pre-event state already shows combat death.
fn is_dead(pre: &ComponentMap) -> bool {
    pre.combat.as_ref().and_then(|combat| combat.state.0) == Some(COMBAT_STATE_DEAD)
}

/// True when a patch moves combat state into death from a live state.
fn is_death_patch(pre: &ComponentMap, set: &ComponentMap) -> bool {
    let next_dead = set
        .combat
        .as_ref()
        .is_some_and(|combat| combat.state.0 == Some(COMBAT_STATE_DEAD));
    next_dead && !is_dead(pre)
}

/// True when a patch drops the connected flag from a connected live player.
fn is_disconnect_patch(pre: &ComponentMap, set: &ComponentMap) -> bool {
    let flags = set.flags.as_ref().and_then(|value| value.player.0);
    let pre_flags = pre.flags.as_ref().and_then(|value| value.player.0);
    let dropped = matches!((pre_flags, flags), (Some(pre_flags), Some(flags))
        if (pre_flags & PLAYER_CONNECTED_FLAG) != 0
            && (flags & PLAYER_CONNECTED_FLAG) == 0);
    dropped && !is_dead(pre)
}

/// Derive activity rows from an event against the pre-event world state.
///
/// Returns no rows for non-player events, spawns, patches without a death or
/// disconnect transition, and repeat transitions already recorded in `died`
/// or `disconnected`. One patch that both kills the player and drops the
/// connected flag returns a death row and a disconnect row.
///
/// A patch that sets the connected flag clears a recorded disconnect, and a
/// patch that leaves the dead state clears a recorded death, so a later
/// transition is reported again. Row sequences start at `*next_seq` and stay
/// contiguous in row order; the caller owns the counter for the whole log.
pub(crate) fn derive_activity(
    entities: &FxHashMap<EntityKey, Arc<ComponentMap>>,
    event: &Event,
    died: &mut FxHashSet<EntityKey>,
    disconnected: &mut FxHashSet<EntityKey>,
    next_seq: &mut u64,
) -> Vec<ActivityEvent> {
    let (key, set) = match event {
        Event::Patch(body) => (body.entity, Some(&body.set)),
        Event::Remove(body) => (body.entity, None),
        _ => return Vec::new(),
    };
    let Some(pre) = entities.get(&key) else {
        return Vec::new();
    };
    if pre.player.is_none() {
        return Vec::new();
    }
    let mut rows = Vec::new();
    match event {
        Event::Patch(body) => {
            if body
                .set
                .flags
                .as_ref()
                .and_then(|value| value.player.0)
                .is_some_and(|flags| flags & PLAYER_CONNECTED_FLAG != 0)
            {
                disconnected.remove(&key);
            }
            if body.clear.contains(&ComponentName::Combat)
                || body
                    .set
                    .combat
                    .as_ref()
                    .and_then(|value| value.state.0)
                    .is_some_and(|state| state != COMBAT_STATE_DEAD)
            {
                died.remove(&key);
            }
            let mut push = |kind: ActivityKind, rows: &mut Vec<ActivityEvent>| {
                rows.push(build_activity_row(body.t_ms, *next_seq, kind, pre, set));
                *next_seq += 1;
            };
            if is_death_patch(pre, &body.set) && died.insert(key) {
                push(ActivityKind::Died, &mut rows);
            }
            if is_disconnect_patch(pre, &body.set) && disconnected.insert(key) {
                push(ActivityKind::Disconnected, &mut rows);
            }
        }
        Event::Remove(body) => {
            if is_dead(pre) {
                if died.insert(key) {
                    rows.push(build_activity_row(
                        body.t_ms,
                        *next_seq,
                        ActivityKind::Died,
                        pre,
                        None,
                    ));
                    *next_seq += 1;
                }
            } else if !disconnected.contains(&key) {
                rows.push(build_activity_row(
                    body.t_ms,
                    *next_seq,
                    ActivityKind::Left,
                    pre,
                    None,
                ));
                *next_seq += 1;
            }
        }
        _ => {}
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{CombatComponent, PlayerComponent, SteamId};

    use crate::contract::{
        ActivityKind, ComponentMap, EntityKey, Event, F32, PatchEvent, RemoveEvent, RemoveReason,
        Req,
    };
    use rustc_hash::{FxHashMap, FxHashSet};

    fn player_pre(combat_state: i32) -> ComponentMap {
        ComponentMap {
            player: Some(Box::new(PlayerComponent {
                steam_id: Req(Some(SteamId(5))),
                name: Req(Some("A".to_owned())),
            })),
            affiliation: Some(Box::new(crate::contract::AffiliationComponent {
                clan_id: Req(Some(crate::contract::I64Str(-7))),
                team_id: Req::null(),
            })),
            combat: Some(CombatComponent {
                state: Req(Some(combat_state)),
                health: Req(Some(F32::new(100.0).expect("float literal is finite"))),
                max_health: Req(Some(F32::new(100.0).expect("float literal is finite"))),
                max_health_override: Req::null(),
            }),
            flags: Some(crate::contract::FlagsComponent {
                entity: Req(Some(0)),
                player: Req(Some(PLAYER_CONNECTED_FLAG)),
            }),
            ..ComponentMap::default()
        }
    }

    fn combat_set(state: i32, health: f32) -> ComponentMap {
        ComponentMap {
            combat: Some(CombatComponent {
                state: Req(Some(state)),
                health: Req(Some(F32::new(health).expect("float literal is finite"))),
                max_health: Req(Some(F32::new(100.0).expect("float literal is finite"))),
                max_health_override: Req::null(),
            }),
            ..ComponentMap::default()
        }
    }

    fn patch_event(key: EntityKey, t_ms: u64, seq: u64, set: ComponentMap) -> Event {
        Event::Patch(PatchEvent {
            t_ms,
            seq,
            source: None,
            entity: key,
            set,
            clear: Vec::new(),
        })
    }

    fn flags_set(value: i32) -> ComponentMap {
        ComponentMap {
            flags: Some(crate::contract::FlagsComponent {
                entity: Req(Some(0)),
                player: Req(Some(value)),
            }),
            ..ComponentMap::default()
        }
    }

    fn flag_drop_set() -> ComponentMap {
        flags_set(0)
    }

    fn flag_connect_set() -> ComponentMap {
        flags_set(PLAYER_CONNECTED_FLAG)
    }

    fn removal_event(key: EntityKey, t_ms: u64, seq: u64) -> Event {
        Event::Remove(RemoveEvent {
            t_ms,
            seq,
            source: None,
            entity: key,
            raw_mode: 0,
            reason: RemoveReason::Unknown,
        })
    }

    fn world(pre: ComponentMap) -> FxHashMap<EntityKey, Arc<ComponentMap>> {
        let key = EntityKey::new(1, 0).expect("key");
        let mut entities = FxHashMap::default();
        entities.insert(key, Arc::new(pre));
        entities
    }

    fn only(rows: Vec<ActivityEvent>) -> ActivityEvent {
        assert_eq!(rows.len(), 1, "expected one activity row");
        rows.into_iter().next().expect("one row")
    }

    #[test]
    fn one_patch_reports_death_and_disconnect_with_distinct_sequences() {
        let key = EntityKey::new(1, 0).expect("key");
        let mut set = combat_set(COMBAT_STATE_DEAD, 0.0);
        set.flags = flag_drop_set().flags;
        let both = patch_event(key, 5, 0, set);
        let mut died = FxHashSet::default();
        let mut disconnected = FxHashSet::default();
        let mut next_seq = 0;
        let rows = derive_activity(
            &world(player_pre(0)),
            &both,
            &mut died,
            &mut disconnected,
            &mut next_seq,
        );
        assert_eq!(rows.len(), 2, "death and disconnect both emitted");
        assert_eq!(rows[0].kind, ActivityKind::Died);
        assert_eq!(rows[0].seq, 0);
        assert_eq!(rows[1].kind, ActivityKind::Disconnected);
        assert_eq!(rows[1].seq, 1);
        assert_eq!(next_seq, 2);
        assert!(died.contains(&key));
        assert!(disconnected.contains(&key));
    }

    #[test]
    fn activity_rows_share_identity_fields() {
        let key = EntityKey::new(1, 0).expect("key");
        let alive = world(player_pre(0));
        let dead = world(player_pre(COMBAT_STATE_DEAD));

        let cases = [
            (
                alive.clone(),
                patch_event(key, 5, 0, combat_set(COMBAT_STATE_DEAD, 0.0)),
            ),
            (alive.clone(), patch_event(key, 6, 1, flag_drop_set())),
            (dead.clone(), removal_event(key, 7, 2)),
            (alive, removal_event(key, 8, 3)),
        ];
        let want_kinds = [
            ActivityKind::Died,
            ActivityKind::Disconnected,
            ActivityKind::Died,
            ActivityKind::Left,
        ];
        let mut rows = Vec::new();
        for (entities, event) in cases {
            let mut died = FxHashSet::default();
            let mut disconnected = FxHashSet::default();
            let mut next_seq = 0;
            rows.push(only(derive_activity(
                &entities,
                &event,
                &mut died,
                &mut disconnected,
                &mut next_seq,
            )));
        }
        for (row, want_kind) in rows.iter().zip(want_kinds) {
            assert_eq!(row.kind, want_kind);
            assert_eq!(row.seq, 0, "each column starts its own sequence");
            assert_eq!(row.steam_id, Req(Some(SteamId(5))));
            assert_eq!(row.name, Req(Some("A".to_owned())));
            assert_eq!(row.clan_id, Req(Some(crate::contract::I64Str(-7))));
        }
        assert_eq!((rows[0].t_ms, rows[1].t_ms), (5, 6));
    }

    #[test]
    fn derive_activity_reports_died_disconnected_and_left() {
        let key = EntityKey::new(1, 0).expect("key");
        let alive = world(player_pre(0));
        let mut died = FxHashSet::default();
        let mut disconnected = FxHashSet::default();
        let mut next_seq = 0;
        let death = patch_event(key, 5, 0, combat_set(COMBAT_STATE_DEAD, 0.0));
        let activity = only(derive_activity(
            &alive,
            &death,
            &mut died,
            &mut disconnected,
            &mut next_seq,
        ));
        assert_eq!(activity.kind, ActivityKind::Died);
        assert!(died.contains(&key));
        assert_eq!(
            derive_activity(&alive, &death, &mut died, &mut disconnected, &mut next_seq),
            [] as [ActivityEvent; 0]
        );

        let disconnect = patch_event(key, 6, 1, flag_drop_set());
        let activity = only(derive_activity(
            &alive,
            &disconnect,
            &mut died,
            &mut disconnected,
            &mut next_seq,
        ));
        assert_eq!(activity.kind, ActivityKind::Disconnected);

        let leave = removal_event(key, 7, 2);
        let dead = world(player_pre(COMBAT_STATE_DEAD));
        let mut fresh_died = FxHashSet::default();
        let mut fresh_disconnected = FxHashSet::default();
        let mut fresh_seq = 0;
        let activity = only(derive_activity(
            &dead,
            &leave,
            &mut fresh_died,
            &mut fresh_disconnected,
            &mut fresh_seq,
        ));
        assert_eq!(activity.kind, ActivityKind::Died);
        let left = only(derive_activity(
            &alive,
            &removal_event(key, 8, 3),
            &mut fresh_died,
            &mut fresh_disconnected,
            &mut fresh_seq,
        ));
        assert_eq!(left.kind, ActivityKind::Left);
        let mut empty_died = FxHashSet::default();
        let mut gone = FxHashSet::default();
        gone.insert(key);
        assert_eq!(
            derive_activity(&alive, &leave, &mut empty_died, &mut gone, &mut fresh_seq),
            [] as [ActivityEvent; 0]
        );
    }

    #[test]
    fn reconnect_then_leave_emits_left() {
        let key = EntityKey::new(1, 0).expect("key");
        let alive = world(player_pre(0));
        let mut died = FxHashSet::default();
        let mut disconnected = FxHashSet::default();
        let mut next_seq = 0;
        let gone = only(derive_activity(
            &alive,
            &patch_event(key, 5, 0, flag_drop_set()),
            &mut died,
            &mut disconnected,
            &mut next_seq,
        ));
        assert_eq!(gone.kind, ActivityKind::Disconnected);
        let back = derive_activity(
            &alive,
            &patch_event(key, 6, 1, flag_connect_set()),
            &mut died,
            &mut disconnected,
            &mut next_seq,
        );
        assert!(back.is_empty(), "a reconnect writes no row");
        assert!(!disconnected.contains(&key), "a reconnect clears the flag");
        let left = only(derive_activity(
            &alive,
            &removal_event(key, 7, 2),
            &mut died,
            &mut disconnected,
            &mut next_seq,
        ));
        assert_eq!(left.kind, ActivityKind::Left);
    }

    #[test]
    fn revive_then_die_emits_second_died() {
        let key = EntityKey::new(1, 0).expect("key");
        let alive = world(player_pre(0));
        let mut died = FxHashSet::default();
        let mut disconnected = FxHashSet::default();
        let mut next_seq = 0;
        let first = only(derive_activity(
            &alive,
            &patch_event(key, 5, 0, combat_set(COMBAT_STATE_DEAD, 0.0)),
            &mut died,
            &mut disconnected,
            &mut next_seq,
        ));
        assert_eq!(first.kind, ActivityKind::Died);
        let revive = derive_activity(
            &alive,
            &patch_event(key, 6, 1, combat_set(0, 100.0)),
            &mut died,
            &mut disconnected,
            &mut next_seq,
        );
        assert!(revive.is_empty(), "a revive writes no row");
        assert!(
            !died.contains(&key),
            "leaving the dead state clears the flag"
        );
        let second = only(derive_activity(
            &alive,
            &patch_event(key, 7, 2, combat_set(COMBAT_STATE_DEAD, 0.0)),
            &mut died,
            &mut disconnected,
            &mut next_seq,
        ));
        assert_eq!(second.kind, ActivityKind::Died);
        assert_eq!(second.seq, 1);
    }

    #[test]
    fn clearing_the_combat_component_clears_the_death() {
        let key = EntityKey::new(1, 0).expect("key");
        let alive = world(player_pre(0));
        let mut died = FxHashSet::default();
        let mut disconnected = FxHashSet::default();
        let mut next_seq = 0;
        let first = only(derive_activity(
            &alive,
            &patch_event(key, 5, 0, combat_set(COMBAT_STATE_DEAD, 0.0)),
            &mut died,
            &mut disconnected,
            &mut next_seq,
        ));
        assert_eq!(first.kind, ActivityKind::Died);
        let mut clear = patch_event(key, 6, 1, ComponentMap::default());
        if let Event::Patch(body) = &mut clear {
            body.clear.push(ComponentName::Combat);
        }
        let rows = derive_activity(&alive, &clear, &mut died, &mut disconnected, &mut next_seq);
        assert!(rows.is_empty(), "a combat clear writes no row");
        assert!(!died.contains(&key), "a combat clear clears the death");
    }

    #[test]
    fn spawn_and_non_player_events_emit_nothing() {
        let key = EntityKey::new(1, 0).expect("key");
        let spawn: Event = serde_json::from_value(serde_json::json!({
            "tMs": 0, "seq": 0, "kind": "entity.spawn", "entity": "1:0",
            "components": {"network": {"prefabId": 42, "group": 0}}
        }))
        .expect("spawn decodes");
        let structure = world(ComponentMap {
            network: Some(crate::contract::NetworkComponent {
                prefab_id: Req(Some(42)),
                group: Req(Some(0)),
            }),
            ..ComponentMap::default()
        });
        let mut died = FxHashSet::default();
        let mut disconnected = FxHashSet::default();
        let mut next_seq = 0;
        assert!(
            derive_activity(
                &structure,
                &removal_event(key, 5, 1),
                &mut died,
                &mut disconnected,
                &mut next_seq
            )
            .is_empty(),
            "a removed structure is not a player"
        );
        assert!(
            derive_activity(
                &world(player_pre(0)),
                &spawn,
                &mut died,
                &mut disconnected,
                &mut next_seq
            )
            .is_empty(),
            "a spawn writes no row"
        );
        assert_eq!(next_seq, 0);
    }
}
