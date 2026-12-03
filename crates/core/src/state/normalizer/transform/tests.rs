use super::*;
use crate::contract::{Event, F32, ParentComponent, PositionSource, TransformSpace};
use crate::decode::{PartialComponents, PartialTransform, PositionPayload, TickPayload};
use crate::state::test_helpers::*;
use crate::state::{CollectSink, Normalizer, World};

fn spawn_with_position(steam: u64) -> PartialComponents {
    let mut spawn = player_parts(steam, "rec");
    spawn.transform = Some(PartialTransform {
        position: Some([finite_f32(1.0), finite_f32(2.0), finite_f32(3.0)].map(Some)),
        rotation: Some([F32::ZERO, F32::ZERO, F32::ZERO].map(Some)),
        position_source: Some(PositionSource::EntityPosition),
        rotation_source: Some(crate::contract::RotationSource::EntityPosition),
        space: Some(TransformSpace::World),
    });
    spawn
}

#[test]
fn recorder_entity_position_without_new_data_emits_no_patch() {
    let steam = 9_007_199_254_740_995_u64;
    let mut normalizer = Normalizer::new(&test_header(31_000, Some(steam)));
    let mut sink = CollectSink::default();
    normalizer
        .observe(
            entity_observation(0, 1, spawn_with_position(steam)),
            &mut sink,
        )
        .expect("recorder spawn");
    let spawned = sink.take_events();
    assert_eq!(spawned.len(), 1);
    assert_eq!(normalizer.recorder.bound(), Some(1));
    // Alternate EntityPosition on the recorder is discarded; an unchanged
    // rotation alone must not emit a patch.
    let update = PartialComponents {
        transform: Some(PartialTransform {
            position: Some([finite_f32(9.0), finite_f32(9.0), finite_f32(9.0)].map(Some)),
            rotation: Some([F32::ZERO, F32::ZERO, F32::ZERO].map(Some)),
            position_source: Some(PositionSource::EntityPosition),
            rotation_source: Some(crate::contract::RotationSource::EntityPosition),
            space: None,
        }),
        ..PartialComponents::default()
    };
    normalizer
        .observe(entity_observation(1, 1, update), &mut sink)
        .expect("discarded position emits nothing");
    let events = sink.take_events();
    assert!(events.is_empty(), "unchanged rotation emits no patch");
}

#[test]
fn a_live_position_sample_patches_the_known_transform() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    normalizer
        .observe(entity_observation(0, 1, network_only(2)), &mut sink)
        .expect("spawn");
    assert_eq!(sink.take_events().len(), 1);
    normalizer
        .observe(
            position_observation(
                1,
                1,
                PositionPayload {
                    position: [finite_f32(4.0), finite_f32(5.0), finite_f32(6.0)],
                    rotation: [F32::ZERO; 3],
                    parent_id: None,
                },
            ),
            &mut sink,
        )
        .expect("position sample");
    let events = sink.take_events();
    assert_eq!(events.len(), 1);
    let Event::Patch(body) = &events[0] else {
        panic!("expected patch");
    };
    let transform = body.set.transform.as_ref().expect("transform");
    assert_eq!(
        transform.position.0.expect("position")[1].expect("y").get(),
        5.0
    );
    assert_eq!(
        transform.position_source.0,
        Some(PositionSource::EntityPosition)
    );
}

#[test]
fn a_tick_patches_model_state_and_clears_a_zero_parent() {
    let steam = 9_007_199_254_740_995_u64;
    let mut normalizer = Normalizer::new(&test_header(31_000, Some(steam)));
    let mut sink = CollectSink::default();
    let mut spawn = player_parts(steam, "rec");
    spawn.parent = Some(crate::decode::PartialParent {
        network_id: crate::decode::Supplied::Value(U64Str(20)),
        bone: crate::decode::Supplied::Value(4),
    });
    spawn.model_state = Some(ModelStateComponent {
        water_level: Req(Some(finite_f32(1.0))),
        look_dir: Req(Some([Some(F32::ZERO), Some(F32::ZERO), Some(F32::ZERO)])),
        flags: Req(Some(3)),
        pose_type: Req::null(),
        velocity: Req::null(),
        ladder_type: Req::null(),
    });
    normalizer
        .observe(entity_observation(0, 1, spawn), &mut sink)
        .expect("spawn with parent");
    let _ = sink.take_events();
    normalizer
        .observe(
            tick_observation(
                1,
                TickPayload {
                    position: None,
                    model_state: Some(ModelStateComponent {
                        water_level: Req(Some(finite_f32(2.0))),
                        look_dir: Req::null(),
                        flags: Req::null(),
                        pose_type: Req::null(),
                        velocity: Req::null(),
                        ladder_type: Req::null(),
                    }),
                    parent: Some(0),
                },
            ),
            &mut sink,
        )
        .expect("tick");
    let events = sink.take_events();
    assert_eq!(events.len(), 1);
    let Event::Patch(body) = &events[0] else {
        panic!("expected patch");
    };
    let model_state = body.set.model_state.as_ref().expect("model state");
    assert_eq!(model_state.water_level.0.expect("water level").get(), 2.0);
    assert_eq!(
        model_state.look_dir.0, None,
        "the tick replaces the known model state"
    );
    assert_eq!(model_state.flags.0, None, "omitted fields are null");
    let parent = body.set.parent.as_ref().expect("parent is cleared");
    assert_eq!(parent.network_id.0, Some(U64Str(0)));
    assert_eq!(parent.bone.0, None, "a cleared parent has no bone frame");
}

