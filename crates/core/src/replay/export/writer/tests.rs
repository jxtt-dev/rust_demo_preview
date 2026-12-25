use std::path::Path;

use super::assets::RequiredAsset;
use super::*;
use crate::contract::{Event, F32};
use crate::limits::{MAX_MANIFEST_BYTES, MAX_RECORD_BYTES};
use crate::replay::export::test_helpers::{
    ExportInputs, export_events, export_events_with_decor, fixture_events, synthetic_terrain,
    temp_output,
};
use crate::test_fixtures::test_header;

fn export(header: &Header, output: &Path, events: Vec<Event>) -> Result<Manifest, ReplayError> {
    export_events(ExportInputs {
        events,
        header,
        output,
        input_bytes: 0,
        terrain: None,
    })
}

fn spawn_event(seq: u64, t_ms: u64, entity: &str, steam: &str) -> Event {
    let text = serde_json::json!({
        "tMs": t_ms, "seq": seq, "kind": "entity.spawn", "entity": entity,
        "components": {
            "network": {"prefabId": 42, "group": 0},
            "player": {"steamId": steam, "name": "Rec"},
            "inventory": {
                "main": {"uid": "9007199254741001", "slots": 24, "items": []},
                "belt": null, "wear": null
            }
        }
    });
    serde_json::from_value(text).expect("spawn decodes")
}

fn remove_event(seq: u64, t_ms: u64, entity: &str) -> Event {
    let text = serde_json::json!({
        "tMs": t_ms, "seq": seq, "kind": "entity.remove", "entity": entity,
        "rawMode": 0, "reason": "unknown"
    });
    serde_json::from_value(text).expect("remove decodes")
}

#[test]
fn an_event_past_the_header_duration_reports_an_error() {
    let header = test_header(1000, None);
    let (_dir, output) = temp_output();
    let late = spawn_event(0, 1001, "1:0", "9007199254740995");
    let error = export(&header, &output, vec![late]).expect_err("the duration rule fails");
    let text = error.to_string();
    assert!(
        text.contains("duration") || text.contains("tMs"),
        "the error names the duration rule: {text}"
    );
}

#[test]
fn fixture_round_trip_exports_every_event() {
    let events = fixture_events();
    let header = test_header(31_000, Some(9_007_199_254_740_995));
    let (_dir, output) = temp_output();
    let manifest = export(&header, &output, events.clone()).expect("export works");
    let archive = crate::replay::archive::ReplayArchive::open(&output).expect("archive opens");
    archive.validate().expect("archive validates");
    assert_eq!(
        manifest.aux.players.records, 3,
        "every cataloged player is counted"
    );
    assert_eq!(archive.events(-1, None).expect("events"), events);
    let inspected = archive.inspect().expect("inspect validates");
    assert_eq!(inspected.events.len(), manifest.events.len());
}

#[test]
fn fixture_snapshot_keeps_late_identity_and_absent_components() {
    let header = test_header(31_000, Some(9_007_199_254_740_995));
    let (_dir, output) = temp_output();
    export(&header, &output, fixture_events()).expect("export works");
    let archive = crate::replay::archive::ReplayArchive::open(&output).expect("archive opens");
    let first = archive.snapshot(0).expect("snapshot at zero");
    assert_eq!(first.after_seq(), 0);
    let at_end = archive.snapshot(31_000).expect("snapshot at end");
    assert_eq!(at_end.after_seq(), 12);
    let value = serde_json::to_value(&at_end).expect("snapshot serializes");
    let entity = value["entities"]
        .as_array()
        .expect("entities")
        .iter()
        .find(|row| row["entity"] == "9007199254741011:0")
        .expect("late entity");
    assert_eq!(
        entity["components"]["transform"]["position"],
        serde_json::json!([1.0, null, 3.0])
    );
    assert_eq!(
        entity["components"]["player"]["steamId"],
        serde_json::json!("9007199254741009")
    );
    assert_eq!(
        entity["components"]["baseVehicle"]["mountPoints"][0]["index"],
        serde_json::Value::Null
    );
}

