use super::super::decoder::Decoder;
use super::super::fields::Supplied;
use super::super::observation::{Observation, ObservationBody};
use super::super::partial::PartialComponents;
use super::super::test_helpers::*;
use crate::contract::{ComponentName, F32, PositionSource, RotationSource, U64Str};
use crate::limits::MAX_STRING_BYTES;
use crate::test_fixtures::*;

fn fixed32_field(field: u32, value: f32) -> Vec<u8> {
    let mut out = encode_varint((u64::from(field) << 3) | 5);
    out.extend_from_slice(&value.to_le_bytes());
    out
}

fn fixed64_field(field: u32, value: f64) -> Vec<u8> {
    let mut out = encode_varint((u64::from(field) << 3) | 1);
    out.extend_from_slice(&value.to_le_bytes());
    out
}

fn partial_map(obs: &Observation) -> &PartialComponents {
    match &obs.body {
        ObservationBody::Entity(body) => body.components.as_ref().expect("parts"),
        other => panic!("expected entity, got {other:?}"),
    }
}

fn is_cleared(update: &Observation, name: ComponentName) -> bool {
    let ObservationBody::Entity(update) = &update.body else {
        panic!("expected entity");
    };
    update.clear.contains(&name)
}

fn io_connection(
    name: &str,
    connected: u64,
    cslot: u64,
    in_use: u64,
    points: &[[f32; 4]],
    origin: Option<[f32; 3]>,
) -> Vec<u8> {
    let mut out = [
        msg(1, name.as_bytes()),
        scalar(2, 4),
        scalar(3, connected),
        scalar(4, cslot),
        scalar(5, in_use),
    ]
    .concat();
    for point in points {
        let quad = [
            fixed32_field(1, point[0]),
            fixed32_field(2, point[1]),
            fixed32_field(3, point[2]),
            fixed32_field(4, point[3]),
        ]
        .concat();
        out.extend(msg(6, &msg(1, &quad)));
    }
    if let Some(origin) = origin {
        let triple = [
            fixed32_field(1, origin[0]),
            fixed32_field(2, origin[1]),
            fixed32_field(3, origin[2]),
        ]
        .concat();
        out.extend(msg(11, &triple));
    }
    out
}

fn horse_modifier(modifier_type: u64, value: f32) -> Vec<u8> {
    [scalar(1, modifier_type), fixed32_field(3, value)].concat()
}

#[test]
fn entity_field_numbers_fill_their_slots() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    // Every Entity field number that fills a component. The payload is empty: a
    // swapped field number changes the slot that this table expects.
    let component_fields = [
        2, 3, 5, 6, 10, 12, 16, 17, 24, 27, 29, 30, 44, 45, 48, 49, 52, 53, 61, 62, 64, 65, 70, 84,
        90, 91, 92, 96, 99, 102, 106, 119, 122, 123, 124, 125, 127, 168, 169, 181, 184, 186, 187,
        188, 207, 211, 212, 213, 214, 220,
    ];
    for (index, field) in component_fields.into_iter().enumerate() {
        let uid = 100 + index as u64;
        let body = entities(&network_bytes(uid), &msg(field, &[]));
        let obs = decode_one(&mut decoder, &body, 145);
        let parts = partial_map(&obs[0]);
        assert!(
            slot_filled(parts, field),
            "Entity field {field} fills no component slot: {parts:?}"
        );
    }
    // Field 1 supplies the UID and the network component.
    let body = entities(&network_bytes(42), &[]);
    let obs = decode_one(&mut decoder, &body, 145);
    assert!(slot_filled(partial_map(&obs[0]), 1));
}

#[test]
fn shared_submessage_fields_fill_their_slots() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    // Magazine: each field 1 to 3 maps to the matching contract field.
    let magazine = [scalar(1, 30), scalar(2, 7), scalar(3, 2)].concat();
    let body = entities(&network_bytes(1), &msg(17, &msg(1, &magazine)));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let magazine = parts
        .base_projectile
        .expect("projectile")
        .primary_magazine
        .0
        .expect("magazine");
    assert_eq!(magazine.capacity.0, Some(30));
    assert_eq!(magazine.contents.0, Some(7));
    assert_eq!(magazine.ammo_type.0, Some(2));

    // Mount point: field 1 index, field 2 mountable id.
    let mount = [scalar(1, 2), scalar(2, 99)].concat();
    let body = entities(&network_bytes(2), &msg(29, &msg(1, &mount)));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let mount = parts.base_vehicle.expect("vehicle").mount_points[0].clone();
    assert_eq!(mount.index.0, Some(2));
    assert_eq!(mount.mountable_id.0.map(|id| id.0), Some(99));

    // Modifier: fields 1 to 5 map to the matching contract field.
    let modifier = [
        scalar(1, 3),
        scalar(2, 4),
        fixed32_field(3, 1.5),
        fixed64_field(4, 2.5),
        fixed32_field(5, 3.5),
    ]
    .concat();
    let body = entities(&network_bytes(3), &msg(53, &msg(11, &msg(1, &modifier))));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let modifier = parts.horse.expect("horse").modifiers[0].clone();
    assert_eq!(modifier.modifier_type.0, Some(3));
    assert_eq!(modifier.source.0, Some(4));
    assert_eq!(modifier.value.0.map(F32::get), Some(1.5));
    assert_eq!(
        modifier
            .time_remaining
            .0
            .map(crate::contract::F64InF32Range::get),
        Some(2.5)
    );
    assert_eq!(modifier.duration.0.map(F32::get), Some(3.5));
}

