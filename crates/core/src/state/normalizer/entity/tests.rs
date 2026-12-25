use super::*;
use crate::contract::{
    AffiliationComponent, ComponentName, EquipmentComponent, F32, PlayerComponent, Req, SteamId,
    U64Str,
};
use crate::decode::{PartialComponents, PartialTransform, TickPayload};
use crate::state::test_helpers::*;
use crate::state::{CollectSink, Normalizer};

#[test]
fn pending_observations_merge_on_network_arrival() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    let sample = crate::decode::PositionPayload {
        position: [finite_f32(1.0), finite_f32(2.0), finite_f32(3.0)],
        rotation: [F32::ZERO; 3],
        parent_id: None,
    };
    normalizer
        .observe(position_observation(0, 7, sample), &mut sink)
        .expect("pending buffers");
    assert!(
        sink.take_events().is_empty(),
        "position without network stays pending"
    );
    normalizer
        .observe(entity_observation(1, 7, network_only(1)), &mut sink)
        .expect("spawn merges pending");
    let events = sink.take_events();
    assert_eq!(events.len(), 1, "pending merges into one spawn");
    let Event::Spawn(body) = &events[0] else {
        panic!("expected spawn");
    };
    assert_eq!(body.entity.network(), 7);
    assert!(body.components.transform.is_some());
}

#[test]
fn pending_positions_keep_the_newest_value() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    let position = |x: f32| crate::decode::PositionPayload {
        position: [finite_f32(x), F32::ZERO, F32::ZERO],
        rotation: [F32::ZERO; 3],
        parent_id: None,
    };
    normalizer
        .observe(position_observation(0, 7, position(1.0)), &mut sink)
        .expect("first pending position");
    normalizer
        .observe(position_observation(1, 7, position(9.0)), &mut sink)
        .expect("second pending position");
    normalizer
        .observe(entity_observation(2, 7, network_only(1)), &mut sink)
        .expect("spawn merges pending");
    let events = sink.take_events();
    let Event::Spawn(body) = &events[0] else {
        panic!("expected spawn");
    };
    let x = body
        .components
        .transform
        .as_ref()
        .expect("transform")
        .position
        .0
        .expect("position")[0]
        .expect("known component")
        .get();
    assert_eq!(x, 9.0, "the newest pending position wins");
}

#[test]
fn unbound_ticks_drop_and_are_reported() {
    let steam = 9_007_199_254_740_995_u64;
    let mut normalizer = Normalizer::new(&test_header(31_000, Some(steam)));
    let mut sink = CollectSink::default();
    normalizer
        .observe(
            tick_observation(
                0,
                TickPayload {
                    position: Some([finite_f32(1.0), F32::ZERO, F32::ZERO].map(Some)),
                    model_state: None,
                    parent: None,
                },
            ),
            &mut sink,
        )
        .expect("unbound tick drops");
    assert_eq!(sink.take_events().len(), 0);
    assert_eq!(normalizer.warning_diagnostics().len(), 1);
}

#[test]
fn recorder_tick_priority_over_alternate_positions() {
    let steam = 9_007_199_254_740_995_u64;
    let mut normalizer = Normalizer::new(&test_header(31_000, Some(steam)));
    let mut sink = CollectSink::default();
    normalizer
        .observe(
            entity_observation(1, 1, player_parts(steam, "Rec")),
            &mut sink,
        )
        .expect("recorder spawn binds");
    assert_eq!(sink.take_events().len(), 1);
    assert_eq!(normalizer.recorder.bound(), Some(1));
    normalizer
        .observe(
            tick_observation(
                2,
                TickPayload {
                    position: Some([finite_f32(2.0), F32::ZERO, F32::ZERO].map(Some)),
                    model_state: None,
                    parent: None,
                },
            ),
            &mut sink,
        )
        .expect("bound tick emits");
    let patched = sink.take_events();
    assert_eq!(patched.len(), 1);
    let Event::Patch(body) = &patched[0] else {
        panic!("expected patch");
    };
    assert_eq!(
        body.set
            .transform
            .as_ref()
            .expect("transform set")
            .position
            .0
            .expect("position")[0]
            .expect("known component")
            .get(),
        2.0
    );
    // Alternate base-entity positions lose to the recorder translation.
    let alternate = PartialComponents {
        transform: Some(PartialTransform {
            position: Some([finite_f32(9.0), finite_f32(9.0), finite_f32(9.0)].map(Some)),
            rotation: None,
            position_source: Some(crate::contract::PositionSource::BaseEntity),
            rotation_source: None,
            space: Some(crate::contract::TransformSpace::Unverified),
        }),
        ..PartialComponents::default()
    };
    normalizer
        .observe(entity_observation(3, 1, alternate), &mut sink)
        .expect("alternate position handled");
    assert_eq!(sink.take_events().len(), 0);
}