#[test]
fn fixture_catalogs_the_late_identity() {
    let header = test_header(31_000, Some(9_007_199_254_740_995));
    let (_dir, output) = temp_output();
    export(&header, &output, fixture_events()).expect("export works");
    let archive = crate::replay::archive::ReplayArchive::open(&output).expect("archive opens");
    let late = archive
        .players()
        .expect("players")
        .into_iter()
        .find(|entry| entry.steam_id.0 == 9_007_199_254_741_009)
        .expect("late identity is cataloged");
    assert_eq!(late.observations.len(), 1);
    assert_eq!(late.observations[0].name.0.as_deref(), Some("Late Id"));
}

#[test]
fn export_without_terrain_warns_and_has_no_terrain() {
    let header = test_header(31_000, Some(9_007_199_254_740_995));
    let (_dir, output) = temp_output();
    let finite = F32::new(1.5).expect("test float is finite");
    let placements = vec![DecorPlacement {
        prefab_id: 84_019_840,
        position: [finite; 3],
        rotation: [F32::ZERO; 3],
        scale: [finite; 3],
    }];
    let manifest = export_events_with_decor(
        ExportInputs {
            events: fixture_events(),
            header: &header,
            output: &output,
            input_bytes: 0,
            terrain: None,
        },
        &placements,
    )
    .expect("export works");
    assert!(
        manifest
            .coverage
            .warnings
            .iter()
            .any(|warning| warning.contains("Terrain is absent")),
        "terrain-absent warning present"
    );
    assert!(manifest.terrain.0.is_none());
    assert!(
        manifest.decor.is_empty(),
        "decor needs terrain and is dropped without it"
    );
}

#[test]
fn recorder_falls_back_to_inventory_evidence() {
    let (_dir, output) = temp_output();
    let events = vec![spawn_event(0, 0, "1:0", "9007199254740996")];
    let header = test_header(1000, Some(9_007_199_254_740_995));
    let header = Header {
        local_client_id: None,
        ..header
    };
    let manifest = export(&header, &output, events).expect("export works");
    assert_eq!(
        manifest.demo.recorder_id.0.map(|v| v.0),
        Some(9_007_199_254_740_996)
    );
    assert!(
        manifest
            .coverage
            .warnings
            .iter()
            .all(|warning| !warning.contains("recorder ID")),
        "no disagreement warning without a header recorder"
    );
}

#[test]
fn header_recorder_wins_over_inventory_evidence() {
    let (_dir, output) = temp_output();
    let header = test_header(1000, Some(9_007_199_254_740_995));
    let header_steam = header.local_client_id.expect("header recorder");
    let events = vec![
        spawn_event(0, 0, "1:0", "9007199254740996"),
        spawn_event(1, 0, "2:0", "9007199254740997"),
    ];
    let manifest = export(&header, &output, events).expect("export works");
    assert_eq!(manifest.demo.recorder_id.0.map(|v| v.0), Some(header_steam));
    assert!(
        manifest
            .coverage
            .warnings
            .iter()
            .any(|warning| warning.contains("inventory-derived recorder ID")),
        "the disagreement is a coverage warning"
    );
    let archive = crate::replay::archive::ReplayArchive::open(&output).expect("archive opens");
    archive
        .validate()
        .expect("a header recorder plus inventory evidence validates");
}

