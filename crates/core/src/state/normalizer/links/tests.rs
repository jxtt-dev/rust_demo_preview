use super::*;
use crate::contract::{
    BaseVehicleComponent, BatteringRamComponent, BikeComponent, CamperModuleComponent,
    EquipmentComponent, HorseComponent, IoComponent, MlrsComponent, MountPoint, PositionSource,
    SnowmobileComponent, SubmarineComponent, U64Str,
};

use crate::decode::{PartialComponents, PartialTransform, Supplied};
use crate::state::test_helpers::*;
use crate::state::{CollectSink, Normalizer};

fn build_linked_follower() -> PartialComponents {
    let mut parts = network_only(1);
    parts.parent = Some(crate::decode::PartialParent {
        network_id: Supplied::Value(U64Str(20)),
        bone: Supplied::Value(0),
    });
    parts.equipment = Some(Box::new(EquipmentComponent {
        mounted_id: Req(Some(U64Str(30))),
        mounted_entity: Req::null(),
        underwear: Req(Some(0)),
        respawn_id: Req::null(),
    }));
    parts.io = Some(Box::new(IoComponent {
        inputs: Vec::new(),
        outputs: vec![io_slot(0, 20)],
    }));
    parts
}

fn build_seat_vehicle() -> PartialComponents {
    let mut vehicle = network_only(5);
    vehicle.base_vehicle = Some(Box::new(BaseVehicleComponent {
        mount_points: vec![MountPoint {
            index: Req(Some(0)),
            mountable_id: Req(Some(U64Str(60))),
            mountable_entity: Req::null(),
        }],
    }));
    vehicle
}

fn mlrs_parts() -> PartialComponents {
    let mut parts = network_only(9);
    parts.mlrs = Some(Box::new(MlrsComponent {
        target_pos: Req::null(),
        cur_hit_pos: Req::null(),
        rocket_storage_id: Req::null(),
        rocket_storage_entity: Req::null(),
        dashboard_storage_id: Req(Some(U64Str(20))),
        dashboard_storage_entity: Req::null(),
        ammo_count: Req::null(),
    }));
    parts
}

fn battering_ram_parts() -> PartialComponents {
    let mut parts = network_only(9);
    parts.battering_ram = Some(Box::new(BatteringRamComponent {
        fuel_storage_id: Req::null(),
        fuel_storage_entity: Req::null(),
        head_id: Req(Some(U64Str(20))),
        head_entity: Req::null(),
        steer_input: Req::null(),
        drive_wheel_vel: Req::null(),
        throttle_input: Req::null(),
        brake_input: Req::null(),
        fuel_fraction: Req::null(),
        door_angle: Req::null(),
        time: Req::null(),
    }));
    parts
}

fn horse_parts() -> PartialComponents {
    let mut parts = network_only(9);
    parts.horse = Some(Box::new(HorseComponent {
        stamina: Req::null(),
        max_stamina: Req::null(),
        gait: Req::null(),
        equipment_speed_mod: Req::null(),
        breed_index: Req::null(),
        tow_entity_id: Req::null(),
        tow_entity: Req::null(),
        equipment_container: Req::null(),
        storage_container: Req::null(),
        num_storage_slots: Req::null(),
        player_leading_id: Req(Some(U64Str(20))),
        player_leading_entity: Req::null(),
        modifiers: Vec::new(),
    }));
    parts
}

fn submarine_parts() -> PartialComponents {
    let mut parts = network_only(9);
    parts.submarine = Some(Box::new(SubmarineComponent {
        throttle: Req::null(),
        up_down: Req::null(),
        rudder: Req::null(),
        fuel_storage_id: Req::null(),
        fuel_storage_entity: Req::null(),
        fuel_amount: Req::null(),
        torpedo_storage_id: Req::null(),
        torpedo_storage_entity: Req::null(),
        oxygen: Req::null(),
        item_storage_id: Req(Some(U64Str(20))),
        item_storage_entity: Req::null(),
    }));
    parts
}