#[test]
fn removal_then_reappearance_bumps_generation() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    normalizer
        .observe(entity_observation(0, 1, network_only(9)), &mut sink)
        .expect("spawn");
    assert_eq!(sink.take_events().len(), 1);
    normalizer
        .observe(remove_observation(1, 1, 0), &mut sink)
        .expect("remove");
    let removed = sink.take_events();
    assert_eq!(removed.len(), 1);
    let Event::Remove(body) = &removed[0] else {
        panic!("expected remove");
    };
    assert_eq!(body.entity, EntityKey::new(1, 0).expect("key"));
    normalizer
        .observe(entity_observation(2, 1, network_only(9)), &mut sink)
        .expect("reappearance");
    let again = sink.take_events();
    assert_eq!(again.len(), 1);
    let Event::Spawn(body) = &again[0] else {
        panic!("expected spawn");
    };
    assert_eq!(body.entity, EntityKey::new(1, 1).expect("key"));
}

#[test]
fn a_name_only_player_spawns_with_a_null_id_and_binds_later() {
    let steam = 9_007_199_254_740_995_u64;
    let mut normalizer = Normalizer::new(&test_header(31_000, Some(steam)));
    let mut sink = CollectSink::default();
    let mut named = network_only(42);
    named.player = Some(Box::new(PlayerComponent {
        steam_id: Req::null(),
        name: Req(Some("Nameless".to_owned())),
    }));
    normalizer
        .observe(entity_observation(0, 1, named), &mut sink)
        .expect("name-only spawn");
    let spawned = sink.take_events();
    assert_eq!(spawned.len(), 1);
    let Event::Spawn(body) = &spawned[0] else {
        panic!("expected spawn");
    };
    let player = body.components.player.as_ref().expect("player emitted");
    assert_eq!(player.steam_id.0, None, "the identity is pending");
    assert_eq!(player.name.0.as_deref(), Some("Nameless"));
    let identified = PartialComponents {
        player: Some(Box::new(PlayerComponent {
            steam_id: Req(Some(SteamId(steam))),
            name: Req::null(),
        })),
        ..PartialComponents::default()
    };
    normalizer
        .observe(entity_observation(1, 1, identified), &mut sink)
        .expect("identity patch");
    let patched = sink.take_events();
    assert_eq!(patched.len(), 1);
    let Event::Patch(body) = &patched[0] else {
        panic!("expected patch");
    };
    let player = body.set.player.as_ref().expect("player");
    assert_eq!(player.steam_id.0, Some(SteamId(steam)));
    assert_eq!(
        player.name.0.as_deref(),
        None,
        "an omitted name is null, not the old name"
    );
}

#[test]
fn removal_clears_recorder_binding_before_later_ticks() {
    let steam = 9_007_199_254_740_995_u64;
    let mut normalizer = Normalizer::new(&test_header(31_000, Some(steam)));
    let mut sink = CollectSink::default();
    normalizer
        .observe(
            entity_observation(0, 1, player_parts(steam, "Rec")),
            &mut sink,
        )
        .expect("recorder spawn");
    assert_eq!(sink.take_events().len(), 1);
    assert_eq!(normalizer.recorder.bound(), Some(1));
    normalizer
        .observe(remove_observation(1, 1, 0), &mut sink)
        .expect("remove");
    assert_eq!(sink.take_events().len(), 1);
    assert_eq!(normalizer.recorder.bound(), None, "removal clears binding");
    normalizer
        .observe(
            tick_observation(
                2,
                TickPayload {
                    position: Some([finite_f32(3.0), F32::ZERO, F32::ZERO].map(Some)),
                    model_state: None,
                    parent: None,
                },
            ),
            &mut sink,
        )
        .expect("tick after removal drops");
    assert_eq!(sink.take_events().len(), 0);
    assert_eq!(normalizer.warning_diagnostics().len(), 1);
}