#[test]
fn vehicle_fuel_fraction_field_numbers_fill_their_slots() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    // ModularCar uses field 6 for the fuel fraction.
    let body = entities(&network_bytes(1), &msg(62, &fixed32_field(6, 0.25)));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    assert_eq!(
        parts
            .modular_car
            .expect("car")
            .fuel_fraction
            .0
            .map(F32::get),
        Some(0.25)
    );
    // Snowmobile and Bike use field 9.
    let body = entities(&network_bytes(2), &msg(99, &fixed32_field(9, 0.5)));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    assert_eq!(
        parts
            .snowmobile
            .expect("snowmobile")
            .fuel_fraction
            .0
            .map(F32::get),
        Some(0.5)
    );
    let body = entities(&network_bytes(3), &msg(168, &fixed32_field(9, 0.75)));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    assert_eq!(
        parts.bike.expect("bike").fuel_fraction.0.map(F32::get),
        Some(0.75)
    );
}

/// True when the component slot that this field number owns is present.
fn slot_filled(parts: &PartialComponents, field: u32) -> bool {
    match field {
        1 => parts.network.is_some(),
        2 => parts.transform.is_some(),
        3 => parts.player.is_some(),
        5 => parts.resource.is_some(),
        6 => parts.building.is_some(),
        10 => parts.parent.is_some(),
        12 => parts.lock.is_some(),
        16 => parts.held_entity.is_some(),
        17 => parts.base_projectile.is_some(),
        24 => parts.combat.is_some(),
        27 => parts.dud_explosive.is_some(),
        29 => parts.base_vehicle.is_some(),
        30 => parts.helicopter.is_some(),
        44 => parts.motor_boat.is_some(),
        45 => parts.io.is_some(),
        48 => parts.hot_air_balloon.is_some(),
        49 => parts.sam_site.is_some(),
        52 => parts.mini_copter.is_some(),
        53 => parts.horse.is_some(),
        61 => parts.modular_vehicle.is_some(),
        62 => parts.modular_car.is_some(),
        64 => parts.vehicle_lift.is_some(),
        65 => parts.engine_storage.is_some(),
        70 => parts.vehicle_module.is_some(),
        84 => parts.train_engine.is_some(),
        90 => parts.submarine.is_some(),
        91 => parts.sleeping_bag_camper.is_some(),
        92 => parts.camper_module.is_some(),
        96 => parts.mlrs.is_some(),
        99 => parts.snowmobile.is_some(),
        102 => parts.cargo_plane.is_some(),
        106 => parts.base_train.is_some(),
        119 => parts.timed_explosive.is_some(),
        122 => parts.attack_heli.is_some(),
        123 => parts.attack_heli_turret.is_some(),
        124 => parts.attack_heli_rockets.is_some(),
        125 => parts.base_boat.is_some(),
        127 => parts.diesel_engine.is_some(),
        168 => parts.bike.is_some(),
        169 => parts.diver_propulsion_vehicle.is_some(),
        181 => parts.gun_weapon_mod.is_some(),
        184 => parts.catapult.is_some(),
        186 => parts.ballista.is_some(),
        187 => parts.ballista_gun.is_some(),
        188 => parts.battering_ram.is_some(),
        207 => parts.base_melee.is_some(),
        211 => parts.base_mountable.is_some(),
        212 => parts.small_engine.is_some(),
        213 => parts.player_boat.is_some(),
        214 => parts.steering_wheel.is_some(),
        220 => parts.mounted_weapon.is_some(),
        _ => false,
    }
}

#[test]
fn entity_stat_only_fields_emit_stats() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let cached = || container_bytes(9, 4, &[owned_item(7, 8, 0, 1, "stored", 2, "Ann")]);
    let cases = [
        (4, msg(1, &owned_item(1, 2, 0, 1, "world", 2, "Ann"))),
        (15, msg(1, &cached())),
        (22, msg(1, &msg(1, &cached()))),
        (194, ownership_bytes("dropped", 3, "Ann")),
    ];
    for (index, (field, payload)) in cases.into_iter().enumerate() {
        let uid = 200 + index as u64;
        let body = entities(&network_bytes(uid), &msg(field, &payload));
        let obs = decode_one(&mut decoder, &body, 145);
        assert!(
            obs.iter()
                .any(|item| matches!(item.body, ObservationBody::Stat(_))),
            "Entity field {field} emits no stat: {obs:?}"
        );
    }
}