fn snowmobile_parts() -> PartialComponents {
    let mut parts = network_only(9);
    parts.snowmobile = Some(Box::new(SnowmobileComponent {
        steer_input: Req::null(),
        drive_wheel_vel: Req::null(),
        throttle_input: Req::null(),
        brake_input: Req::null(),
        storage_id: Req::null(),
        storage_entity: Req::null(),
        fuel_storage_id: Req(Some(U64Str(20))),
        fuel_storage_entity: Req::null(),
        fuel_fraction: Req::null(),
    }));
    parts
}

fn bike_parts() -> PartialComponents {
    let mut parts = network_only(9);
    parts.bike = Some(Box::new(BikeComponent {
        steer_input: Req::null(),
        drive_wheel_vel: Req::null(),
        throttle_input: Req::null(),
        brake_input: Req::null(),
        storage_id: Req::null(),
        storage_entity: Req::null(),
        fuel_storage_id: Req(Some(U64Str(20))),
        fuel_storage_entity: Req::null(),
        fuel_fraction: Req::null(),
        sidecar_angle: Req::null(),
        time: Req::null(),
    }));
    parts
}

fn camper_parts() -> PartialComponents {
    let mut parts = network_only(9);
    parts.camper_module = Some(Box::new(CamperModuleComponent {
        bbq_id: Req::null(),
        bbq_entity: Req::null(),
        locker_id: Req::null(),
        locker_entity: Req::null(),
        storage_id: Req(Some(U64Str(20))),
        storage_entity: Req::null(),
    }));
    parts
}

fn assert_spawn_parent_unresolved(events: &[Event]) {
    assert_eq!(events.len(), 1);
    let Event::Spawn(body) = &events[0] else {
        panic!("expected spawn");
    };
    assert!(
        body.components
            .parent
            .as_ref()
            .expect("parent")
            .entity
            .0
            .is_none()
    );
}

#[test]
fn reference_resolution_and_follower_reemission() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    normalizer
        .observe(
            entity_observation(0, 10, build_linked_follower()),
            &mut sink,
        )
        .expect("follower spawn");
    assert_spawn_parent_unresolved(&sink.take_events());
    normalizer
        .observe(entity_observation(1, 20, network_only(2)), &mut sink)
        .expect("target spawn resolves followers");
    let resolved = sink.take_events();
    assert_eq!(resolved.len(), 2, "spawn plus follower patch");
    let Event::Patch(patch) = &resolved[1] else {
        panic!("expected follower patch");
    };
    assert_eq!(patch.entity.network(), 10);
    assert_eq!(
        patch.set.parent.as_ref().expect("parent").entity.0,
        Some(EntityKey::new(20, 0).expect("key"))
    );
    assert_eq!(
        patch.set.io.as_ref().expect("io").outputs[0]
            .connected_entity
            .0,
        Some(EntityKey::new(20, 0).expect("key"))
    );
    normalizer
        .observe(entity_observation(2, 50, build_seat_vehicle()), &mut sink)
        .expect("vehicle spawn");
    assert_eq!(sink.take_events().len(), 1);
    normalizer
        .observe(entity_observation(3, 60, network_only(6)), &mut sink)
        .expect("mountable spawn");
    assert_eq!(sink.take_events().len(), 2);
}

