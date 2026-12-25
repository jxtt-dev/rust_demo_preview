use super::*;
use crate::test_fixtures::test_header;

fn survey(seed: u32) -> GroundSurvey {
    let mut header = test_header(100, None);
    header.level_size = Some(2000);
    header.level_seed = Some(seed);
    GroundSurvey::new(&header).expect("survey")
}

fn sample(x: f32, source: Source, biome: Option<Biome>) -> Ground {
    Ground {
        x,
        z: -3.25,
        height: 12.5,
        biome,
        forest: biome.is_some(),
        source,
    }
}

fn filled() -> GroundSurvey {
    let mut survey = survey(1);
    survey.add(vec![
        sample(1.0, Source::Plant, Some(Biome::Jungle)),
        sample(2.0, Source::Object, Some(Biome::Arid)),
        sample(3.0, Source::Foundation, None),
        sample(4.0, Source::Resting, None),
        sample(5.0, Source::Feet, None),
        sample(6.0, Source::Marker, None),
    ]);
    survey
}

#[test]
fn saved_points_come_back() {
    let filled = filled();
    let mut again = survey(1);
    again.add_saved(&filled.to_bytes()).expect("read");
    assert_eq!(again.ground(), filled.ground());
    again.add_saved(&filled.to_bytes()).expect("read twice");
    assert_eq!(again.len(), 6);
}

#[test]
fn damaged_bytes_and_other_maps_change_nothing() {
    let bytes = filled().to_bytes();
    let mut wrong_source = bytes.clone();
    wrong_source[HEAD_LEN + 12] = 9;
    let mut outside = bytes.clone();
    outside[HEAD_LEN..HEAD_LEN + 4].copy_from_slice(&9000.0_f32.to_le_bytes());
    let mut not_a_number = bytes.clone();
    not_a_number[HEAD_LEN..HEAD_LEN + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    let mut empty = survey(1);
    for damaged in [
        &bytes[..bytes.len() - 1],
        &bytes[..bytes.len() - POINT_LEN],
        &bytes[..10],
        &[],
        &wrong_source,
        &outside,
        &not_a_number,
    ] {
        assert!(empty.add_saved(damaged).is_err());
    }
    let mut other = survey(2);
    assert!(other.add_saved(&bytes).is_err());
    assert!(empty.is_empty() && other.is_empty());
}