#[test]
fn entity_field_eleven_is_recorded_and_skipped() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entities(&network_bytes(42), &msg(11, &[0x08, 0x01]));
    let with_eleven = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let body = entities(&network_bytes(42), &[]);
    let without_eleven = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    assert_eq!(with_eleven, without_eleven, "field 11 adds no component");
    assert!(
        decoder
            .coverage()
            .unsupported_fields
            .iter()
            .any(|name| name == "Entity.field11")
    );
}

#[test]
fn entity_empty_base_player_sets_clear_list() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entities(&network_bytes(42), &[msg(2, b""), msg(3, b"")].concat());
    let obs = decode_one(&mut decoder, &body, 145);
    assert_eq!(obs.len(), 1);
    let ObservationBody::Entity(update) = &obs[0].body else {
        panic!("expected entity");
    };
    assert_eq!(update.network.get(), 42);
    let parts = partial_map(&obs[0]);
    assert!(parts.transform.is_some(), "base supplies transform");
    assert!(
        parts.combat.is_none(),
        "absent player health builds no combat"
    );
    assert!(is_cleared(&obs[0], ComponentName::Inventory));
    assert!(is_cleared(&obs[0], ComponentName::Metabolism));
    assert!(is_cleared(&obs[0], ComponentName::ModelState));
    assert!(
        !is_cleared(&obs[0], ComponentName::Transform),
        "an entity packet does not clear the movement transform"
    );
    assert!(
        !is_cleared(&obs[0], ComponentName::Player),
        "a present BasePlayer keeps the player component"
    );
    assert!(is_cleared(&obs[0], ComponentName::Parent));
    assert!(is_cleared(&obs[0], ComponentName::BaseMountable));
}

#[test]
fn player_health_synthesizes_combat() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entities(&network_bytes(42), &msg(3, &fixed32_field(9, 10.0)));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let combat = parts.combat.expect("combat");
    assert_eq!(combat.health.value().map(F32::get), Some(10.0));
    assert_eq!(combat.max_health, None);
}

#[test]
fn player_health_sentinel_is_unknown() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entities(
        &network_bytes(42),
        &msg(3, &fixed32_field(9, f32::INFINITY)),
    );
    let obs = decode_one(&mut decoder, &body, 145);
    let parts = partial_map(&obs[0]).clone();
    let combat = parts.combat.expect("combat");
    assert_eq!(combat.health, Supplied::Null);
    let gap = decoder
        .coverage()
        .gaps
        .into_iter()
        .find(|gap| gap.kind == crate::contract::CoverageGapKind::HealthSentinel)
        .expect("health sentinel gap");
    assert!(
        gap.detail.starts_with("BasePlayer.health "),
        "the gap names the source field: {}",
        gap.detail
    );
}

#[test]
fn combat_without_health_keeps_player_health() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let player = fixed32_field(9, 10.0);
    let combat = scalar(1, 2);
    let body = entities(
        &network_bytes(42),
        &[msg(3, &player), msg(24, &combat)].concat(),
    );
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let combat = parts.combat.expect("combat");
    assert_eq!(combat.state, Some(2));
    assert_eq!(
        combat.health.value().map(F32::get),
        Some(10.0),
        "player health fills an omitted BaseCombat health"
    );
}

#[test]
fn supplied_combat_health_wins_over_player_health() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let player = fixed32_field(9, 10.0);
    let combat = fixed32_field(2, 20.0);
    let body = entities(
        &network_bytes(42),
        &[msg(3, &player), msg(24, &combat)].concat(),
    );
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let combat = parts.combat.expect("combat");
    assert_eq!(combat.health.value().map(F32::get), Some(20.0));
}

#[test]
fn network_fields_stay_unknown_when_omitted() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entities(&scalar(1, 42), &[]);
    let network = partial_map(&decode_one(&mut decoder, &body, 145)[0])
        .network
        .clone()
        .expect("network");
    assert_eq!(network.prefab_id.0, None);
    assert_eq!(network.group.0, None);
}

#[test]
fn omitted_base_entity_vectors_are_zero_and_skin_stays_unknown() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entities(&network_bytes(42), &msg(2, b""));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let transform = parts.transform.expect("transform");
    let zero = Some([Some(F32::ZERO); 3]);
    assert_eq!(transform.position, zero);
    assert_eq!(transform.rotation, zero);
    assert_eq!(transform.position_source, Some(PositionSource::BaseEntity));
    assert_eq!(transform.rotation_source, Some(RotationSource::BaseEntity));
    assert!(parts.skin.is_none(), "absent skin ID builds no skin");
    assert_eq!(parts.flags.expect("flags").entity, None);
}