#[test]
fn io_follower_patch_resolves_per_direction_slot() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    let mut parts = network_only(1);
    parts.io = Some(Box::new(IoComponent {
        inputs: vec![io_slot(0, 20)],
        outputs: vec![io_slot(0, 30)],
    }));
    normalizer
        .observe(entity_observation(0, 10, parts), &mut sink)
        .expect("io spawn");
    let spawned = sink.take_events();
    assert_eq!(spawned.len(), 1);
    // First target resolves only the input slot; the output slot keeps
    // its own token and stays unresolved.
    normalizer
        .observe(entity_observation(1, 20, network_only(2)), &mut sink)
        .expect("input target spawn");
    let resolved = sink.take_events();
    assert_eq!(resolved.len(), 2, "spawn plus follower patch");
    let Event::Patch(patch) = &resolved[1] else {
        panic!("expected follower patch");
    };
    assert_eq!(patch.entity.network(), 10);
    let io = patch.set.io.as_ref().expect("io patch");
    assert_eq!(
        io.inputs[0].connected_entity.0,
        Some(EntityKey::new(20, 0).expect("key")),
        "input slot resolves"
    );
    assert!(
        io.outputs[0].connected_entity.0.is_none(),
        "output slot 0 must not collide with input slot 0"
    );
    // Second target resolves only the output slot.
    normalizer
        .observe(entity_observation(2, 30, network_only(3)), &mut sink)
        .expect("output target spawn");
    let resolved = sink.take_events();
    assert_eq!(resolved.len(), 2, "spawn plus follower patch");
    let Event::Patch(patch) = &resolved[1] else {
        panic!("expected follower patch");
    };
    let io = patch.set.io.as_ref().expect("io patch");
    assert_eq!(
        io.outputs[0].connected_entity.0,
        Some(EntityKey::new(30, 0).expect("key")),
        "output slot resolves"
    );
}

#[test]
fn late_target_refreshes_each_indexed_link() {
    type Check = fn(&ComponentMap) -> Option<EntityKey>;
    let cases: Vec<(&str, PartialComponents, Check)> = vec![
        ("mlrs", mlrs_parts(), |map| {
            map.mlrs
                .as_ref()
                .and_then(|value| value.dashboard_storage_entity.0)
        }),
        ("battering ram", battering_ram_parts(), |map| {
            map.battering_ram
                .as_ref()
                .and_then(|value| value.head_entity.0)
        }),
        ("horse", horse_parts(), |map| {
            map.horse
                .as_ref()
                .and_then(|value| value.player_leading_entity.0)
        }),
        ("submarine", submarine_parts(), |map| {
            map.submarine
                .as_ref()
                .and_then(|value| value.item_storage_entity.0)
        }),
        ("snowmobile", snowmobile_parts(), |map| {
            map.snowmobile
                .as_ref()
                .and_then(|value| value.fuel_storage_entity.0)
        }),
        ("bike", bike_parts(), |map| {
            map.bike
                .as_ref()
                .and_then(|value| value.fuel_storage_entity.0)
        }),
        ("camper module", camper_parts(), |map| {
            map.camper_module
                .as_ref()
                .and_then(|value| value.storage_entity.0)
        }),
    ];
    let target = EntityKey::new(20, 0).expect("key");
    for (label, parts, check) in cases {
        let mut normalizer = Normalizer::new(&test_header(31_000, None));
        let mut sink = CollectSink::default();
        normalizer
            .observe(entity_observation(0, 10, parts), &mut sink)
            .expect("component spawn");
        assert_eq!(sink.take_events().len(), 1, "{label}: spawn");
        normalizer
            .observe(entity_observation(1, 20, network_only(2)), &mut sink)
            .expect("target spawn");
        let events = sink.take_events();
        assert_eq!(
            events.len(),
            2,
            "{label}: target spawn and follower patch, got {events:?}"
        );
        let Event::Patch(patch) = &events[1] else {
            panic!("{label}: expected follower patch");
        };
        assert_eq!(check(&patch.set), Some(target), "{label}: link resolves");
    }
}