#[test]
fn repeated_writes_give_identical_bytes() {
    // Seventeen sealed timeline shards cross the 16-shard compression batch, so
    // the compressed path/bytes pairing at that boundary is compared too.
    let header = test_header(540_000, Some(9_007_199_254_740_995));
    let mut events: Vec<Event> = (1..=2_000)
        .map(|network| spawn_event(network - 1, 0, &format!("{network}:0"), "9007199254740995"))
        .collect();
    let mut seq = 2_000;
    for step in 1..=17_u64 {
        events.push(spawn_event(
            seq,
            30_000 * step + 1,
            &format!("{}:0", 2_000 + step),
            "9007199254740995",
        ));
        seq += 1;
    }
    events.push(
        serde_json::from_value(serde_json::json!({
            "tMs": 539_000, "seq": seq, "kind": "entity.patch", "entity": "1:0",
            "set": {"player": {"steamId": "9007199254740995", "name": "Renamed"}},
            "clear": []
        }))
        .expect("patch decodes"),
    );
    let (_first_dir, first) = temp_output();
    let (_second_dir, second) = temp_output();
    export(&header, &first, events.clone()).expect("first export works");
    export(&header, &second, events).expect("second export works");
    let first_bytes = std::fs::read(&first).expect("first reads");
    let second_bytes = std::fs::read(&second).expect("second reads");
    assert_eq!(first_bytes, second_bytes);
}

#[test]
fn required_assets_record_the_spawn_combination() {
    let spawn: Event = serde_json::from_value(serde_json::json!({
        "tMs": 0, "seq": 0, "kind": "entity.spawn", "entity": "1:0",
        "components": {
            "network": {"prefabId": 42, "group": 0},
            "building": {"modelId": "7", "grade": 2, "beingDemolished": null},
            "skin": {"id": "9"}
        }
    }))
    .expect("spawn decodes");
    let header = test_header(1000, Some(9_007_199_254_740_995));
    let (_dir, output) = temp_output();
    let manifest = export(&header, &output, vec![spawn]).expect("export works");
    assert_eq!(
        manifest.required_assets,
        vec![crate::contract::RequiredAsset {
            prefab_id: 42,
            grade: crate::contract::Req(Some(2)),
            skin_id: crate::contract::Req(Some(crate::contract::U64Str(9))),
            model_id: crate::contract::Req(Some(crate::contract::U64Str(7))),
        }]
    );
}

#[test]
fn terrain_decor_reaches_the_manifest() {
    let header = test_header(60_000, Some(9_007_199_254_740_995));
    let terrain = synthetic_terrain();
    let finite = F32::new(1.5).expect("test float is finite");
    let placements = vec![DecorPlacement {
        prefab_id: 84_019_840,
        position: [finite; 3],
        rotation: [F32::ZERO; 3],
        scale: [finite; 3],
    }];
    let (_dir, output) = temp_output();
    let manifest = export_events_with_decor(
        ExportInputs {
            events: Vec::new(),
            header: &header,
            output: &output,
            input_bytes: 0,
            terrain: Some(&terrain),
        },
        &placements,
    )
    .expect("decor export works");
    assert_eq!(manifest.decor, placements);
    let archive = crate::replay::archive::ReplayArchive::open(&output).expect("archive opens");
    archive.validate().expect("archive validates");
}

#[test]
fn boundary_manifest_drops_decor_until_it_fits_and_validates() {
    let header = test_header(1000, None);
    let (_dir, output) = temp_output();
    let terrain = TerrainBlobs::from_terrain(&synthetic_terrain()).expect("terrain encodes");
    let extreme = F32::new(f32::MIN).expect("test float is finite");
    let decor: Vec<DecorPlacement> = (0..20_000)
        .map(|_| DecorPlacement {
            prefab_id: u32::MAX,
            position: [extreme; 3],
            rotation: [extreme; 3],
            scale: [extreme; 3],
        })
        .collect();
    let mut writer = ArchiveWriter::new();
    let manifest = writer
        .apply(WriterMessage::Finish(Box::new(FinishRequest {
            players: Vec::new(),
            recorder: None,
            assets: boundary_assets(25_000),
            coverage: Coverage {
                packets: Vec::new(),
                unknown_prefab_ids: Vec::new(),
                unsupported_fields: Vec::new(),
                gaps: Vec::new(),
                warnings: vec!["synthetic manifest boundary".to_owned()],
            },
            terrain: Some(terrain),
            decor: decor.clone(),
            header,
            input_bytes: 0,
            output: output.clone(),
        })))
        .expect("finish works")
        .expect("finish returns a manifest");
    assert!(
        manifest.decor.len() < decor.len(),
        "decor is dropped to fit the manifest"
    );
    assert!(
        manifest
            .coverage
            .warnings
            .iter()
            .any(|warning| warning.contains("decor placement(s) dropped to keep")),
        "one coverage warning states the dropped decor"
    );
    let bytes = serde_json::to_vec(&manifest).expect("manifest encodes");
    assert!(bytes.len() <= MAX_MANIFEST_BYTES);
    let archive = crate::replay::archive::ReplayArchive::open(&output).expect("archive opens");
    archive.validate().expect("archive validates");
}

