use super::*;
use crate::terrain::test_helpers::blob;
use crate::wire::encode_varint;

/// `v3_arctic_forest/pine_a_snow` and `v3_temp_field/pine_b`.
const ARCTIC_PINE: u32 = 1_517_797_888;
const FIELD_PINE: u32 = 776_081_273;

fn varint_field(field: u64, value: u64) -> Vec<u8> {
    [encode_varint(field * 8), encode_varint(value)].concat()
}

fn collector() -> Collector {
    Collector::new(2000).expect("catalog")
}

/// Half-precision bits of 441, 8.5, and -2.
const HALVES: [u16; 3] = [0x5ee4, 0x4840, 0xc000];

#[test]
fn half_precision_values_decode() {
    for (bits, value) in [
        (0x0000, 0.0),
        (0x3c00, 1.0),
        (0xc000, -2.0),
        (0x4840, 8.5),
        (0x5ee4, 441.0),
        (0x7bff, 65504.0),
    ] {
        assert_eq!(
            half_to_f32(bits).to_bits(),
            f32::to_bits(value),
            "{bits:#x}"
        );
    }
    assert!(half_to_f32(0x0001) > 0.0);
}

#[test]
fn both_tree_list_forms_give_the_same_points() {
    let mut old = collector();
    let axes: Vec<u8> = (1..)
        .zip(HALVES)
        .flat_map(|(field, bits)| varint_field(field, u64::from(bits)))
        .collect();
    let body: Vec<u8> = [(70_u64, ARCTIC_PINE), (75, FIELD_PINE)]
        .iter()
        .flat_map(|(id, prefab)| {
            blob(
                1,
                &[
                    varint_field(1, *id),
                    varint_field(2, u64::from(*prefab)),
                    blob(3, &axes),
                ]
                .concat(),
            )
        })
        .collect();
    old.tree_list(&body).expect("old form");

    let mut new = collector();
    let packed: Vec<u8> = HALVES
        .iter()
        .chain(&HALVES)
        .flat_map(|bits| bits.to_le_bytes())
        .collect();
    let body = [
        varint_field(1, u64::from(ARCTIC_PINE)),
        varint_field(1, u64::from(FIELD_PINE)),
        varint_field(2, 70),
        varint_field(2, 5),
        varint_field(3, 0),
        varint_field(3, 1),
        blob(4, &packed),
    ]
    .concat();
    new.tree_list(&body).expect("new form");

    assert_eq!(old.points, new.points);
    let pine = old.points[&70];
    assert_eq!(
        [pine.x, pine.height, pine.z].map(f32::to_bits),
        [441.0_f32, 8.5, -2.0].map(f32::to_bits)
    );
    assert_eq!((pine.biome, pine.forest), (Some(Biome::Arctic), true));
    let field = old.points[&75];
    assert_eq!((field.biome, field.forest), (Some(Biome::Temperate), false));
}

/// One entity packet body without the prefix word.
fn entity(id: u64, prefab: u32, position: [f32; 3], parent: bool) -> Vec<u8> {
    let axes: Vec<u8> = (1_u8..)
        .zip(position)
        .flat_map(|(field, value)| [vec![field * 8 + 5], value.to_le_bytes().to_vec()].concat())
        .collect();
    let mut out = [
        blob(
            1,
            &[varint_field(1, id), varint_field(3, u64::from(prefab))].concat(),
        ),
        blob(2, &blob(1, &axes)),
    ]
    .concat();
    if parent {
        out.extend(blob(10, &varint_field(1, 5)));
    }
    out.push(0);
    out
}

#[test]
fn entities_refine_trees_and_foundations_sit_above_the_ground() {
    let foundation = ground_kinds()
        .expect("catalog")
        .into_iter()
        .find(|(_, kind)| kind.source == Source::Foundation)
        .expect("a foundation prefab")
        .0;
    let mut collector = collector();
    collector.add_tree(&Placed {
        network_id: 9,
        prefab_id: FIELD_PINE,
        position: [100.0, 5.0, 100.0],
    });
    for body in [
        entity(9, FIELD_PINE, [100.4, 5.01, 99.7], false),
        entity(10, foundation, [20.0, 11.15, 30.0], false),
        entity(11, FIELD_PINE, [1.0, 1.0, 1.0], true),
        entity(12, 1, [1.0, 1.0, 1.0], false),
        entity(13, FIELD_PINE, [7000.0, 1.0, 1.0], false),
    ] {
        collector.entity(&body).expect("entity");
    }
    collector.add_tree(&Placed {
        network_id: 9,
        prefab_id: FIELD_PINE,
        position: [100.0, 5.0, 100.0],
    });
    assert_eq!(
        collector.points[&9].x.to_bits(),
        100.4_f32.to_bits(),
        "the exact position stays"
    );
    assert!((collector.points[&10].height - 10.0).abs() < 1e-3);
    assert_eq!(
        collector.points.len(),
        2,
        "parented, unknown, and outside objects are left out"
    );
}

#[test]
fn folders_name_the_biome() {
    let kind = |folder: &str| classify(&format!("{}{folder}/x.prefab", GROUND_FOLDERS[0]));
    let biome = |folder: &str| kind(folder).and_then(|kind| kind.biome);
    assert_eq!(biome("v3_arid_forest"), Some(Biome::Arid));
    assert_eq!(biome("ores_snow"), Some(Biome::Arctic));
    assert_eq!(biome("v3_tundra_field"), Some(Biome::Tundra));
    assert_eq!(biome("v3_jungle_forest"), Some(Biome::Jungle));
    assert_eq!(biome("ores"), None);
    assert!(kind("ores").is_some_and(|kind| kind.source == Source::Object));
    assert!(kind("crystals").is_none(), "crystals grow in caves");
    assert!(classify("assets/prefabs/player/player.prefab").is_none());
}

#[test]
fn the_catalog_has_every_named_prefab() {
    let file: PrefabPaths = serde_json::from_str(PREFABS_JSON).expect("catalog");
    let known = |start: &str| {
        file.prefabs
            .values()
            .any(|prefab| prefab.path.starts_with(start))
    };
    for start in RESTING
        .iter()
        .map(|(start, _)| *start)
        .chain(FOUNDATIONS)
        .chain([MARKER])
    {
        assert!(known(start), "{start}");
    }
    let player = &file.prefabs[&PLAYER_PREFAB.to_string()];
    assert_eq!(player.path, "assets/prefabs/player/player.prefab");
}

#[test]
fn resting_objects_lose_their_height_above_the_ground() {
    let shelter =
        classify("assets/prefabs/building/legacy.shelter.wood/legacy.shelter.wood.deployed.prefab")
            .expect("resting object");
    assert_eq!(shelter.source, Source::Resting);
    assert!((shelter.raised + 0.2).abs() < 1e-6);
    assert!(shelter.source.can_be_raised() && !Source::Object.can_be_raised());
}
