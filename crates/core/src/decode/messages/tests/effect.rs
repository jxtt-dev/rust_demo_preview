use super::*;
use crate::contract::F32;

fn triple(values: [f32; 3]) -> Vec<u8> {
    [
        fixed32_field(1, values[0]),
        fixed32_field(2, values[1]),
        fixed32_field(3, values[2]),
    ]
    .concat()
}

#[test]
fn effect_decodes_known_fields() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = [
        scalar(1, 3),
        scalar(2, 5),
        scalar(3, 2),
        msg(4, &triple([1.0, 2.0, 3.0])),
        msg(5, &triple([4.0, 5.0, 6.0])),
        fixed32_field(6, 1.5),
        scalar(7, 42),
        scalar(8, 1),
        scalar(9, 900),
        fixed32_field(10, 2.5),
        scalar(12, 77),
    ]
    .concat();
    let obs = decode_one(&mut decoder, &body, 153);
    match &obs[0].body {
        ObservationBody::Effect(payload) => {
            assert_eq!(payload.pooled_string_id, 5);
            assert_eq!(payload.effect_type, Some(3));
            assert_eq!(payload.number, Some(2));
            assert_eq!(payload.target_id, Some(42));
            assert_eq!(
                payload.origin.expect("origin").map(|v| v.map(F32::get)),
                [Some(1.0), Some(2.0), Some(3.0)]
            );
            assert_eq!(
                payload.normal.expect("normal").map(|v| v.map(F32::get)),
                [Some(4.0), Some(5.0), Some(6.0)]
            );
            assert_eq!(payload.scale.map(F32::get), Some(1.5));
            assert_eq!(payload.bone, Some(1));
            assert_eq!(payload.source_steam_id, Some(900));
            assert_eq!(payload.distance_override.map(F32::get), Some(2.5));
            assert_eq!(payload.source_entity_id, Some(77));
        }
        other => panic!("expected effect, got {other:?}"),
    }
}

#[test]
fn effect_field_eleven_is_recorded_as_unsupported() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = [scalar(2, 5), scalar(11, 1)].concat();
    let obs = decode_one(&mut decoder, &body, 153);
    assert!(matches!(obs[0].body, ObservationBody::Effect(_)));
    assert!(
        decoder
            .coverage()
            .unsupported_fields
            .iter()
            .any(|name| name == "EffectData.field11")
    );
}

#[test]
fn effect_requires_a_pooled_string() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    decode_err(
        &mut decoder,
        &scalar(3, 2),
        153,
        "EffectData requires pooledStringId",
    );
}

#[test]
fn effect_rejects_a_repeated_field_and_the_wrong_wire_type() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let repeated = [scalar(2, 5), scalar(2, 6)].concat();
    decode_err(
        &mut decoder,
        &repeated,
        153,
        "duplicate supported singular field 2",
    );
    decode_err(
        &mut decoder,
        &fixed32_field(2, 1.0),
        153,
        "field 2 requires wire type 0",
    );
}