/// A set of distinct worst-case asset combinations, capped by the byte budget.
fn boundary_assets(count: u32) -> RequiredAssets {
    let mut assets = RequiredAssets::default();
    for index in 0..count {
        assets.insert(RequiredAsset {
            prefab_id: index,
            grade: Some(i32::MAX),
            skin_id: Some(u64::MAX),
            model_id: Some(u64::MAX),
        });
    }
    assets
}

#[test]
fn required_assets_stop_at_the_byte_budget_with_one_warning() {
    let header = test_header(1000, None);
    let (_dir, output) = temp_output();
    let total = 60_000_u32;
    let mut writer = ArchiveWriter::new();
    let manifest = writer
        .apply(WriterMessage::Finish(Box::new(FinishRequest {
            players: Vec::new(),
            recorder: None,
            assets: boundary_assets(total),
            coverage: Coverage {
                packets: Vec::new(),
                unknown_prefab_ids: Vec::new(),
                unsupported_fields: Vec::new(),
                gaps: Vec::new(),
                warnings: vec!["synthetic manifest boundary".to_owned()],
            },
            terrain: None,
            decor: Vec::new(),
            header,
            input_bytes: 0,
            output: output.clone(),
        })))
        .expect("finish works")
        .expect("finish returns a manifest");
    let kept = manifest.required_assets.len();
    assert!(kept > 0, "some assets fit the budget");
    assert!(kept < total as usize, "the budget stops the list");
    assert!(
        manifest.coverage.warnings.iter().any(|warning| warning
            == &format!(
                "{} required asset combination(s) dropped at the manifest byte budget.",
                total as usize - kept
            )),
        "one coverage warning states the dropped count"
    );
    let bytes = serde_json::to_vec(&manifest).expect("manifest encodes");
    assert!(bytes.len() <= MAX_MANIFEST_BYTES);
    let archive = crate::replay::archive::ReplayArchive::open(&output).expect("archive opens");
    archive.validate().expect("archive validates");
}

#[test]
fn boundary_record_near_the_limit_validates() {
    let record = huge_spawn_record();
    assert!(
        record.len() <= MAX_RECORD_BYTES,
        "the record stays inside the limit"
    );
    assert!(
        record.len() > MAX_RECORD_BYTES - 512 * 1024,
        "the record is near the limit"
    );
    let event: Event = serde_json::from_str(&record).expect("boundary event decodes");
    let header = test_header(1000, None);
    let (_dir, output) = temp_output();
    export(&header, &output, vec![event]).expect("boundary export works");
    let archive = crate::replay::archive::ReplayArchive::open(&output).expect("archive opens");
    archive.validate().expect("the boundary record validates");
    assert_eq!(archive.inspect().expect("inspect works").events.len(), 1);
}