#[test]
fn late_target_refreshes_mount_link_by_index() {
    let mut parts = network_only(5);
    parts.base_vehicle = Some(Box::new(BaseVehicleComponent {
        mount_points: vec![MountPoint {
            index: Req(Some(3)),
            mountable_id: Req(Some(U64Str(20))),
            mountable_entity: Req::null(),
        }],
    }));
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    normalizer
        .observe(entity_observation(0, 10, parts), &mut sink)
        .expect("vehicle spawn");
    assert_eq!(sink.take_events().len(), 1);
    normalizer
        .observe(entity_observation(1, 20, network_only(2)), &mut sink)
        .expect("mountable spawn");
    let events = sink.take_events();
    assert_eq!(events.len(), 2, "target spawn and follower patch");
    let Event::Patch(patch) = &events[1] else {
        panic!("expected follower patch");
    };
    let target = EntityKey::new(20, 0).expect("key");
    assert_eq!(
        patch
            .set
            .base_vehicle
            .as_ref()
            .expect("vehicle")
            .mount_points[0]
            .mountable_entity
            .0,
        Some(target)
    );
}

#[test]
fn empty_mount_list_replaces_the_known_links() {
    let mut parts = network_only(5);
    parts.base_vehicle = Some(Box::new(BaseVehicleComponent {
        mount_points: vec![MountPoint {
            index: Req(Some(0)),
            mountable_id: Req(Some(U64Str(20))),
            mountable_entity: Req::null(),
        }],
    }));
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    normalizer
        .observe(entity_observation(0, 10, parts), &mut sink)
        .expect("vehicle spawn");
    assert_eq!(sink.take_events().len(), 1);
    normalizer
        .observe(entity_observation(1, 20, network_only(2)), &mut sink)
        .expect("mountable spawn");
    assert_eq!(
        sink.take_events().len(),
        2,
        "target spawn and follower patch"
    );
    assert_eq!(
        normalizer.links.followers_of(20).len(),
        1,
        "the mount point links the vehicle"
    );
    let replace = PartialComponents {
        base_vehicle: Some(Box::new(BaseVehicleComponent {
            mount_points: Vec::new(),
        })),
        ..PartialComponents::default()
    };
    normalizer
        .observe(entity_observation(2, 10, replace), &mut sink)
        .expect("empty mount list");
    let events = sink.take_events();
    assert_eq!(events.len(), 1, "the vehicle patch");
    let Event::Patch(patch) = &events[0] else {
        panic!("expected patch");
    };
    assert!(
        patch
            .set
            .base_vehicle
            .as_ref()
            .expect("vehicle")
            .mount_points
            .is_empty(),
        "the new list replaces the old one"
    );
    assert!(
        normalizer.links.followers_of(20).is_empty(),
        "the old follower edge is gone"
    );
}

#[test]
fn absent_mount_index_never_links() {
    let mut parts = network_only(5);
    parts.base_vehicle = Some(Box::new(BaseVehicleComponent {
        mount_points: vec![MountPoint {
            index: Req::null(),
            mountable_id: Req(Some(U64Str(20))),
            mountable_entity: Req::null(),
        }],
    }));
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    normalizer
        .observe(entity_observation(0, 10, parts), &mut sink)
        .expect("vehicle spawn");
    let spawned = sink.take_events();
    assert_eq!(spawned.len(), 1);
    let Event::Spawn(body) = &spawned[0] else {
        panic!("expected spawn");
    };
    assert!(
        body.components
            .base_vehicle
            .as_ref()
            .expect("vehicle")
            .mount_points[0]
            .mountable_entity
            .0
            .is_none(),
        "absent index leaves the link unknown"
    );
    normalizer
        .observe(entity_observation(1, 20, network_only(2)), &mut sink)
        .expect("target spawn");
    assert_eq!(
        sink.take_events().len(),
        1,
        "an unindexed mount point creates no follower edge"
    );
}

type LinkCaseMake = fn(u64) -> PartialComponents;
type LinkCaseGet = fn(&ComponentMap) -> Option<(u64, Option<EntityKey>)>;

