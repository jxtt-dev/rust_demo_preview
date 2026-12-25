use super::*;
use crate::terrain::test_helpers::temp_map;
use crate::test_fixtures::{demo_bytes, frame, header_payload, msg, scalar};

/// Rolling hills in metres, with sea outside a 700 m circle.
fn hill(x: f32, z: f32) -> f32 {
    let shore = 700.0 - x.hypot(z);
    if shore < 0.0 {
        shore * 0.3
    } else {
        shore * 0.05 + 6.0 * (x / 90.0).sin() * (z / 110.0).cos() * (shore / 100.0).min(1.0)
    }
}

/// Plants on a jittered lattice wherever the hill is above the sea.
fn plants(step: usize) -> Vec<Ground> {
    let mut out = Vec::new();
    for row in (0..2000).step_by(step) {
        for column in (0..2000).step_by(step) {
            let jitter = ((row * 7 + column * 13) % 11) as f32;
            let (x, z) = (
                column as f32 - 1000.0 + jitter,
                row as f32 - 1000.0 - jitter,
            );
            if x.hypot(z) < 690.0 {
                out.push(Ground {
                    x,
                    z,
                    height: hill(x, z),
                    biome: Some(Biome::Arctic),
                    forest: false,
                    source: Source::Plant,
                });
            }
        }
    }
    out
}

fn stored_height(prepared: &PreparedMap, side: usize, column: usize, row: usize) -> f32 {
    let at = (row * side + column) * 4;
    let bytes = prepared.terrain.heights[at..at + 4]
        .first_chunk()
        .expect("four bytes");
    f32::from_le_bytes(*bytes)
}

#[test]
fn hills_and_sea_are_rebuilt_from_plants() {
    let prepared = build(2000, &plants(25)).expect("build");
    let side = grid_side(2000);
    assert_eq!(prepared.terrain.heights.len(), side * side * 4);
    let step = 2000.0 / (side - 1) as f32;
    let mut errors = Vec::new();
    for row in (0..side).step_by(9) {
        for column in (0..side).step_by(9) {
            let (x, z) = (column as f32 * step - 1000.0, row as f32 * step - 1000.0);
            let height = stored_height(&prepared, side, column, row);
            if x.hypot(z) < 650.0 {
                errors.push((height - hill(x, z)).abs());
            } else if x.hypot(z) > 900.0 {
                assert!(height < -5.0, "open sea at {x} {z}: {height}");
            }
        }
    }
    errors.sort_by(f32::total_cmp);
    assert!(
        errors[errors.len() / 2] < 0.2,
        "median {}",
        errors[errors.len() / 2]
    );
    assert!(
        errors[errors.len() * 9 / 10] < 0.8,
        "p90 {}",
        errors[errors.len() * 9 / 10]
    );
}

#[test]
fn the_result_is_marked_as_approximate_and_has_no_decor() {
    let prepared = build(2000, &plants(25)).expect("build");
    assert_eq!(prepared.terrain.warnings.len(), 1);
    assert!(prepared.terrain.warnings[0].starts_with(APPROXIMATE_TERRAIN_MARK));
    assert!(prepared.decor.is_empty());
}

#[test]
fn a_point_without_a_biome_takes_the_biome_around_it() {
    let ground = plants(25);
    let mut bare = ground.clone();
    for point in bare.iter_mut().step_by(3) {
        point.biome = None;
    }
    let side = grid_side(2000);
    let heights = vec![10.0; side * side];
    assert_eq!(
        paint(2000, side, &heights, &ground),
        paint(2000, side, &heights, &bare)
    );
}

#[test]
fn too_few_points_are_an_error() {
    let mut ground = plants(25);
    ground.truncate(MIN_GROUND_POINTS - 1);
    assert!(matches!(build(2000, &ground), Err(MapError::Terrain(_))));
}