/// One spawn record just below [`MAX_RECORD_BYTES`], with two item containers.
fn huge_spawn_record() -> String {
    fn item(uid: u64) -> String {
        format!(
            r#"{{"uid":"{uid}","itemId":1,"slot":null,"amount":1,"skinId":null,"shortname":null,"displayName":null}}"#
        )
    }
    let mut main = String::new();
    for uid in 1..=100_000_u64 {
        if uid > 1 {
            main.push(',');
        }
        main.push_str(&item(uid));
    }
    let mut belt = String::new();
    let mut uid = 100_001_u64;
    let target = MAX_RECORD_BYTES - 256 * 1024;
    while main.len() + belt.len() < target {
        if !belt.is_empty() {
            belt.push(',');
        }
        belt.push_str(&item(uid));
        uid += 1;
    }
    format!(
        r#"{{"tMs":0,"seq":0,"kind":"entity.spawn","entity":"1:0","components":{{"network":{{"prefabId":42,"group":0}},"inventory":{{"main":{{"uid":"1","slots":null,"items":[{main}]}},"belt":{{"uid":"2","slots":null,"items":[{belt}]}},"wear":null}}}}}}"#
    )
}

#[test]
fn one_patch_that_kills_and_disconnects_exports_two_activity_rows() {
    let spawn: Event = serde_json::from_value(serde_json::json!({
        "tMs": 0, "seq": 0, "kind": "entity.spawn", "entity": "1:0",
        "components": {
            "network": {"prefabId": 42, "group": 0},
            "player": {"steamId": "9007199254740995", "name": "A"},
            "affiliation": {"clanId": "-7", "teamId": null},
            "flags": {"entity": 0, "player": 256},
            "combat": {"state": 0, "health": 100, "maxHealth": 100, "maxHealthOverride": null}
        }
    }))
    .expect("spawn decodes");
    let both: Event = serde_json::from_value(serde_json::json!({
        "tMs": 10, "seq": 1, "kind": "entity.patch", "entity": "1:0",
        "set": {
            "combat": {"state": 1, "health": 0, "maxHealth": 100, "maxHealthOverride": null},
            "flags": {"entity": 0, "player": 0}
        },
        "clear": []
    }))
    .expect("patch decodes");
    let header = test_header(1000, Some(9_007_199_254_740_995));
    let (_dir, output) = temp_output();
    export(&header, &output, vec![spawn, both]).expect("export works");
    let archive = crate::replay::archive::ReplayArchive::open(&output).expect("archive opens");
    archive.validate().expect("archive validates");
    let rows = archive.activity(None).expect("activity reads");
    assert_eq!(rows.len(), 2, "death and disconnect both exported");
    assert_eq!(rows[0].kind, crate::contract::ActivityKind::Died);
    assert_eq!(rows[0].seq, 0);
    assert_eq!(rows[1].kind, crate::contract::ActivityKind::Disconnected);
    assert_eq!(rows[1].seq, 1);
    assert_eq!(
        rows[1].steam_id.0,
        Some(crate::contract::SteamId(9_007_199_254_740_995))
    );
}