fn assert_link_change_case(label: &str, make: LinkCaseMake, get: LinkCaseGet) {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    normalizer
        .observe(entity_observation(0, 30, network_only(2)), &mut sink)
        .expect("first target");
    let mut spawn = make(30);
    spawn.network = network_only(2).network;
    normalizer
        .observe(entity_observation(1, 10, spawn), &mut sink)
        .expect("follower spawn");
    let spawned = sink.take_events();
    assert_eq!(spawned.len(), 2, "{label}: target and follower spawn");
    let Event::Spawn(body) = &spawned[1] else {
        panic!("{label}: expected follower spawn");
    };
    assert_eq!(
        get(&body.components),
        Some((30, Some(EntityKey::new(30, 0).expect("key")))),
        "{label}: the link resolves at spawn"
    );
    // A later partial packet changes the raw ID and also carries a
    // transform. The world must apply the link component too, not only the
    // transform, or the link index and the world disagree.
    let mut changed = make(40);
    changed.transform = Some(PartialTransform {
        position: Some([finite_f32(1.0), finite_f32(2.0), finite_f32(3.0)].map(Some)),
        rotation: None,
        position_source: Some(PositionSource::EntityPosition),
        rotation_source: None,
        space: None,
    });
    normalizer
        .observe(entity_observation(2, 10, changed), &mut sink)
        .expect("link raw change");
    let patched = sink.take_events();
    let Event::Patch(body) = &patched[patched.len() - 1] else {
        panic!("{label}: expected patch");
    };
    assert_eq!(
        get(&body.set),
        Some((40, None)),
        "{label}: the new raw ID is unresolved until its target appears"
    );
    normalizer
        .observe(entity_observation(3, 40, network_only(2)), &mut sink)
        .expect("second target");
    let events = sink.take_events();
    let Event::Patch(body) = &events[events.len() - 1] else {
        panic!("{label}: expected follower refresh");
    };
    assert_eq!(
        get(&body.set),
        Some((40, Some(EntityKey::new(40, 0).expect("key")))),
        "{label}: the link rebinds to the new target"
    );
}

#[test]
fn a_link_raw_change_survives_a_transform_in_the_same_packet() {
    let cases: Vec<(&str, LinkCaseMake, LinkCaseGet)> = vec![
        (
            "equipment",
            |raw| PartialComponents {
                equipment: Some(Box::new(EquipmentComponent {
                    mounted_id: Req(Some(U64Str(raw))),
                    mounted_entity: Req::null(),
                    underwear: Req(Some(0)),
                    respawn_id: Req::null(),
                })),
                ..PartialComponents::default()
            },
            |map| {
                let equipment = map.equipment.as_ref()?;
                Some((equipment.mounted_id.0?.0, equipment.mounted_entity.0))
            },
        ),
        (
            "io",
            |raw| PartialComponents {
                io: Some(Box::new(IoComponent {
                    inputs: vec![io_slot(0, raw)],
                    outputs: Vec::new(),
                })),
                ..PartialComponents::default()
            },
            |map| {
                let slot = &map.io.as_ref()?.inputs[0];
                Some((slot.connected_id.0?.0, slot.connected_entity.0))
            },
        ),
        (
            "motor boat",
            |raw| PartialComponents {
                motor_boat: Some(Box::new(crate::contract::MotorBoatComponent {
                    storage_id: Req(Some(U64Str(raw))),
                    storage_entity: Req::null(),
                    fuel_storage_id: Req::null(),
                    fuel_storage_entity: Req::null(),
                })),
                ..PartialComponents::default()
            },
            |map| {
                let boat = map.motor_boat.as_ref()?;
                Some((boat.storage_id.0?.0, boat.storage_entity.0))
            },
        ),
        (
            "vehicle mount",
            |raw| PartialComponents {
                base_vehicle: Some(Box::new(BaseVehicleComponent {
                    mount_points: vec![MountPoint {
                        index: Req(Some(0)),
                        mountable_id: Req(Some(U64Str(raw))),
                        mountable_entity: Req::null(),
                    }],
                })),
                ..PartialComponents::default()
            },
            |map| {
                let point = &map.base_vehicle.as_ref()?.mount_points[0];
                Some((point.mountable_id.0?.0, point.mountable_entity.0))
            },
        ),
    ];
    for (label, make, get) in cases {
        assert_link_change_case(label, make, get);
    }
}

