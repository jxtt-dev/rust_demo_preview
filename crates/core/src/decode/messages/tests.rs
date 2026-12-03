mod console;
mod effect;
mod entity_state;
mod motion;
mod rpc;

use super::super::decoder::Decoder;
use super::super::observation::ObservationBody;
use super::super::test_helpers::*;
use super::rpc::{METHOD_UPDATE_ITEM, METHOD_UPDATE_ITEM_CONTAINER};
use crate::test_fixtures::*;

fn fixed32_field(field: u32, value: f32) -> Vec<u8> {
    let mut o = encode_varint((u64::from(field) << 3) | 5);
    o.extend_from_slice(&value.to_le_bytes());
    o
}

fn console_body(text: &str) -> Vec<u8> {
    let raw = text.as_bytes();
    let mut out = u32::try_from(raw.len())
        .expect("console fits")
        .to_le_bytes()
        .to_vec();
    out.extend_from_slice(raw);
    out
}

fn convar_text(text: &str) -> Vec<u8> {
    let mut out = u32::try_from(text.len())
        .expect("convar text fits")
        .to_le_bytes()
        .to_vec();
    out.extend_from_slice(text.as_bytes());
    out
}

fn rpc_body(target: u64, method: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = target.to_le_bytes().to_vec();
    out.extend_from_slice(&method.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn le_words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// Pin the documented field numbers of the non-entity messages.
///
/// A changed field number makes its decoder record the field as unsupported,
/// which fails the matching table row.
#[test]
fn message_field_numbers_stay_fixed() {
    let vector = [
        fixed32_field(1, 1.0),
        fixed32_field(2, 2.0),
        fixed32_field(3, 3.0),
    ]
    .concat();
    let effect_fields: [(u32, Vec<u8>, bool); 12] = [
        (1, scalar(1, 3), false),
        (2, Vec::new(), false),
        (3, scalar(3, 4), false),
        (4, msg(4, &vector), false),
        (5, msg(5, &vector), false),
        (6, fixed32_field(6, 1.5), false),
        (7, scalar(7, 8), false),
        (8, scalar(8, 9), false),
        (9, scalar(9, 10), false),
        (10, fixed32_field(10, 2.5), false),
        (11, scalar(11, 1), true),
        (12, scalar(12, 11), false),
    ];
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    for (field, extra, unsupported) in effect_fields {
        let mut body = scalar(2, 5);
        body.extend(extra);
        let obs = decode_one(&mut decoder, &body, 153);
        assert!(
            matches!(obs[0].body, ObservationBody::Effect(_)),
            "EffectData field {field}"
        );
        let recorded = decoder
            .coverage()
            .unsupported_fields
            .contains(&format!("EffectData.field{field}"));
        assert_eq!(recorded, unsupported, "EffectData field {field}");
    }

    let tick_fields: [(u32, Vec<u8>); 3] =
        [(2, msg(2, &vector)), (4, msg(4, &[])), (7, scalar(7, 5))];
    for (field, body) in tick_fields {
        let obs = decode_one(&mut decoder, &body, 155);
        assert!(
            matches!(obs[0].body, ObservationBody::Tick(_)),
            "PlayerTick field {field}"
        );
        assert!(
            !decoder
                .coverage()
                .unsupported_fields
                .contains(&format!("PlayerTick.field{field}")),
            "PlayerTick field {field}"
        );
    }

    let container = container_bytes(9, 4, &[]);
    let rpc_fields: [(&str, u32, u32, Vec<u8>); 3] = [
        (
            "UpdateItemContainer",
            METHOD_UPDATE_ITEM_CONTAINER,
            1,
            scalar(1, 1),
        ),
        (
            "UpdateItemContainer",
            METHOD_UPDATE_ITEM_CONTAINER,
            2,
            [scalar(1, 1), msg(2, &container)].concat(),
        ),
        (
            "UpdateItem",
            METHOD_UPDATE_ITEM,
            1,
            msg(1, &item_bytes(1, 2, 0, 1)),
        ),
    ];
    for (message, method, field, body) in rpc_fields {
        decode_one(&mut decoder, &rpc_body(1, method, &body), 149);
        assert!(
            !decoder
                .coverage()
                .unsupported_fields
                .contains(&format!("{message}.field{field}")),
            "{message} field {field}"
        );
    }
}