#[test]
fn combat_and_lock_fields_stay_unknown_when_omitted() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entities(&network_bytes(43), &msg(24, b""));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let combat = parts.combat.expect("combat");
    assert_eq!(combat.state, None);
    assert!(combat.health.is_absent());
    assert_eq!(combat.max_health, None);
    assert_eq!(combat.max_health_override, None);

    let body = entities(&network_bytes(44), &msg(12, &scalar(2, 1)));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let lock = parts.lock.expect("lock");
    assert_eq!(lock.has_code.0, Some(true));
    assert_eq!(lock.has_guest_code.0, None);
}

#[test]
fn container_and_io_fields_stay_unknown_when_omitted() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let belt = [scalar(2, 6), msg(100, &scalar(2, 1))].concat();
    let body = entities(&network_bytes(45), &msg(3, &msg(3, &msg(2, &belt))));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let belt = parts.inventory.expect("inventory").belt.expect("belt");
    assert_eq!(belt.uid.0, None);
    assert_eq!(belt.slots.0, Some(6));
    assert_eq!(belt.items[0].uid.0, None);
    assert_eq!(belt.items[0].slot.0, None);
    assert_eq!(belt.items[0].amount.0, None);
    assert_eq!(belt.items[0].item_id.0, Some(1));

    let output = msg(2, &msg(6, b""));
    let body = entities(&network_bytes(46), &msg(45, &output));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let io = parts.io.expect("io");
    assert_eq!(
        io.outputs[0].points,
        vec![None],
        "point without a vector is null"
    );
    assert_eq!(io.outputs[0].connected_id.0, None);
}

#[test]
fn absent_base_player_health_and_flags_stay_unknown() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entities(&network_bytes(42), &msg(3, b""));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    assert!(
        parts.combat.is_none(),
        "absent BasePlayer.health is unknown"
    );
    assert_eq!(parts.flags.expect("flags").player, None);
    let player = parts.player.expect("player");
    assert_eq!(player.name.0, None);
    let affiliation = parts.affiliation.expect("affiliation");
    assert_eq!(affiliation.team_id.0, None);
}

#[test]
fn omitted_components_are_not_supplied() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let first = entities(&network_bytes(1), &[msg(2, b""), msg(3, b"")].concat());
    let obs = decode_one(&mut decoder, &first, 145);
    assert!(partial_map(&obs[0]).transform.is_some());
    let second = entities(&network_bytes(1), &[]);
    let obs = decode_one(&mut decoder, &second, 145);
    let ObservationBody::Entity(update) = &obs[0].body else {
        panic!("expected entity");
    };
    let parts = update.components.as_ref().expect("parts");
    assert!(
        parts.transform.is_none(),
        "an entity packet can omit transform"
    );
    assert!(
        !update.clear.contains(&ComponentName::Transform),
        "a movement packet owns the current transform"
    );
    assert!(
        update.clear.contains(&ComponentName::BaseMountable),
        "an absent component is cleared"
    );
    assert!(
        !update.clear.contains(&ComponentName::Network),
        "the network component is required and never cleared"
    );
}

#[test]
fn base_combat_health_merges_into_shared_combat() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let base = scalar(3, 8);
    let player = [scalar(7, 260), fixed32_field(9, 10.0)].concat();
    let combat = [
        scalar(1, 2),
        fixed32_field(2, 20.0),
        fixed32_field(3, 100.0),
        fixed32_field(4, 120.0),
    ]
    .concat();
    let body = entities(
        &network_bytes(42),
        &[msg(2, &base), msg(3, &player), msg(24, &combat)].concat(),
    );
    let obs = decode_one(&mut decoder, &body, 145);
    let parts = partial_map(&obs[0]).clone();
    let flags = parts.flags.expect("flags");
    assert_eq!(flags.entity, Some(8));
    assert_eq!(flags.player, Some(260));
    let fight = parts.combat.expect("combat");
    assert_eq!(fight.state, Some(2));
    assert_eq!(fight.health.value(), Some(F32::new(20.0).expect("finite")));
    assert_eq!(fight.max_health.map(F32::get), Some(100.0));
}

#[test]
fn inventory_duplicate_slot_fails() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let belt = container_bytes(10, 6, &[item_bytes(1, 2, 0, 1), item_bytes(2, 3, 0, 2)]);
    let player = msg(3, &msg(2, &belt));
    let body = entities(&network_bytes(42), &[msg(3, &player)].concat());
    decode_err(&mut decoder, &body, 145, "duplicate item slot 0");
}

