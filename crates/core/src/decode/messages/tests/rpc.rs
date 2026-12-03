use super::*;
use crate::limits::MAX_DIAGNOSTIC_FIELDS;

#[test]
fn rpc_method_hashes_are_pinned() {
    assert_eq!(METHOD_UPDATE_ITEM_CONTAINER, 1_571_447_769);
    assert_eq!(METHOD_UPDATE_ITEM, 3_559_537_971);
}

#[test]
fn raw_packet_kinds_reach_their_decoders() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let position = {
        let mut body = 42_u64.to_le_bytes().to_vec();
        for value in [1.0_f32, 2.0, 3.0, 4.0, 5.0, 6.0, 0.0] {
            body.extend_from_slice(&value.to_le_bytes());
        }
        body
    };
    let voice = {
        let mut body = 7_u32.to_le_bytes().to_vec();
        body.extend_from_slice(&0_u32.to_le_bytes());
        body.extend_from_slice(&0_u32.to_le_bytes());
        body
    };
    let mut sync = le_words(&[7, 0, 2]);
    sync.extend_from_slice(&0.5_f32.to_le_bytes());
    let container = container_bytes(9, 4, &[]);
    let rpc = rpc_body(
        1,
        METHOD_UPDATE_ITEM_CONTAINER,
        &[scalar(1, 1), msg(2, &container)].concat(),
    );
    let entities = entities(&network_bytes(1), &[]);
    let mut remove = 42_u64.to_le_bytes().to_vec();
    remove.push(0);
    let cases: Vec<(u8, Vec<u8>, &str)> = vec![
        (145, entities, "entity"),
        (146, remove, "remove"),
        (147, le_words(&[1, 0, 2]), "group"),
        (148, le_words(&[1]), "token"),
        (149, rpc, "entity"),
        (150, position, "position"),
        (152, console_body("chat.add \"0\" \"1\" \"hi\""), "chat"),
        (153, scalar(2, 5), "effect"),
        (155, scalar(7, 0), "tick"),
        (161, voice, "voice"),
        (163, le_words(&[1, 0, 0]), "flags"),
        (165, 0_u32.to_le_bytes().to_vec(), "convar"),
        (168, sync, "sync"),
        (159, le_words(&[1]), "token"),
        (160, le_words(&[2]), "token"),
    ];
    for (raw, body, expected) in cases {
        let obs = decode_one(&mut decoder, &body, raw);
        assert_eq!(obs.len(), 1, "raw {raw} emits one observation");
        let got = match &obs[0].body {
            ObservationBody::Entity(_) => "entity",
            ObservationBody::Remove { .. } => "remove",
            ObservationBody::Position { .. } => "position",
            ObservationBody::Tick(_) => "tick",
            ObservationBody::Chat(_) => "chat",
            ObservationBody::Stat(_) => "stat",
            ObservationBody::Effect(_) => "effect",
            ObservationBody::Convar(_) => "convar",
            ObservationBody::Flags(_) => "flags",
            ObservationBody::Sync(_) => "sync",
            ObservationBody::Group(_) => "group",
            ObservationBody::Token(_) => "token",
            ObservationBody::Voice(_) => "voice",
        };
        assert_eq!(got, expected, "raw {raw}");
    }
}

#[test]
fn raw_packet_kinds_map_to_the_packet_table() {
    use crate::decode::packet::PacketType;
    let expected = [
        (145, PacketType::Entities),
        (146, PacketType::Remove),
        (147, PacketType::Group),
        (148, PacketType::Token),
        (149, PacketType::Rpc),
        (150, PacketType::Position),
        (152, PacketType::Console),
        (153, PacketType::Effect),
        (155, PacketType::Tick),
        (159, PacketType::Token),
        (160, PacketType::Token),
        (161, PacketType::Voice),
        (163, PacketType::Flags),
        (165, PacketType::Convar),
        (168, PacketType::Sync),
    ];
    for (raw, kind) in expected {
        assert_eq!(PacketType::try_from(raw), Ok(kind), "raw {raw}");
    }
}