#[test]
fn without_a_tree_list_the_known_ground_is_kept_and_no_sea_is_added() {
    let objects: Vec<Ground> = plants(25)
        .into_iter()
        .filter(|point| point.x.abs() < 300.0 && point.z.abs() < 300.0)
        .map(|point| Ground {
            source: Source::Object,
            ..point
        })
        .collect();
    let prepared = build(2000, &objects).expect("build");
    assert!(prepared.terrain.warnings[0].contains("no tree list"));
    let side = grid_side(2000);
    let step = grid_step(2000, side);
    let heights: Vec<f32> = (0..side * side)
        .map(|cell| stored_height(&prepared, side, cell % side, cell / side))
        .collect();
    let at = |x: f32, z: f32| {
        let place = extra(Source::Object, x, z, 0.0);
        fit::sample(side, &heights, grid_point(2000, step, &place))
    };
    assert!((at(0.0, 0.0) - hill(0.0, 0.0)).abs() < 0.5);
    let edge = at(-900.0, 0.0);
    assert!(edge > 0.0 && edge < 100.0, "far ground stays plain: {edge}");
}

/// A point of `source` near the middle of the hills.
fn extra(source: Source, x: f32, z: f32, above: f32) -> Ground {
    Ground {
        x,
        z,
        height: hill(x, z) + above,
        biome: None,
        forest: false,
        source,
    }
}

#[test]
fn feet_correct_the_ground_and_feet_on_objects_do_not() {
    let side = grid_side(2000);
    // A clearing of 160 m without plants.
    let mut ground: Vec<Ground> = plants(25)
        .into_iter()
        .filter(|point| point.x.abs() > 80.0 || point.z.abs() > 80.0)
        .collect();
    let error = |ground: &[Ground]| {
        let heights = fit_heights(2000, side, ground, true);
        let step = grid_step(2000, side);
        let mut worst = 0.0_f32;
        for z in (-40..=40).step_by(8) {
            let place = grid_point(2000, step, &extra(Source::Feet, 0.0, z as f32, 0.0));
            worst = worst.max((fit::sample(side, &heights, place) - place.height).abs());
        }
        worst
    };
    let before = error(&ground);
    let path = || (-90..=90).step_by(2).map(|z| z as f32);
    ground.extend(path().map(|z| extra(Source::Feet, 0.0, z, 0.0)));
    let after = error(&ground);
    assert!(before > 1.0 && after < 0.25, "{before} -> {after}");
    // A wall next to the path, and feet inside a building.
    ground.extend(path().map(|z| extra(Source::Feet, 1.0, z, 6.0)));
    ground.push(extra(Source::Foundation, 0.0, 20.0, 0.0));
    ground.extend([-1.0, 0.0, 1.0].map(|x| extra(Source::Feet, x, 20.5, 0.9)));
    let raised = error(&ground);
    assert!(raised < 0.3, "{raised}");
}

#[test]
fn grid_side_follows_the_world_size() {
    assert_eq!(grid_side(6000), 1025);
    assert_eq!(grid_side(2048), 1025);
    assert_eq!(grid_side(2000), 513);
    assert_eq!(grid_side(100), 129);
}

#[test]
fn raw_heights_round_trip() {
    for metres in [-500.0_f32, -50.0, 0.0, 12.34, 499.0] {
        let back = f64::from(raw_height(metres)) * HEIGHT_SCALE + HEIGHT_OFFSET;
        assert!((back - f64::from(metres)).abs() < 0.02, "{metres}: {back}");
    }
}

/// Half-precision bits of a whole number up to 2047.
fn half_bits(value: i32) -> u64 {
    let size = u64::from(value.unsigned_abs());
    let sign = if value < 0 { 0x8000 } else { 0 };
    if size == 0 {
        return sign;
    }
    let exponent = u64::from(size.ilog2());
    sign | (exponent + 15) << 10 | (size << (10 - exponent)) & 0x3ff
}