#[test]
fn a_position_sample_with_a_new_parent_drops_the_old_bone() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    let mut spawn = network_only(2);
    spawn.parent = Some(crate::decode::PartialParent {
        network_id: crate::decode::Supplied::Value(U64Str(20)),
        bone: crate::decode::Supplied::Value(4),
    });
    normalizer
        .observe(entity_observation(0, 1, spawn), &mut sink)
        .expect("spawn with parent");
    let _ = sink.take_events();
    normalizer
        .observe(
            position_observation(
                1,
                1,
                PositionPayload {
                    position: [finite_f32(1.0), finite_f32(1.0), finite_f32(1.0)],
                    rotation: [F32::ZERO; 3],
                    parent_id: Some(30),
                },
            ),
            &mut sink,
        )
        .expect("position with a new parent");
    let events = sink.take_events();
    assert_eq!(events.len(), 1);
    let Event::Patch(body) = &events[0] else {
        panic!("expected patch");
    };
    let parent = body.set.parent.as_ref().expect("parent changes");
    assert_eq!(parent.network_id.0, Some(U64Str(30)));
    assert_eq!(parent.bone.0, None);
    assert_eq!(parent.entity.0, None, "an unknown target stays unresolved");
}

#[test]
fn a_zero_parent_sample_removes_the_parent_link() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    let mut spawn = network_only(2);
    spawn.parent = Some(crate::decode::PartialParent {
        network_id: crate::decode::Supplied::Value(U64Str(20)),
        bone: crate::decode::Supplied::Absent,
    });
    normalizer
        .observe(entity_observation(0, 1, spawn), &mut sink)
        .expect("spawn with parent");
    let _ = sink.take_events();
    normalizer
        .observe(
            position_observation(
                1,
                1,
                PositionPayload {
                    position: [finite_f32(2.0), finite_f32(2.0), finite_f32(2.0)],
                    rotation: [F32::ZERO; 3],
                    parent_id: Some(0),
                },
            ),
            &mut sink,
        )
        .expect("position with a zero parent");
    let events = sink.take_events();
    let Event::Patch(body) = &events[0] else {
        panic!("expected patch");
    };
    let parent = body.set.parent.as_ref().expect("parent is cleared");
    assert_eq!(parent.network_id.0, Some(U64Str(0)));
    assert_eq!(parent.entity.0, None);
}

#[test]
fn an_unchanged_entity_transform_emits_nothing() {
    let mut normalizer = Normalizer::new(&test_header(31_000, None));
    let mut sink = CollectSink::default();
    let position = [finite_f32(1.0), finite_f32(1.0), finite_f32(1.0)].map(Some);
    let mut spawn = network_only(2);
    spawn.transform = Some(PartialTransform {
        position: Some(position),
        rotation: Some([F32::ZERO, F32::ZERO, F32::ZERO].map(Some)),
        position_source: Some(PositionSource::EntityPosition),
        rotation_source: Some(crate::contract::RotationSource::EntityPosition),
        space: None,
    });
    normalizer
        .observe(entity_observation(0, 1, spawn), &mut sink)
        .expect("spawn");
    let _ = sink.take_events();
    normalizer
        .observe(
            entity_observation(
                1,
                1,
                PartialComponents {
                    transform: Some(PartialTransform {
                        position: Some(position),
                        rotation: Some([F32::ZERO, F32::ZERO, F32::ZERO].map(Some)),
                        position_source: Some(PositionSource::EntityPosition),
                        rotation_source: Some(crate::contract::RotationSource::EntityPosition),
                        space: None,
                    }),
                    ..PartialComponents::default()
                },
            ),
            &mut sink,
        )
        .expect("equal entity transform");
    assert!(
        sink.take_events().is_empty(),
        "an equal entity transform is not a change"
    );
}