#[test]
fn player_clear_unbinds_recorder() {
    let steam = 9_007_199_254_740_995_u64;
    let mut normalizer = Normalizer::new(&test_header(31_000, Some(steam)));
    let mut sink = CollectSink::default();
    normalizer
        .observe(
            entity_observation(0, 1, player_parts(steam, "Rec")),
            &mut sink,
        )
        .expect("recorder spawn");
    assert_eq!(sink.take_events().len(), 1);
    normalizer
        .observe(
            entity_clear_observation(1, 1, vec![ComponentName::Player]),
            &mut sink,
        )
        .expect("player clear");
    assert_eq!(normalizer.recorder.bound(), None, "player clear unbinds");
    normalizer
        .observe(
            tick_observation(
                2,
                TickPayload {
                    position: Some([finite_f32(4.0), F32::ZERO, F32::ZERO].map(Some)),
                    model_state: None,
                    parent: None,
                },
            ),
            &mut sink,
        )
        .expect("tick drops");
    assert_eq!(normalizer.warning_diagnostics().len(), 1);
}

fn known_player(steam: u64) -> PartialComponents {
    PartialComponents {
        player: Some(Box::new(PlayerComponent {
            steam_id: Req(Some(SteamId(steam))),
            name: Req(Some("Known".to_owned())),
        })),
        affiliation: Some(Box::new(AffiliationComponent {
            clan_id: Req(Some(crate::contract::I64Str(77))),
            team_id: Req(Some(U64Str(3))),
        })),
        held_item: Some(crate::contract::HeldItemComponent {
            item_uid: Req(Some(crate::contract::ItemUid(500))),
        }),
        equipment: Some(Box::new(EquipmentComponent {
            mounted_id: Req::null(),
            mounted_entity: Req::null(),
            underwear: Req(Some(2)),
            respawn_id: Req::null(),
        })),
        ..network_only(42)
    }
}

/// A `BasePlayer` packet that omits every identity scalar.
fn empty_identity() -> PartialComponents {
    PartialComponents {
        player: Some(Box::new(PlayerComponent {
            steam_id: Req::null(),
            name: Req::null(),
        })),
        affiliation: Some(Box::new(AffiliationComponent {
            clan_id: Req::null(),
            team_id: Req::null(),
        })),
        held_item: Some(crate::contract::HeldItemComponent {
            item_uid: Req::null(),
        }),
        equipment: Some(Box::new(EquipmentComponent {
            mounted_id: Req::null(),
            mounted_entity: Req::null(),
            underwear: Req::null(),
            respawn_id: Req::null(),
        })),
        ..PartialComponents::default()
    }
}

#[test]
fn a_player_packet_with_omitted_identity_scalars_clears_them() {
    let steam = 9_007_199_254_740_995_u64;
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    normalizer
        .observe(entity_observation(0, 5, known_player(steam)), &mut sink)
        .expect("known player spawns");
    assert_eq!(sink.take_events().len(), 1);
    normalizer
        .observe(entity_observation(1, 5, empty_identity()), &mut sink)
        .expect("identity clears");
    let events = sink.take_events();
    assert_eq!(events.len(), 1);
    let Event::Patch(body) = &events[0] else {
        panic!("expected patch");
    };
    let player = body.set.player.as_ref().expect("player changes");
    assert_eq!(player.steam_id.0, None, "an omitted Steam ID is null");
    assert_eq!(player.name.0, None, "an omitted name is null");
    let affiliation = body.set.affiliation.as_ref().expect("clan clears");
    assert_eq!(affiliation.clan_id.0, None, "an omitted clan is null");
    assert_eq!(affiliation.team_id.0, None, "an omitted team is null");
    let held = body.set.held_item.as_ref().expect("held item clears");
    assert_eq!(held.item_uid.0, None, "a put-away item is null");
    let equipment = body.set.equipment.as_ref().expect("equipment clears");
    assert_eq!(equipment.underwear.0, None);
    let entity = normalizer
        .world()
        .entities()
        .values()
        .next()
        .expect("one entity");
    assert_eq!(
        entity
            .affiliation
            .as_ref()
            .expect("affiliation stays present")
            .clan_id
            .0,
        None
    );
}