#[test]
fn rpc_target_zero_fails_at_decode() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let mut body = 0_u64.to_le_bytes().to_vec();
    body.extend_from_slice(&METHOD_UPDATE_ITEM_CONTAINER.to_le_bytes());
    // Minimal valid UpdateItemContainer primary: update_type 1 plus one container.
    let container = [scalar(1, 100), scalar(2, 24)].concat();
    let rpc_fields = [scalar(1, 1), msg(2, &container)].concat();
    body.extend_from_slice(&rpc_fields);
    decode_err(&mut decoder, &body, 149, "invalid network ID");
}

#[test]
fn inventory_rpc_type_one_emits_stat() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let owned = owned_item(2901, item_id(-144_513_264), 0, 1, "crafted", 2, "Bob");
    let belt = container_bytes(2261, 6, &[owned]);
    let payload = [scalar(1, 1), msg(2, &belt)].concat();
    let body = rpc_body(2259, METHOD_UPDATE_ITEM_CONTAINER, &payload);
    let obs = decode_one(&mut decoder, &body, 149);
    assert_eq!(obs.len(), 2, "primary plus stat, got {obs:?}");
    match &obs[0].body {
        ObservationBody::Entity(update) => {
            assert_eq!(update.network.get(), 2259);
            assert!(update.inventory_update.is_some());
        }
        other => panic!("expected entity primary, got {other:?}"),
    }
    assert!(
        matches!(obs[1].body, ObservationBody::Stat(_)),
        "the primary is followed by the ownership stat"
    );
}

#[test]
fn update_item_is_stat_only() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let owned = owned_item(3370, item_id(-1_211_166_256), 0, 64, "crafted", 2, "Bob");
    let payload = msg(1, &owned);
    let body = rpc_body(3371, METHOD_UPDATE_ITEM, &payload);
    let obs = decode_one(&mut decoder, &body, 149);
    assert_eq!(obs.len(), 1);
    assert!(matches!(obs[0].body, ObservationBody::Stat(_)));
}

#[test]
fn update_item_rejects_a_repeated_item_message() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let owned = owned_item(3370, item_id(-1_211_166_256), 0, 64, "crafted", 2, "Bob");
    let payload = [msg(1, &owned), msg(1, &owned)].concat();
    let body = rpc_body(3371, METHOD_UPDATE_ITEM, &payload);
    decode_err(
        &mut decoder,
        &body,
        149,
        "duplicate supported singular field 1",
    );
}

#[test]
fn inventory_rpc_rejects_duplicate_container_uids() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let belt = container_bytes(10, 6, &[]);
    let payload = [scalar(1, 1), msg(2, &belt), msg(2, &belt)].concat();
    let body = rpc_body(2259, METHOD_UPDATE_ITEM_CONTAINER, &payload);
    decode_err(
        &mut decoder,
        &body,
        149,
        "duplicate container UID in inventory RPC",
    );
}

#[test]
fn unknown_rpc_methods_are_bounded() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    for method in 0..MAX_DIAGNOSTIC_FIELDS + 20 {
        let method = u32::try_from(method).expect("method fits");
        let body = rpc_body(1, method, b"opaque");
        let obs = decode_one(&mut decoder, &body, 149);
        assert_eq!(obs.len(), 0);
    }
    let coverage = decoder.coverage();
    let retained = coverage
        .unsupported_fields
        .iter()
        .filter(|name| name.starts_with("RPCMessage.method"))
        .count();
    assert_eq!(retained, MAX_DIAGNOSTIC_FIELDS);
    assert!(
        coverage
            .warnings
            .iter()
            .any(|warning| warning.contains("further names are not retained"))
    );
    decode_err(
        &mut decoder,
        b"short",
        149,
        "RPCMessage requires uint64 target and uint32 method ID",
    );
}

#[test]
fn inventory_rpc_type_two_is_ignored() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let belt = container_bytes(10, 6, &[item_bytes(1, 2, 0, 1)]);
    let payload = [scalar(1, 2), msg(2, &belt), msg(2, &belt)].concat();
    let body = rpc_body(2259, METHOD_UPDATE_ITEM_CONTAINER, &payload);
    let obs = decode_one(&mut decoder, &body, 149);
    assert_eq!(obs.len(), 0);
    assert!(
        decoder
            .coverage()
            .unsupported_fields
            .iter()
            .any(|n| n.contains("inventoryUpdateType")),
        "type-two ignore stays labelled"
    );
}
