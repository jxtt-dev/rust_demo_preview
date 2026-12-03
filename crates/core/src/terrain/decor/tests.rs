use super::*;
use crate::contract::F32;

fn finite_f32(value: f32) -> F32 {
    F32::new(value).expect("test float is finite")
}

fn placement(prefab_id: u32) -> PrefabPlacement {
    PrefabPlacement {
        prefab_id,
        position: [finite_f32(1.0), finite_f32(2.0), finite_f32(3.0)],
        rotation: [F32::ZERO; 3],
        scale: [finite_f32(1.0); 3],
    }
}

#[test]
fn decor_selection_keeps_listed() {
    let decor_id = DECOR_PREFAB_IDS[0];
    let placements = vec![placement(decor_id), placement(12345)];
    let mut warnings = Vec::new();
    let selected = select_decor(&placements, &mut warnings);
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].prefab_id, decor_id);
    assert_eq!(warnings.len(), 0);
}

#[test]
fn decor_ids_are_sorted_for_binary_search() {
    assert!(
        DECOR_PREFAB_IDS.windows(2).all(|pair| pair[0] < pair[1]),
        "the decor ids are strictly increasing"
    );
}

#[test]
fn decor_ids_name_prefabs_in_the_pinned_catalog() {
    let catalog: serde_json::Value =
        serde_json::from_str(crate::catalog::raw_prefabs_json()).expect("embedded catalog parses");
    let prefabs = catalog["prefabs"].as_object().expect("prefab objects");
    for id in DECOR_PREFAB_IDS {
        let entry = prefabs
            .get(&id.to_string())
            .unwrap_or_else(|| panic!("decor id {id} is not in the pinned catalog"));
        let path = entry["path"].as_str().expect("prefab path");
        assert!(
            path.starts_with("assets/bundled/prefabs/autospawn/decor/"),
            "decor id {id} maps to {path}"
        );
    }
}

#[test]
fn decor_selection_stops_at_the_placement_cap() {
    let placements = vec![placement(DECOR_PREFAB_IDS[0]); MAX_DECOR_PLACEMENTS + 3];
    let mut warnings = Vec::new();
    let selected = select_decor(&placements, &mut warnings);
    assert_eq!(selected.len(), MAX_DECOR_PLACEMENTS);
    assert_eq!(
        warnings,
        vec!["3 decor placement(s) dropped at the limit of 11000.".to_owned()]
    );
}

#[test]
fn decor_placement_schema_shape() {
    let selected = select_decor(&[placement(DECOR_PREFAB_IDS[0])], &mut Vec::new());
    assert_eq!(selected.len(), 1);
    let value = serde_json::to_value(&selected[0]).expect("serializes");
    let keys: std::collections::BTreeSet<&str> = value
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        ["position", "prefabId", "rotation", "scale"]
            .into_iter()
            .collect()
    );
}