#[test]
fn a_present_but_empty_player_sub_message_clears_the_component() {
    let steam = 9_007_199_254_740_995_u64;
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    let mut spawn = known_player(steam);
    spawn.inventory = Some(Box::new(crate::decode::PartialInventory {
        main: Some(crate::contract::Container {
            uid: Req(Some(U64Str(100))),
            slots: Req(Some(24)),
            items: Vec::new(),
        }),
        ..crate::decode::PartialInventory::default()
    }));
    spawn.metabolism = Some(crate::decode::PartialMetabolism {
        health: Some(finite_f32(50.0)),
        ..crate::decode::PartialMetabolism::default()
    });
    spawn.model_state = Some(crate::contract::ModelStateComponent {
        water_level: Req(Some(finite_f32(1.0))),
        look_dir: Req::null(),
        flags: Req::null(),
        pose_type: Req::null(),
        velocity: Req::null(),
        ladder_type: Req::null(),
    });
    normalizer
        .observe(entity_observation(0, 5, spawn), &mut sink)
        .expect("known player spawns");
    assert_eq!(sink.take_events().len(), 1);

    let mut empty = empty_identity();
    empty.inventory = Some(Box::new(crate::decode::PartialInventory::default()));
    empty.metabolism = Some(crate::decode::PartialMetabolism::default());
    empty.model_state = Some(crate::contract::ModelStateComponent {
        water_level: Req::null(),
        look_dir: Req::null(),
        flags: Req::null(),
        pose_type: Req::null(),
        velocity: Req::null(),
        ladder_type: Req::null(),
    });
    normalizer
        .observe(entity_observation(1, 5, empty), &mut sink)
        .expect("empty sub-messages clear");
    let events = sink.take_events();
    assert_eq!(events.len(), 1);
    let Event::Patch(body) = &events[0] else {
        panic!("expected patch");
    };
    assert!(body.clear.contains(&ComponentName::Inventory));
    assert!(body.clear.contains(&ComponentName::Metabolism));
    assert!(body.clear.contains(&ComponentName::ModelState));
    assert!(body.set.inventory.is_none());
    assert!(body.set.metabolism.is_none());
    assert!(body.set.model_state.is_none());
    let entity = normalizer
        .world()
        .entities()
        .values()
        .next()
        .expect("one entity");
    assert!(entity.inventory.is_none());
    assert!(entity.metabolism.is_none());
    assert!(entity.model_state.is_none());
}

#[test]
fn a_parent_cleared_by_absence_removes_the_follower_edge() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    normalizer
        .observe(entity_observation(0, 1, network_only(9)), &mut sink)
        .expect("parent target spawns");
    let child = PartialComponents {
        parent: Some(crate::decode::PartialParent {
            network_id: crate::decode::Supplied::Value(U64Str(1)),
            bone: crate::decode::Supplied::Absent,
        }),
        ..network_only(7)
    };
    normalizer
        .observe(entity_observation(1, 2, child), &mut sink)
        .expect("child spawns");
    assert_eq!(sink.take_events().len(), 2);
    assert_eq!(
        normalizer.links.followers_of(1),
        vec![EntityKey::new(2, 0).expect("child key")]
    );
    normalizer
        .observe(
            entity_clear_observation(2, 2, vec![ComponentName::Parent]),
            &mut sink,
        )
        .expect("parent clears by absence");
    let events = sink.take_events();
    assert_eq!(events.len(), 1);
    let Event::Patch(body) = &events[0] else {
        panic!("expected patch");
    };
    assert_eq!(body.clear, vec![ComponentName::Parent]);
    assert_eq!(normalizer.links.followers_of(1), Vec::new());
    let entity = normalizer
        .world()
        .entities()
        .get(&EntityKey::new(2, 0).expect("child key"))
        .expect("child stays");
    assert!(entity.parent.is_none());
}