#[test]
fn duplicate_item_uid_across_containers_fails() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let main = container_bytes(10, 6, &[item_bytes(7, 2, 0, 1)]);
    let belt = container_bytes(11, 6, &[item_bytes(7, 3, 0, 1)]);
    let inventory = [msg(1, &main), msg(2, &belt)].concat();
    let body = entities(&network_bytes(42), &msg(3, &msg(3, &inventory)));
    decode_err(&mut decoder, &body, 145, "duplicate item UID 7");
}

#[test]
fn player_name_limits_fail() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entities(&network_bytes(42), &msg(3, &msg(1, &[0xFF])));
    decode_err(&mut decoder, &body, 145, "invalid BasePlayer.name UTF-8");

    // The field length is the string length, so an oversized length needs no bytes.
    let mut oversized = vec![0x0A_u8];
    oversized.extend(encode_varint(MAX_STRING_BYTES as u64 + 1));
    let body = entities(&network_bytes(42), &msg(3, &oversized));
    decode_err(&mut decoder, &body, 145, "BasePlayer.name exceeds");
}

#[test]
fn zero_and_missing_network_uid_fail() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entities(&scalar(1, 0), &[]);
    decode_err(
        &mut decoder,
        &body,
        145,
        "explicit nonzero BaseNetworkable.uid",
    );
    let body = entities(&[], &[]);
    decode_err(&mut decoder, &body, 145, "nonzero BaseNetworkable.uid");
    let body = [0_u32.to_le_bytes().to_vec(), msg(2, b"")].concat();
    decode_err(
        &mut decoder,
        &body,
        145,
        "explicit nonzero BaseNetworkable.uid",
    );
}

#[test]
fn duplicate_singular_fields_fail() {
    // Sample: one repeated singular field 1 in five component decoders. Each
    // decoder uses the same SeenFields rule.
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let doubled = [scalar(1, 1), scalar(1, 1)].concat();
    let doubled_float = [fixed32_field(1, 1.0), fixed32_field(1, 1.0)].concat();
    let cases = [
        msg(61, &doubled),
        msg(125, &doubled_float),
        msg(181, &doubled),
        msg(186, &doubled),
        msg(212, &doubled),
    ];
    for (index, payload) in cases.into_iter().enumerate() {
        let uid = 300 + index as u64;
        let body = entities(&network_bytes(uid), &payload);
        decode_err(
            &mut decoder,
            &body,
            145,
            "duplicate supported singular field 1",
        );
    }
}

#[test]
fn duplicate_component_field_fails() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entities(&network_bytes(42), &[msg(5, b""), msg(5, b"")].concat());
    decode_err(
        &mut decoder,
        &body,
        145,
        "duplicate supported singular field 5",
    );
}

#[test]
fn wrong_wire_type_for_known_component_fails() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    // Field 5 (BaseResource) as a varint is not a component message.
    let bad = [scalar(5, 1)].concat();
    let body = entities(&network_bytes(42), &bad);
    decode_err(&mut decoder, &body, 145, "requires wire type");
    // Field 27 (DudExplosive) with a varint field 1 inside must fail.
    let bad = msg(27, &[encode_varint(1 << 3), encode_varint(3)].concat());
    let body = entities(&network_bytes(42), &bad);
    decode_err(&mut decoder, &body, 145, "requires wire type");
}

#[test]
fn item_names_resolve_from_catalog() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let known = item_bytes(2901, item_id(-1_211_166_256), 0, 103);
    let unknown = item_bytes(2902, 999_999_999, 1, 2);
    let belt = container_bytes(2261, 6, &[known, unknown]);
    let player = msg(3, &msg(2, &belt));
    let body = entities(&network_bytes(42), &[msg(3, &player)].concat());
    let obs = decode_one(&mut decoder, &body, 145);
    let parts = partial_map(&obs[0]);
    let belt = parts
        .inventory
        .as_ref()
        .expect("inventory")
        .belt
        .as_ref()
        .expect("belt");
    assert_eq!(belt.items.len(), 2);
    assert_eq!(belt.items[0].shortname.0.as_deref(), Some("ammo.rifle"));
    assert_eq!(
        belt.items[0].display_name.0.as_deref(),
        Some("5.56 Rifle Ammo")
    );
    assert_eq!(belt.items[1].shortname.0, None);
}

#[test]
fn metabolism_changed_mask_decodes_and_stays_a_gap() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let meta = [
        fixed32_field(1, 10.0),
        fixed32_field(2, 20.0),
        scalar(15, 1),
    ]
    .concat();
    let player = [msg(4, &meta)].concat();
    let body = entities(&network_bytes(42), &[msg(3, &player)].concat());
    let obs = decode_one(&mut decoder, &body, 145);
    let parts = partial_map(&obs[0]);
    let meta = parts.metabolism.as_ref().expect("metabolism");
    assert_eq!(meta.health.map(F32::get), Some(10.0));
    assert_eq!(meta.changed_mask, Some(1));
    assert!(
        decoder
            .coverage()
            .gaps
            .iter()
            .any(|gap| gap.detail.contains("changed-mask")),
        "mask semantics stay a coverage gap"
    );
}