#[test]
fn a_parent_candidate_against_the_world_stays_unresolved_until_the_target_spawns() {
    let key = EntityKey::new(10, 0).expect("key");
    let mut world = World::new();
    assert_eq!(resolve_candidate(&world, key, 20), None);
    assert_eq!(confirm_candidate(&world, key, None), None);
    let target = EntityKey::new(20, 0).expect("key");
    world
        .apply_validated(&spawn_event(0, target, ComponentMap::default()))
        .expect("target spawn");
    assert_eq!(resolve_candidate(&world, key, 20), Some(target));
    assert_eq!(confirm_candidate(&world, key, Some(target)), Some(target));
    assert_eq!(
        resolve_candidate(&world, key, target.network()),
        Some(target)
    );
}

#[test]
fn a_parent_component_change_marks_a_transform_discontinuity() {
    let old = ComponentMap {
        parent: Some(ParentComponent {
            network_id: Req(Some(U64Str(20))),
            entity: Req::null(),
            bone: Req::null(),
        }),
        transform: Some(TransformComponent {
            position: Req::null(),
            rotation: Req::null(),
            space: TransformSpace::Unverified,
            position_source: Req::null(),
            rotation_source: Req::null(),
            segment: 2,
            discontinuity: false,
        }),
        ..ComponentMap::default()
    };
    let mut changed = ComponentMap {
        parent: Some(ParentComponent {
            network_id: Req(Some(U64Str(30))),
            entity: Req::null(),
            bone: Req::null(),
        }),
        ..ComponentMap::default()
    };
    parent_boundary(&old, &mut changed, &[]);
    let transform = changed.transform.expect("transform is patched");
    assert_eq!(transform.segment, 3);
    assert!(transform.discontinuity);
}

#[test]
fn a_tick_with_a_nonzero_parent_updates_the_parent_link() {
    let steam = 9_007_199_254_740_995_u64;
    let mut normalizer = Normalizer::new(&test_header(31_000, Some(steam)));
    let mut sink = CollectSink::default();
    let mut spawn = player_parts(steam, "rec");
    spawn.parent = Some(crate::decode::PartialParent {
        network_id: crate::decode::Supplied::Value(U64Str(20)),
        bone: crate::decode::Supplied::Value(4),
    });
    normalizer
        .observe(entity_observation(0, 1, spawn), &mut sink)
        .expect("spawn with parent");
    let _ = sink.take_events();
    normalizer
        .observe(
            tick_observation(
                1,
                TickPayload {
                    position: None,
                    model_state: None,
                    parent: Some(30),
                },
            ),
            &mut sink,
        )
        .expect("tick with a nonzero parent");
    let events = sink.take_events();
    assert_eq!(events.len(), 1);
    let Event::Patch(body) = &events[0] else {
        panic!("expected patch");
    };
    let parent = body.set.parent.as_ref().expect("parent changes");
    assert_eq!(parent.network_id.0, Some(U64Str(30)));
    assert_eq!(parent.bone.0, None, "a new parent drops the old bone");
    assert_eq!(parent.entity.0, None, "the target is not live");
}

#[test]
fn a_position_source_change_bumps_the_segment_and_marks_a_discontinuity() {
    let normalizer = Normalizer::new(&test_header(31_000, None));
    let old = ComponentMap {
        transform: Some(TransformComponent {
            position: Req(Some(
                [finite_f32(1.0), finite_f32(2.0), finite_f32(3.0)].map(Some),
            )),
            rotation: Req::null(),
            space: TransformSpace::World,
            position_source: Req(Some(PositionSource::BaseEntity)),
            rotation_source: Req::null(),
            segment: 2,
            discontinuity: false,
        }),
        ..ComponentMap::default()
    };
    let update = PartialTransform {
        position: Some([finite_f32(4.0), finite_f32(5.0), finite_f32(6.0)].map(Some)),
        rotation: None,
        position_source: Some(PositionSource::EntityPosition),
        rotation_source: None,
        space: None,
    };
    let merged = normalizer
        .recorder
        .merge(10, SampleKind::Entity, &old, update)
        .expect("the source change merges");
    assert_eq!(merged.component.segment, 3);
    assert!(merged.component.discontinuity);
    assert_eq!(
        merged.component.position_source.0,
        Some(PositionSource::EntityPosition)
    );
}
