use super::*;
use crate::test_fixtures::{msg, scalar};

const PLAYER: u64 = 77;
const STANDING: u64 = ON_GROUND;

fn floats(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn position(player: u64, place: [f32; 3], parent: Option<u64>) -> Vec<u8> {
    let mut out = player.to_le_bytes().to_vec();
    out.extend(floats(&place));
    out.extend(floats(&[0.0; 4]));
    out.extend(parent.into_iter().flat_map(u64::to_le_bytes));
    out
}

/// Feet with one known player who has `flags`.
fn with_player(flags: u64) -> Feet {
    let mut feet = Feet::default();
    let state = msg(6, &scalar(11, flags));
    let entity = msg(3, &state);
    feet.entity(PLAYER, WireReader::new(&entity))
        .expect("entity");
    feet
}

#[test]
fn a_standing_player_leaves_the_lowest_feet_of_each_square() {
    let mut feet = with_player(STANDING);
    for place in [
        [10.5, 5.0, 3.0],
        [11.0, 4.5, 3.5],
        [11.5, 9.0, 3.5],
        [30.0, 7.0, 3.0],
    ] {
        feet.position(&position(PLAYER, place, None));
    }
    let heights: Vec<f32> = feet.finish().iter().map(|point| point.height).collect();
    assert_eq!(heights.len(), 2);
    assert!((heights[0] - 4.5).abs() < 1e-6 && (heights[1] - 7.0).abs() < 1e-6);
}

#[test]
fn only_standing_players_without_a_parent_count() {
    for flags in [
        0,
        STANDING | 1 << 3,
        STANDING | 1 << 5,
        STANDING | 1 << 6,
        STANDING | 1 << 9,
    ] {
        let mut feet = with_player(flags);
        feet.position(&position(PLAYER, [1.0; 3], None));
        assert!(feet.finish().is_empty(), "flags {flags:#b}");
    }
    let mut feet = with_player(STANDING);
    feet.position(&position(PLAYER, [1.0; 3], Some(5)));
    feet.position(&position(PLAYER + 1, [1.0; 3], None));
    feet.position(&[0; 12]);
    assert_eq!(feet.finish().len(), 0);
}

#[test]
fn a_model_state_changes_only_known_players() {
    let swimming = [
        vec![4 * 8 + 5],
        0.6_f32.to_le_bytes().to_vec(),
        scalar(11, STANDING),
    ]
    .concat();
    let mut feet = with_player(STANDING);
    feet.model_state(PLAYER, &swimming).expect("state");
    feet.position(&position(PLAYER, [1.0; 3], None));
    feet.model_state(9, &scalar(11, STANDING)).expect("state");
    feet.position(&position(9, [1.0; 3], None));
    assert!(feet.lowest.is_empty());
    feet.model_state(PLAYER, &scalar(11, STANDING))
        .expect("state");
    feet.position(&position(PLAYER, [1.0; 3], None));
    assert_eq!(feet.lowest.len(), 1);
}

#[test]
fn the_recorder_stands_too() {
    let axes: Vec<u8> = (1_u8..)
        .zip([4.0_f32, 2.0, 6.0])
        .flat_map(|(field, value)| [vec![field * 8 + 5], value.to_le_bytes().to_vec()].concat())
        .collect();
    let tick = |parent: u64| {
        let mut body = [
            msg(2, &axes),
            msg(4, &scalar(11, STANDING)),
            scalar(7, parent),
        ]
        .concat();
        body.push(0);
        body
    };
    let mut feet = Feet::default();
    feet.tick(&tick(3)).expect("on a vehicle");
    assert!(feet.lowest.is_empty());
    feet.tick(&tick(0)).expect("on the ground");
    let point = feet.finish()[0];
    assert_eq!(
        [point.x, point.height, point.z].map(f32::to_bits),
        [4.0_f32, 2.0, 6.0].map(f32::to_bits)
    );
}