#[test]
fn building_resource_lock_held_and_parent_values() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let building = [scalar(1, (1_u64 << 40) + 5), scalar(2, 3), scalar(3, 1)].concat();
    let lock = [scalar(2, 1), scalar(3, 0), scalar(4, 1), scalar(5, 0)].concat();
    let resource = [scalar(1, 3), fixed32_field(2, 40.0)].concat();
    let extra = [
        msg(5, &resource),
        msg(6, &building),
        msg(12, &lock),
        msg(16, &scalar(1, 2901)),
        msg(10, &[scalar(1, 99), scalar(2, 3)].concat()),
    ]
    .concat();
    let body = entities(&network_bytes(42), &extra);
    let obs = decode_one(&mut decoder, &body, 145);
    let parts = partial_map(&obs[0]).clone();
    let resource = parts.resource.expect("resource");
    assert_eq!(resource.stage.0, Some(3));
    assert_eq!(resource.health.0.map(F32::get), Some(40.0));
    let building = parts.building.expect("building");
    assert_eq!(
        building.model_id.0,
        Some(U64Str((1_u64 << 40) + 5)),
        "model ID keeps the full value"
    );
    assert_eq!(building.grade.0, Some(3));
    assert_eq!(building.being_demolished.0, Some(true));
    let lock = parts.lock.expect("lock");
    assert_eq!(lock.has_code.0, Some(true));
    assert_eq!(lock.has_guest_code.0, Some(false));
    assert_eq!(lock.has_auth.0, Some(true));
    assert_eq!(lock.has_guest_auth.0, Some(false));
    let held = parts.held_entity.expect("held entity");
    assert_eq!(held.item_uid.0.map(|id| id.0), Some(2901));
    let parent = parts.parent.expect("parent");
    assert_eq!(parent.network_id.value().map(|id| id.0), Some(99));
    assert_eq!(parent.bone.value(), Some(3));
}

#[test]
fn nonfinite_health_policy() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let combat = fixed32_field(2, f32::INFINITY);
    let body = entities(&network_bytes(42), &msg(24, &combat));
    let obs = decode_one(&mut decoder, &body, 145);
    let parts = partial_map(&obs[0]);
    assert_eq!(
        parts.combat.as_ref().expect("combat").health,
        Supplied::Null,
        "positive-infinity health is unknown"
    );
    let nan_body = entities(&network_bytes(42), &msg(24, &fixed32_field(2, f32::NAN)));
    decode_err(
        &mut decoder,
        &nan_body,
        145,
        "non-finite floating-point value",
    );
}

#[test]
fn dud_explosive_motor_boat_melee_and_mount_payloads() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let dud = fixed32_field(1, 3.5);
    let body = entities(&network_bytes(42), &msg(27, &dud));
    let obs = decode_one(&mut decoder, &body, 145);
    let parts = partial_map(&obs[0]);
    assert_eq!(
        parts
            .dud_explosive
            .as_ref()
            .expect("dud")
            .fuse_time_left
            .0
            .map(F32::get),
        Some(3.5)
    );
    let boat = [scalar(1, 77), scalar(2, 88)].concat();
    let body = entities(&network_bytes(43), &msg(44, &boat));
    let obs = decode_one(&mut decoder, &body, 145);
    let parts = partial_map(&obs[0]);
    let motor = parts.motor_boat.as_ref().expect("motor boat");
    assert_eq!(motor.storage_id.0.map(|v| v.0), Some(77));
    assert_eq!(motor.fuel_storage_id.0.map(|v| v.0), Some(88));
    let partial = scalar(1, 77);
    let body = entities(&network_bytes(44), &msg(44, &partial));
    let obs = decode_one(&mut decoder, &body, 145);
    let parts = partial_map(&obs[0]);
    let motor = parts.motor_boat.as_ref().expect("motor boat");
    assert_eq!(motor.storage_id.0.map(|v| v.0), Some(77));
    assert_eq!(
        motor.fuel_storage_id.0.map(|v| v.0),
        None,
        "absent wire field stays unknown"
    );
    let melee = [scalar(1, 1), scalar(2, 0)].concat();
    let body = entities(&network_bytes(45), &msg(207, &melee));
    let obs = decode_one(&mut decoder, &body, 145);
    let parts = partial_map(&obs[0]);
    let melee = parts.base_melee.as_ref().expect("melee");
    assert_eq!(melee.can_throw_as_projectile.0, Some(true));
    let mount = scalar(1, 77);
    let body = entities(&network_bytes(46), &msg(211, &mount));
    let obs = decode_one(&mut decoder, &body, 145);
    let parts = partial_map(&obs[0]);
    assert_eq!(
        parts
            .base_mountable
            .as_ref()
            .expect("mount")
            .mounted_id
            .0
            .map(|v| v.0),
        Some(77)
    );
}

