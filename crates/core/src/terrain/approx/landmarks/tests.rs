#![expect(
    clippy::cast_possible_truncation,
    reason = "test places are exact enough as f32"
)]

use super::*;

fn marker([x, height, z]: [f64; 3]) -> Ground {
    Ground {
        x: x as f32,
        z: z as f32,
        height: height as f32,
        biome: None,
        forest: false,
        source: Source::Marker,
    }
}

/// Markers of one pattern at a place on the map.
fn placed(pattern: &Pattern, origin: [f64; 3], yaw: f64) -> Vec<Ground> {
    pattern
        .markers
        .iter()
        .map(|offset| {
            let place = turned(*offset, yaw);
            marker([0, 1, 2].map(|axis| place[axis] + origin[axis]))
        })
        .collect()
}

/// Vending machines of players on a building grid.
fn shops() -> Vec<Ground> {
    (0..300)
        .map(|index| {
            let row = f64::from(index / 20);
            marker([
                f64::from(index % 20) * 3.0,
                20.0 + row % 4.0 * 3.0,
                row * 3.0,
            ])
        })
        .collect()
}

#[test]
fn a_monument_is_found_from_its_markers() {
    for (index, pattern) in PATTERNS.iter().enumerate() {
        let origin = [
            -812.25,
            if pattern.at_sea_level { 0.0 } else { 23.79 },
            440.5,
        ];
        let yaw = 0.7 + index as f64;
        let mut ground = shops();
        ground.extend(placed(pattern, origin, yaw));
        let found = locate(&ground);
        assert_eq!(found.len(), 1, "{}", pattern.name);
        assert_eq!(found[0].prefab_id, pattern.prefab_id);
        assert!(length(minus(found[0].origin, origin)) < 0.005);
        assert!((found[0].yaw - yaw).abs() < 0.001, "{}", found[0].yaw);
        let placement = found[0].placement();
        assert!((placement.rotation[1].get() - yaw.to_degrees() as f32).abs() < 0.05);
        assert_eq!(placement.scale, [finite(1.0); 3]);
    }
}

#[test]
fn an_incomplete_or_moved_pattern_gives_nothing() {
    assert!(locate(&shops()).is_empty(), "shops alone");
    for pattern in &PATTERNS {
        let origin = [100.0, 0.0, 100.0];
        for gone in 0..pattern.markers.len() {
            let mut ground = placed(pattern, origin, 1.0);
            ground.remove(gone);
            assert!(
                locate(&ground).is_empty(),
                "{} without {gone}",
                pattern.name
            );
            let mut ground = placed(pattern, origin, 1.0);
            ground[gone].x += 0.2;
            assert!(locate(&ground).is_empty(), "{} moved {gone}", pattern.name);
        }
        if pattern.at_sea_level {
            assert_eq!(locate(&placed(pattern, [100.0, 5.0, 100.0], 1.0)).len(), 0);
        }
    }
    let feet: Vec<Ground> = placed(&PATTERNS[1], [0.0; 3], 0.0)
        .into_iter()
        .map(|point| Ground {
            source: Source::Feet,
            ..point
        })
        .collect();
    assert!(locate(&feet).is_empty(), "only markers count");
}

#[test]
fn level_ground_lies_below_the_outpost_only() {
    let outpost = &locate(&placed(&PATTERNS[0], [50.0, 23.5, -60.0], 0.3))[0];
    let ground = outpost.ground();
    assert!(ground.len() > 800);
    for point in ground {
        assert!((point.height - 23.5).abs() < 0.01);
        assert!((point.x - 50.0).hypot(point.z + 60.0) < 85.1);
    }
    let village = &locate(&placed(&PATTERNS[1], [50.0, 0.0, -60.0], 0.3))[0];
    assert_eq!(village.ground().len(), 0);
}