#[test]
fn a_combat_clear_between_two_death_patches_exports_and_validates() {
    let spawn: Event = serde_json::from_value(serde_json::json!({
        "tMs": 0, "seq": 0, "kind": "entity.spawn", "entity": "1:0",
        "components": {
            "network": {"prefabId": 42, "group": 0},
            "player": {"steamId": "9007199254740995", "name": "A"},
            "flags": {"entity": 0, "player": 256},
            "combat": {"state": 0, "health": 100, "maxHealth": 100, "maxHealthOverride": null}
        }
    }))
    .expect("spawn decodes");
    let death: Event = serde_json::from_value(serde_json::json!({
        "tMs": 10, "seq": 1, "kind": "entity.patch", "entity": "1:0",
        "set": {"combat": {"state": 1, "health": 0, "maxHealth": 100, "maxHealthOverride": null}},
        "clear": []
    }))
    .expect("death patch decodes");
    let clear: Event = serde_json::from_value(serde_json::json!({
        "tMs": 20, "seq": 2, "kind": "entity.patch", "entity": "1:0",
        "set": {}, "clear": ["combat"]
    }))
    .expect("combat clear decodes");
    let second_death: Event = serde_json::from_value(serde_json::json!({
        "tMs": 30, "seq": 3, "kind": "entity.patch", "entity": "1:0",
        "set": {"combat": {"state": 1, "health": 0, "maxHealth": 100, "maxHealthOverride": null}},
        "clear": []
    }))
    .expect("second death patch decodes");
    let header = test_header(1000, Some(9_007_199_254_740_995));
    let (_dir, output) = temp_output();
    export(&header, &output, vec![spawn, death, clear, second_death]).expect("export works");
    let archive = crate::replay::archive::ReplayArchive::open(&output).expect("archive opens");
    archive
        .validate()
        .expect("the writer and validator agree on the combat clear");
    let rows = archive.activity(None).expect("activity reads");
    assert_eq!(rows.len(), 2, "both deaths are recorded");
    assert!(
        rows.iter()
            .all(|row| row.kind == crate::contract::ActivityKind::Died)
    );
}

#[test]
fn a_respawn_after_a_checkpoint_restores_for_a_snapshot() {
    let header = test_header(60_000, Some(9_007_199_254_740_995));
    let (_dir, output) = temp_output();
    let events = vec![
        spawn_event(0, 0, "1:0", "9007199254740995"),
        remove_event(1, 1_000, "1:0"),
        spawn_event(2, 31_000, "1:1", "9007199254740995"),
    ];
    let manifest = export(&header, &output, events).expect("export works");
    let checkpoint = &manifest.checkpoints[1];
    assert_eq!(checkpoint.t_ms, 30_000);
    assert_eq!(checkpoint.entities, 0, "the first lifetime left before it");
    let archive = crate::replay::archive::ReplayArchive::open(&output).expect("archive opens");
    archive.validate().expect("archive validates");
    let snapshot = archive
        .snapshot(32_000)
        .expect("snapshot after a respawn across a checkpoint");
    let value = serde_json::to_value(&snapshot).expect("snapshot serializes");
    let entities = value["entities"].as_array().expect("entities");
    assert_eq!(entities.len(), 1);
    assert_eq!(entities[0]["entity"], "1:1");
}

#[test]
fn checkpoint_holds_every_visible_entity() {
    let header = test_header(31_000, Some(9_007_199_254_740_995));
    let (_dir, output) = temp_output();
    let events = vec![
        spawn_event(0, 0, "1:0", "9007199254740995"),
        spawn_event(1, 0, "2:0", "9007199254740996"),
        spawn_event(2, 30_001, "3:0", "9007199254740997"),
    ];
    let manifest = export(&header, &output, events).expect("export works");
    assert_eq!(manifest.checkpoints.len(), 2, "root plus one checkpoint");
    let checkpoint = &manifest.checkpoints[1];
    assert_eq!(checkpoint.t_ms, 30_000);
    assert_eq!(
        checkpoint.after_seq, 1,
        "the checkpoint runs before the patch"
    );
    assert_eq!(checkpoint.entities, 2);
    let records: u64 = checkpoint.entries.iter().map(|entry| entry.records).sum();
    assert_eq!(records, 2, "every entity has a record");
    let archive = crate::replay::archive::ReplayArchive::open(&output).expect("archive opens");
    let snapshot = archive
        .snapshot(30_000)
        .expect("snapshot at the checkpoint");
    let value = serde_json::to_value(&snapshot).expect("snapshot serializes");
    assert_eq!(
        value["entities"].as_array().map(Vec::len),
        Some(2),
        "the checkpoint holds both earlier entities"
    );
}