#[test]
fn unknown_subfields_with_varint_and_fixed32_are_skipped() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    // CodeLock: unknown field 9 with a non-varint wire type and repeats, plus known field 2.
    let lock = [
        fixed32_field(9, 1.0),
        scalar(2, 1),
        scalar(9, 1),
        scalar(9, 2),
    ]
    .concat();
    let body = entities(&network_bytes(42), &[msg(12, &lock)].concat());
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    assert_eq!(parts.lock.expect("lock").has_code.0, Some(true));
    // ParentInfo: unknown field 9 with a non-varint wire type, plus known fields 1 and 2.
    let parent = [fixed32_field(9, 1.0), scalar(1, 42), scalar(2, 3)].concat();
    let body = entities(&network_bytes(43), &[msg(10, &parent)].concat());
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    assert_eq!(
        parts
            .parent
            .expect("parent")
            .network_id
            .value()
            .map(|id| id.0),
        Some(42)
    );
}

#[test]
fn nested_item_contents_stats_are_depth_first() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let nested = container_bytes(11, 4, &[owned_item(5, 6, 0, 7, "nested", 9, "Ann")]);
    let parent = [
        item_bytes(1, 2, 0, 3),
        msg(20, &ownership_bytes("outer", 1, "Bob")),
        msg(100, &nested),
    ]
    .concat();
    let belt = container_bytes(10, 6, &[parent]);
    let player = msg(3, &msg(2, &belt));
    let body = entities(&network_bytes(42), &[msg(3, &player)].concat());
    let obs = decode_one(&mut decoder, &body, 145);
    assert_eq!(obs.len(), 3);
    assert!(matches!(obs[0].body, ObservationBody::Entity(_)));
    let names: Vec<&str> = obs[1..]
        .iter()
        .map(|item| match &item.body {
            ObservationBody::Stat(stat) => stat.name.as_str(),
            other => panic!("expected stat, got {other:?}"),
        })
        .collect();
    assert_eq!(names, ["outer", "nested"]);
}

#[test]
fn io_connections_decode_lists_points_and_origin() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let input = io_connection("in", 0, 0, 0, &[], None);
    let output = io_connection(
        "out",
        3067,
        0,
        1,
        &[[1.0, 2.0, 3.0, 4.0], [5.0, 6.0, 7.0, 8.0]],
        Some([1.0, 2.0, 3.0]),
    );
    let io = [msg(1, &input), msg(2, &output)].concat();
    let body = entities(&network_bytes(42), &[msg(45, &io)].concat());
    let obs = decode_one(&mut decoder, &body, 145);
    let parts = partial_map(&obs[0]);
    let io = parts.io.as_ref().expect("io").as_ref();
    assert_eq!(io.inputs.len(), 1);
    assert_eq!(io.inputs[0].nice_name.0.as_deref(), Some("in"));
    assert_eq!(io.inputs[0].slot, 0);
    assert_eq!(io.outputs.len(), 1);
    assert_eq!(io.outputs[0].slot, 0);
    assert_eq!(io.outputs[0].connected_id.0.map(|v| v.0), Some(3067));
    assert_eq!(io.outputs[0].in_use.0, Some(true));
    assert_eq!(io.outputs[0].points.len(), 2);
    assert_eq!(
        io.outputs[0].points[0].map(|point| point.map(|value| value.map(F32::get))),
        Some([Some(1.0), Some(2.0), Some(3.0), Some(4.0)])
    );
    assert_eq!(
        io.outputs[0]
            .origin
            .0
            .map(|v| v.map(|value| value.map(F32::get))),
        Some([1.0, 2.0, 3.0].map(Some))
    );
}

#[test]
fn vector_omitted_components_are_zero() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let position = [fixed32_field(1, 1.0), fixed32_field(3, 3.0)].concat();
    let rotation = fixed32_field(2, 90.0);
    let body = entities(
        &network_bytes(42),
        &msg(2, &[msg(1, &position), msg(2, &rotation)].concat()),
    );
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let transform = parts.transform.expect("transform");
    assert_eq!(
        transform
            .position
            .expect("position")
            .map(|value| value.map(F32::get)),
        [Some(1.0), Some(0.0), Some(3.0)]
    );
    assert_eq!(
        transform
            .rotation
            .expect("rotation")
            .map(|value| value.map(F32::get)),
        [Some(0.0), Some(90.0), Some(0.0)]
    );
}