#[test]
fn fresh_bind_resolves_against_world() {
    let key = EntityKey::new(10, 0).expect("key");
    let target = EntityKey::new(20, 0).expect("key");
    let mut world = World::new();
    let mut links = LinkIndex::default();
    assert_eq!(
        links.bind(&world, key, PARENT_TOKEN, 20),
        None,
        "unknown target binds to none"
    );
    assert_eq!(
        links.parent_link(key),
        Some(LinkBinding {
            raw: 20,
            bound: None
        })
    );
    world
        .apply_validated(&spawn_event(0, target, ComponentMap::default()))
        .expect("target spawn applies");
    assert_eq!(
        links.bind(&world, key, PARENT_TOKEN, 20),
        Some(target),
        "a later bind re-resolves against the world"
    );
}

#[test]
fn a_shared_raw_keeps_its_follower_edge_after_another_token_changes() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    // Parent and IO output both reference raw 20.
    normalizer
        .observe(
            entity_observation(0, 10, build_linked_follower()),
            &mut sink,
        )
        .expect("follower spawn");
    let _ = sink.take_events();
    normalizer
        .observe(
            entity_observation(
                1,
                10,
                PartialComponents {
                    parent: Some(crate::decode::PartialParent {
                        network_id: Supplied::Value(U64Str(40)),
                        bone: Supplied::Absent,
                    }),
                    ..PartialComponents::default()
                },
            ),
            &mut sink,
        )
        .expect("parent changes away from 20");
    let _ = sink.take_events();
    normalizer
        .observe(entity_observation(2, 20, network_only(2)), &mut sink)
        .expect("target spawn");
    let events = sink.take_events();
    let Event::Patch(patch) = events.last().expect("follower patch") else {
        panic!("expected follower patch, got {events:?}");
    };
    assert_eq!(patch.entity.network(), 10);
    assert_eq!(
        patch.set.io.as_ref().expect("io refreshes").outputs[0]
            .connected_entity
            .0,
        Some(EntityKey::new(20, 0).expect("key")),
        "the IO edge to 20 survives a parent change"
    );
}

#[test]
fn a_removed_target_rebinds_after_respawn() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    normalizer
        .observe(
            entity_observation(0, 10, build_linked_follower()),
            &mut sink,
        )
        .expect("follower spawn");
    let _ = sink.take_events();
    normalizer
        .observe(entity_observation(1, 20, network_only(2)), &mut sink)
        .expect("first target spawn");
    let _ = sink.take_events();
    normalizer
        .observe(remove_observation(2, 20, 0), &mut sink)
        .expect("target removal");
    let _ = sink.take_events();
    normalizer
        .observe(entity_observation(3, 20, network_only(2)), &mut sink)
        .expect("target respawn");
    let events = sink.take_events();
    let Event::Patch(patch) = events.last().expect("follower patch") else {
        panic!("expected follower patch, got {events:?}");
    };
    let respawned = EntityKey::new(20, 1).expect("key");
    assert_eq!(
        patch.set.parent.as_ref().expect("parent").entity.0,
        Some(respawned),
        "the link rebinds to the respawned target"
    );
}

#[test]
fn index_mutation_keeps_the_follower_map_consistent() {
    let key = EntityKey::new(10, 0).expect("key");
    let mut index = LinkIndex::default();
    let mut world = World::new();
    let target = EntityKey::new(20, 0).expect("key");
    world
        .apply_validated(&spawn_event(0, target, ComponentMap::default()))
        .expect("target spawn");
    assert_eq!(index.followers_of(20).len(), 0);
    assert_eq!(index.bind(&world, key, PARENT_TOKEN, 20), Some(target));
    assert_eq!(index.followers_of(20), vec![key]);
    index.drop_key(key);
    assert_eq!(index.followers_of(20).len(), 0);
    assert_eq!(index.parent_link(key), None);
}