#[test]
fn header_level_name_is_kept_verbatim() {
    let header = Header {
        level: Some("maps/custom:1".to_owned()),
        ..test_header(1000, Some(9_007_199_254_740_995))
    };
    let (_dir, output) = temp_output();
    let manifest = export(&header, &output, Vec::new()).expect("export works");
    assert_eq!(
        manifest.map.name,
        crate::contract::Req(Some("maps/custom:1".to_owned())),
        "a level name is text, not a path"
    );
}

#[test]
fn terrain_entries_use_deflate_and_a_stored_png() {
    let header = test_header(60_000, Some(9_007_199_254_740_995));
    let terrain = synthetic_terrain();
    let (_dir, output) = temp_output();
    let manifest = export_events(ExportInputs {
        events: Vec::new(),
        header: &header,
        output: &output,
        input_bytes: 0,
        terrain: Some(&terrain),
    })
    .expect("terrain export works");
    let index = manifest.terrain.0.as_ref().expect("terrain index present");
    assert_eq!(index.metadata.path, "terrain/metadata.json");
    assert_eq!(
        index.metadata.bytes,
        u64::try_from(
            serde_json::to_vec(&terrain.metadata)
                .expect("metadata encodes")
                .len()
        )
        .expect("metadata length fits in u64")
    );
    assert_eq!(index.heights.bytes, terrain.heights.len() as u64);
    assert_eq!(index.surface.bytes, terrain.surface.len() as u64);
    assert!(
        manifest
            .coverage
            .warnings
            .iter()
            .any(|warning| warning == "synthetic bake warning"),
        "bake warnings reach coverage"
    );
    let file = std::fs::File::open(&output).expect("archive opens");
    let mut zip = zip::ZipArchive::new(file).expect("zip opens");
    for (name, method) in [
        ("terrain/metadata.json", zip::CompressionMethod::Deflated),
        ("terrain/heights.bin", zip::CompressionMethod::Deflated),
        ("terrain/surface.png", zip::CompressionMethod::Stored),
    ] {
        let entry = zip.by_name(name).expect("terrain entry exists");
        assert_eq!(entry.compression(), method, "method of {name}");
    }
    let mut surface = Vec::new();
    std::io::Read::read_to_end(
        &mut zip.by_name("terrain/surface.png").expect("surface"),
        &mut surface,
    )
    .expect("surface reads");
    assert_eq!(surface, terrain.surface, "the PNG bytes are stored as-is");
    drop(zip);
    let archive = crate::replay::archive::ReplayArchive::open(&output).expect("archive opens");
    archive
        .validate()
        .expect("the synthetic surface PNG passes validation");
}

#[test]
fn entries_are_written_in_path_order() {
    let header = test_header(31_000, Some(9_007_199_254_740_995));
    let (_dir, output) = temp_output();
    export(&header, &output, fixture_events()).expect("export works");
    let file = std::fs::File::open(&output).expect("archive opens");
    let mut zip = zip::ZipArchive::new(file).expect("zip opens");
    let names: Vec<String> = (0..zip.len())
        .map(|index| zip.by_index(index).expect("entry opens").name().to_owned())
        .collect();
    assert!(
        names.windows(2).all(|pair| pair[0] < pair[1]),
        "entries are written in path order: {names:?}"
    );
    assert!(names.iter().any(|name| name == "manifest.json"));
    assert!(names.iter().any(|name| name == "aux/players.json"));
}

#[test]
fn an_output_path_beyond_260_characters_is_written_without_leftovers() {
    let header = test_header(31_000, Some(9_007_199_254_740_995));
    let (dir, _output) = temp_output();
    let folder = dir.path().join("a".repeat(120)).join("b".repeat(120));
    let output = folder.join("long.rustreplay");
    assert!(output.as_os_str().len() > 260);
    for _ in 0..2 {
        export(&header, &output, fixture_events()).expect("export works, also over an old file");
    }
    let names: Vec<_> = std::fs::read_dir(&folder)
        .expect("folder")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert_eq!(names, ["long.rustreplay"]);
}