#[test]
fn an_entity_packet_does_not_clear_a_position_transform() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    normalizer
        .observe(entity_observation(0, 9, network_only(3)), &mut sink)
        .expect("entity spawns");
    let _ = sink.take_events();
    normalizer
        .observe(
            position_observation(
                1,
                9,
                crate::decode::PositionPayload {
                    position: [finite_f32(1.0), finite_f32(2.0), finite_f32(3.0)],
                    rotation: [F32::ZERO; 3],
                    parent_id: None,
                },
            ),
            &mut sink,
        )
        .expect("position updates");
    let _ = sink.take_events();
    normalizer
        .observe(
            entity_clear_observation(
                2,
                9,
                vec![ComponentName::Parent, ComponentName::BaseMountable],
            ),
            &mut sink,
        )
        .expect("entity packet omits transform");
    assert!(sink.take_events().is_empty(), "nothing stale to clear");
    let entity = normalizer
        .world()
        .entities()
        .values()
        .next()
        .expect("one entity");
    let position = entity
        .transform
        .as_ref()
        .expect("transform survives")
        .position
        .0
        .expect("position");
    assert_eq!(position[0].expect("known x").get(), 1.0);
}

/// A player that carries the given containers, as an entity packet has them.
fn player_with_containers(steam: u64, main: bool) -> PartialComponents {
    let container = |uid: u64| crate::contract::Container {
        uid: Req(Some(U64Str(steam * 10 + uid))),
        slots: Req(Some(6)),
        items: Vec::new(),
    };
    let mut parts = player_parts(steam, "Rec");
    parts.inventory = Some(Box::new(crate::decode::PartialInventory {
        main: main.then(|| container(1)),
        belt: Some(container(2)),
        wear: Some(container(3)),
    }));
    parts
}

fn tick_at(t_ms: u64) -> crate::decode::Observation {
    tick_observation(
        t_ms,
        TickPayload {
            position: Some([finite_f32(5.0), F32::ZERO, F32::ZERO].map(Some)),
            model_state: None,
            parent: None,
        },
    )
}

#[test]
fn own_main_inventory_names_the_recorder_and_the_first_stays() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    // Belt and wear alone are what a client sees of other players.
    normalizer
        .observe(
            entity_observation(0, 1, player_with_containers(5, false)),
            &mut sink,
        )
        .expect("other player");
    normalizer.observe(tick_at(1), &mut sink).expect("tick");
    assert_eq!(normalizer.recorder.bound(), None);
    let kinds: Vec<_> = normalizer.coverage_gaps().iter().map(|g| g.kind).collect();
    assert_eq!(kinds, [crate::contract::CoverageGapKind::TickParent]);

    normalizer
        .observe(
            entity_observation(2, 2, player_with_containers(7, true)),
            &mut sink,
        )
        .expect("recorder");
    assert_eq!(normalizer.recorder.bound(), Some(2));
    normalizer
        .observe(
            entity_observation(3, 3, player_with_containers(9, true)),
            &mut sink,
        )
        .expect("second candidate");
    assert_eq!(
        normalizer.recorder.bound(),
        Some(2),
        "the first identity stays"
    );
}

#[test]
fn header_identity_is_not_replaced_by_an_inventory() {
    let mut normalizer = Normalizer::new(&test_header(31_000, Some(5)));
    let mut sink = CollectSink::default();
    normalizer
        .observe(
            entity_observation(0, 2, player_with_containers(7, true)),
            &mut sink,
        )
        .expect("other inventory");
    assert_eq!(normalizer.recorder.bound(), None);
}