#[test]
fn player_steam_id_absent_is_null() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let body = entities(&network_bytes(42), &msg(3, b""));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    assert_eq!(parts.player.expect("player").steam_id.0, None);

    let body = entities(
        &network_bytes(43),
        &msg(3, &scalar(2, 9_007_199_254_740_995)),
    );
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    assert_eq!(
        parts.player.expect("player").steam_id.0.map(|id| id.0),
        Some(9_007_199_254_740_995)
    );
}

#[test]
fn mount_point_negative_index_is_kept_for_the_validator() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let negative = scalar(1, u64::MAX);
    let body = entities(&network_bytes(42), &msg(29, &msg(1, &negative)));
    let parts = partial_map(&decode_one(&mut decoder, &body, 145)[0]).clone();
    let vehicle = parts.base_vehicle.expect("vehicle");
    assert_eq!(
        vehicle.mount_points[0].index.0,
        Some(-1),
        "the contract validator rejects the negative index"
    );
}

#[test]
fn vehicle_repeated_fields_decode_in_order() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let weak = [
        fixed32_field(5, 5.0),
        fixed32_field(5, 2.5),
        fixed32_field(5, 4.0),
    ]
    .concat();
    let body = entities(&network_bytes(42), &msg(30, &weak));
    let obs = decode_one(&mut decoder, &body, 145);
    let parts = partial_map(&obs[0]);
    let healths: Vec<f32> = parts
        .helicopter
        .as_ref()
        .expect("helicopter")
        .weak_spot_healths
        .iter()
        .map(|value| value.get())
        .collect();
    assert_eq!(healths, [5.0, 2.5, 4.0]);
}

#[test]
fn horse_containers_decode_and_surface_ownership() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let equipment = container_bytes(15, 8, &[owned_item(19, 20, 0, 7, "stored", 21, "Bob")]);
    let storage = container_bytes(16, 18, &[item_bytes(29, 30, 0, 31)]);
    let modifiers = [
        msg(1, &horse_modifier(1, 0.5)),
        msg(1, &horse_modifier(2, 1.5)),
    ]
    .concat();
    let horse = [msg(7, &equipment), msg(8, &storage), msg(11, &modifiers)].concat();
    let body = entities(&network_bytes(42), &msg(53, &horse));
    let obs = decode_one(&mut decoder, &body, 145);
    assert_eq!(obs.len(), 2);
    let parts = partial_map(&obs[0]);
    let horse = parts.horse.as_ref().expect("horse").as_ref();
    let equip = horse.equipment_container.0.as_ref().expect("equipment");
    assert_eq!(equip.uid.0.map(|v| v.0), Some(15));
    assert_eq!(equip.items.len(), 1);
    assert_eq!(equip.items[0].item_id.0, Some(20));
    let stored = horse.storage_container.0.as_ref().expect("storage");
    assert_eq!(stored.items.len(), 1);
    assert_eq!(stored.items[0].item_id.0, Some(30));
    let kinds: Vec<i32> = horse
        .modifiers
        .iter()
        .map(|m| m.modifier_type.0.expect("type"))
        .collect();
    assert_eq!(kinds, [1, 2]);
    match &obs[1].body {
        ObservationBody::Stat(stat) => {
            assert_eq!(stat.name, "stored");
            assert_eq!(stat.subject.name.0.as_deref(), Some("Bob"));
        }
        other => panic!("expected stat, got {other:?}"),
    }
}

#[test]
fn horse_container_rejects_a_duplicate_item_slot() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let equipment = container_bytes(15, 8, &[item_bytes(19, 20, 0, 7), item_bytes(20, 21, 0, 8)]);
    let body = entities(&network_bytes(42), &msg(53, &msg(7, &equipment)));
    decode_err(
        &mut decoder,
        &body,
        145,
        "Horse.equipmentContainer: duplicate item slot 0 in supplied snapshot",
    );
}

#[test]
fn repeated_item_ownership_entries_emit_one_stat_each() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let item = [
        item_bytes(1, 2, 0, 3),
        msg(20, &ownership_bytes("crafted", 1, "Ann")),
        msg(20, &ownership_bytes("stored", 2, "Bob")),
    ]
    .concat();
    let belt = container_bytes(10, 6, &[item]);
    let player = msg(3, &msg(2, &belt));
    let body = entities(&network_bytes(42), &msg(3, &player));
    let obs = decode_one(&mut decoder, &body, 145);
    assert_eq!(obs.len(), 3, "one entity plus two ownership stats");
    let names: Vec<&str> = obs[1..]
        .iter()
        .map(|obs| match &obs.body {
            ObservationBody::Stat(stat) => stat.name.as_str(),
            other => panic!("expected stat, got {other:?}"),
        })
        .collect();
    assert_eq!(names, ["crafted", "stored"]);
}