fn assert_clear_drops_the_edge(parts: PartialComponents, name: ComponentName, raw: u64) {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    normalizer
        .observe(entity_observation(0, 10, parts), &mut sink)
        .expect("follower spawn");
    let key = EntityKey::new(10, 0).expect("key");
    assert_eq!(normalizer.links.followers_of(raw), vec![key]);
    let _ = sink.take_events();
    normalizer
        .observe(entity_clear_observation(1, 10, vec![name]), &mut sink)
        .expect("component clear");
    let events = sink.take_events();
    assert_eq!(events.len(), 1);
    let Event::Patch(body) = &events[0] else {
        panic!("expected clear patch");
    };
    assert!(body.clear.contains(&name));
    assert!(
        normalizer.links.followers_of(raw).is_empty(),
        "{name:?} clear drops the follower edge"
    );
}

#[test]
fn clearing_a_link_component_removes_its_follower_edge() {
    let mut io = network_only(1);
    io.io = Some(Box::new(IoComponent {
        inputs: vec![io_slot(0, 50)],
        outputs: Vec::new(),
    }));
    assert_clear_drops_the_edge(io, ComponentName::Io, 50);

    let mut equipment = network_only(1);
    equipment.equipment = Some(Box::new(EquipmentComponent {
        mounted_id: Req(Some(U64Str(50))),
        mounted_entity: Req::null(),
        underwear: Req(Some(0)),
        respawn_id: Req::null(),
    }));
    assert_clear_drops_the_edge(equipment, ComponentName::Equipment, 50);

    let mut parent = network_only(1);
    parent.parent = Some(crate::decode::PartialParent {
        network_id: Supplied::Value(U64Str(50)),
        bone: Supplied::Absent,
    });
    assert_clear_drops_the_edge(parent, ComponentName::Parent, 50);
}

#[test]
fn a_two_entity_parent_cycle_resolves_both_links() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    let mut first = network_only(1);
    first.parent = Some(crate::decode::PartialParent {
        network_id: Supplied::Value(U64Str(20)),
        bone: Supplied::Absent,
    });
    normalizer
        .observe(entity_observation(0, 10, first), &mut sink)
        .expect("first entity spawn");
    let _ = sink.take_events();
    let mut second = network_only(2);
    second.parent = Some(crate::decode::PartialParent {
        network_id: Supplied::Value(U64Str(10)),
        bone: Supplied::Absent,
    });
    normalizer
        .observe(entity_observation(1, 20, second), &mut sink)
        .expect("second entity spawn");
    let events = sink.take_events();
    assert_eq!(events.len(), 2, "spawn plus follower patch");
    let Event::Spawn(body) = &events[0] else {
        panic!("expected spawn");
    };
    assert_eq!(
        body.components.parent.as_ref().expect("parent").entity.0,
        Some(EntityKey::new(10, 0).expect("key"))
    );
    let Event::Patch(body) = &events[1] else {
        panic!("expected follower patch");
    };
    assert_eq!(
        body.set.parent.as_ref().expect("parent").entity.0,
        Some(EntityKey::new(20, 0).expect("key"))
    );
}

#[test]
fn removing_the_parent_keeps_an_edge_used_by_another_token() {
    let key = EntityKey::new(10, 0).expect("key");
    let mut index = LinkIndex::default();
    let world = World::new();
    let output = LinkToken {
        component: ComponentName::Io,
        slot: 0,
        output: true,
    };
    index.bind(&world, key, PARENT_TOKEN, 20);
    index.bind(&world, key, output, 20);
    assert_eq!(index.followers_of(20), vec![key]);
    index.remove_parent(key);
    assert_eq!(
        index.followers_of(20),
        vec![key],
        "the IO token still references 20"
    );
    index.drop_key(key);
    assert_eq!(index.followers_of(20).len(), 0);
}