#[test]
fn a_recording_gives_the_same_map_from_disk_and_memory() {
    let mut body = vec![0; 8];
    body.extend(2_644_606_552_u32.to_le_bytes());
    let mut network_id = 0;
    for x in (-900..900).step_by(60) {
        for z in (-900..900).step_by(60) {
            network_id += 1;
            let axes = [
                scalar(1, half_bits(x)),
                scalar(2, half_bits(20)),
                scalar(3, half_bits(z)),
            ];
            let tree = [
                scalar(1, network_id),
                scalar(2, 776_081_273),
                msg(3, &axes.concat()),
            ];
            body.extend(msg(1, &tree.concat()));
        }
    }
    let header = header_payload(100, &scalar(4, 2000), 3);
    let demo = demo_bytes(Some(header.clone()), &frame(0, 149, &body));
    let (_guard, path) = temp_map(&demo);
    let disk = approximate_map(&path).expect("from disk");
    let memory = approximate_map_from_bytes(&demo).expect("from memory");
    assert_eq!(disk.terrain.heights, memory.terrain.heights);
    assert_eq!(disk.terrain.surface, memory.terrain.surface);
    let side = grid_side(2000);
    let middle = stored_height(&disk, side, side / 2, side / 2);
    assert!((middle - 20.0).abs() < 0.05, "flat ground: {middle}");

    let empty = demo_bytes(Some(header), &[]);
    assert!(matches!(
        approximate_map_from_bytes(&empty),
        Err(MapError::Terrain(_))
    ));
    let no_size = demo_bytes(None, &[]);
    assert!(approximate_map_from_bytes(&no_size).is_err());
}

#[test]
fn recordings_of_one_map_add_up_in_any_order() {
    let mut header = crate::test_fixtures::test_header(100, None);
    header.level_size = Some(2000);
    let part = |skip: usize| {
        plants(50)
            .into_iter()
            .skip(skip)
            .step_by(2)
            .collect::<Vec<_>>()
    };
    let mut forward = GroundSurvey::new(&header).expect("survey");
    forward.add(part(0));
    forward.add(part(1));
    forward.add(part(0));
    let mut backward = GroundSurvey::new(&header).expect("survey");
    backward.add(part(1));
    backward.add(part(0));
    assert_eq!(forward.len(), plants(50).len());
    assert_eq!(forward.to_bytes(), backward.to_bytes());
}

#[test]
fn a_survey_reads_only_its_own_map() {
    let demo = |seed: u64| {
        let level = [scalar(3, seed), scalar(4, 2000)].concat();
        demo_bytes(Some(header_payload(100, &level, 3)), &[])
    };
    let (_guard, path) = temp_map(&demo(1));
    let header = read_header(&path).expect("header");
    let mut survey = GroundSurvey::new(&header).expect("survey");
    survey.add_recording(&path, None).expect("same map");
    survey.add_bytes(&demo(1)).expect("same map");
    assert!(survey.add_bytes(&demo(2)).is_err());
}

#[test]
fn a_time_limit_reads_only_the_start() {
    let tree = |network_id: u64, x: i32| {
        let axes = [
            scalar(1, half_bits(x)),
            scalar(2, half_bits(20)),
            scalar(3, 0),
        ];
        let entry = [
            scalar(1, network_id),
            scalar(2, 776_081_273),
            msg(3, &axes.concat()),
        ];
        let mut body = vec![0; 8];
        body.extend(2_644_606_552_u32.to_le_bytes());
        body.extend(msg(1, &entry.concat()));
        body
    };
    let records = [frame(5, 149, &tree(1, 10)), frame(60, 149, &tree(2, 20))].concat();
    let demo = demo_bytes(Some(header_payload(100, &scalar(4, 2000), 3)), &records);
    let (_guard, path) = temp_map(&demo);
    let header = read_header(&path).expect("header");
    for (until, count) in [(Some(5), 1), (None, 2)] {
        let mut survey = GroundSurvey::new(&header).expect("survey");
        survey.add_recording(&path, until).expect("read");
        assert_eq!(survey.len(), count);
    }
}
