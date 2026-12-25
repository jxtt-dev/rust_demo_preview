use super::event::sweep_event;
use super::json::{check_json_limits_with_limit, sweep_strings};
use super::*;
use crate::contract::component::sweep_str;
use crate::contract::{ContractError, Event, Manifest};
use crate::limits::{
    MAX_ACTIVE_ENTITIES, MAX_COLLECTION, MAX_DEPTH, MAX_DURATION_MS, MAX_ENTRY_BYTES,
    MAX_INPUT_BYTES, MAX_MANIFEST_BYTES, MAX_RECORD_BYTES, MAX_STRING_BYTES,
};

fn fixture_value() -> serde_json::Value {
    let text = include_str!("../../../tests/fixtures/conformance.json");
    serde_json::from_str(text).expect("fixture parses")
}

fn fixture_events() -> Vec<Event> {
    let fixture = fixture_value();
    let events = fixture.get("events").expect("fixture has events").clone();
    serde_json::from_value(events).expect("fixture events deserialize")
}

fn fixture_manifest() -> Manifest {
    let fixture = fixture_value();
    let manifest = fixture
        .get("manifest")
        .expect("fixture has manifest")
        .clone();
    serde_json::from_value(manifest).expect("fixture manifest deserializes")
}

/// Build the fixture manifest with one dotted path replaced.
fn mutate_manifest(path: &str, value: serde_json::Value) -> Manifest {
    let mut fixture = fixture_value();
    let mut current = &mut fixture["manifest"];
    let parts: Vec<&str> = path.split('.').collect();
    for part in &parts[..parts.len() - 1] {
        current = &mut current[*part];
    }
    current[parts[parts.len() - 1]] = value;
    serde_json::from_value(fixture["manifest"].clone()).expect("mutated manifest deserializes")
}

/// Assert that a validation result rejects the value with a message containing `rule`.
fn assert_rejected(result: Result<(), ContractError>, rule: &str) {
    let error = result.expect_err("value must be rejected");
    assert!(error.to_string().contains(rule), "{error}");
}

/// Validate a manifest with the size of its compact JSON form.
fn check_manifest(manifest: &Manifest) -> Result<(), ContractError> {
    let bytes = serde_json::to_vec(manifest).expect("manifest encodes");
    validate_manifest(manifest, bytes.len() as u64)
}

// Independently re-sweeps via JSON as a cross-check of the typed sweep.
fn sweep_event_json(event: &Event) -> Result<(), ContractError> {
    let value = serde_json::to_value(event)
        .map_err(|error| ContractError::json("event", error.to_string()))?;
    sweep_strings(&value, "event")
}

#[test]
fn conformance_manifest_and_events_validate() {
    let manifest = fixture_manifest();
    check_manifest(&manifest).expect("fixture manifest validates");
    let duration = manifest.duration_ms;
    let events = fixture_events();
    assert!(!events.is_empty(), "fixture has events");
    for event in &events {
        validate_event_fields(event, duration).expect("fixture event validates");
    }
}

#[test]
fn shared_boundary_vectors_match_the_program() {
    let text = include_str!("../../../tests/fixtures/boundaries.json");
    let fixture: serde_json::Value = serde_json::from_str(text).expect("boundary fixture parses");
    let cases = fixture["cases"].as_array().expect("cases array");
    assert!(!cases.is_empty(), "the fixture has cases");
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let kind = case["kind"].as_str().expect("kind");
        let input = case["input"].as_str().expect("input");
        let accept = case["accept"].as_bool().expect("accept");
        let limit = case["limit"]
            .as_u64()
            .map(|value| usize::try_from(value).expect("boundary limit fits in usize"));
        let result = match kind {
            "record" | "entry" | "manifest" => {
                let default_limit = match kind {
                    "record" => MAX_RECORD_BYTES,
                    "entry" => MAX_ENTRY_BYTES,
                    _ => MAX_MANIFEST_BYTES,
                };
                let oracle = check_json_limits_with_limit(
                    input.as_bytes(),
                    limit.unwrap_or(default_limit),
                    name,
                );
                // The production reader must agree with the oracle at the real limits.
                let production = match (kind, limit) {
                    ("record", None) => Some(JsonKind::Record),
                    ("manifest", None) => Some(JsonKind::Manifest),
                    _ => None,
                };
                if let Some(json_kind) = production {
                    let read =
                        from_slice_typed::<serde_json::Value>(input.as_bytes(), json_kind, name);
                    assert_eq!(read.is_ok(), accept, "{name} (typed reader): {read:?}");
                }
                oracle
            }
            "text" => sweep_str(input, name),
            "path" => validate_entry_path(input),
            other => panic!("unknown boundary kind {other}"),
        };
        assert_eq!(result.is_ok(), accept, "{name}: {result:?}");
    }
}

#[test]
fn record_limit_rejects_one_byte_past_the_cap() {
    let raw = vec![b' '; MAX_RECORD_BYTES + 1];
    assert_rejected(
        check_json_limits(&raw, JsonKind::Record, "event"),
        "compact JSON exceeds the limit",
    );
}

#[test]
fn invalid_entity_key_rejected() {
    for (bad, rule) in [
        ("01:0", "expected canonical decimal string"),
        ("1:01", "expected canonical decimal string"),
        ("0:0", "invalid lifetime key"),
        ("18446744073709551616:0", "64-bit identifier out of range"),
        ("1:9007199254740992", "generation out of range"),
        ("1", "expected networkId:generation"),
        ("+1:0", "expected canonical decimal string"),
        ("1:-0", "expected canonical decimal string"),
        ("0:1", "invalid lifetime key"),
    ] {
        let text = format!(
            r#"{{"tMs":0,"seq":0,"kind":"entity.remove","entity":"{bad}","rawMode":0,"reason":"unknown"}}"#
        );
        let error = serde_json::from_str::<Event>(&text).expect_err("key rejected");
        assert!(error.to_string().contains(rule), "{bad}: {error}");
    }
}

#[test]
fn non_finite_float_rejected() {
    let base = r#"{"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0","set":{"combat":{"state":0,"health":null,"maxHealth":null,"maxHealthOverride":null}},"clear":[]}"#;
    let mut value: serde_json::Value = serde_json::from_str(base).expect("base parses");
    value["set"]["combat"]["health"] = serde_json::json!(1e39);
    let error = serde_json::from_value::<Event>(value).expect_err("out-of-range float");
    assert!(
        error
            .to_string()
            .contains("expected finite float32-range number"),
        "{error}"
    );
    for bad in ["NaN", "Infinity", "-Infinity"] {
        let text = format!(
            r#"{{"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0","set":{{"combat":{{"state":0,"health":{bad},"maxHealth":null,"maxHealthOverride":null}}}},"clear":[]}}"#
        );
        assert!(
            matches!(
                check_json_limits(text.as_bytes(), JsonKind::Record, "event"),
                Err(ContractError::Json { .. })
            ),
            "{bad} is not valid JSON"
        );
    }
}

#[test]
fn null_component_value_rejected() {
    let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
            "set":{"transform":null},"clear":[]});
    let error = serde_json::from_value::<Event>(text).expect_err("null component rejected");
    assert!(error.to_string().contains("invalid type"), "{error}");
}

#[test]
fn null_event_source_rejected() {
    let text = serde_json::json!({"tMs":0,"seq":0,"kind":"token.event","token":1,
            "source":null});
    let error = serde_json::from_value::<Event>(text).expect_err("null source rejected");
    assert!(error.to_string().contains("invalid type"), "{error}");
}

#[test]
fn duplicate_inventory_uid_rejected() {
    let item = |uid: &str, slot: u64| serde_json::json!({"uid":uid,"itemId":-123,"slot":slot,"amount":1,"skinId":"0","shortname":null,"displayName":null});
    let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
            "set":{"inventory":{"main":null,"belt":{"uid":"1","slots":6,"items":[item("9", 0),item("9", 1)]},"wear":null}},"clear":[]});
    let event: Event = serde_json::from_value(text).expect("deserializes");
    assert_rejected(
        validate_event_fields(&event, 1000),
        "duplicate inventory item UID",
    );
}

#[test]
fn set_clear_conflict_rejected() {
    let combat = serde_json::json!({"state":0,"health":0,"maxHealth":100,"maxHealthOverride":null});
    let text = serde_json::json!({"tMs":200,"seq":2,"kind":"entity.patch","entity":"1:0",
            "set":{"combat":combat},"clear":["combat"]});
    let event: Event = serde_json::from_value(text).expect("deserializes");
    assert_rejected(
        validate_event_fields(&event, 1000),
        "duplicate clear or set/clear conflict",
    );
}

#[test]
fn oversized_string_rejected_with_the_field_path() {
    let big = "x".repeat(MAX_STRING_BYTES + 1);
    let text = serde_json::json!({"tMs":0,"seq":0,"kind":"chat.message","channel":0,
            "sender":{"steamId":"1","name":null},"text":big});
    let event: Event = serde_json::from_value(text).expect("deserializes");
    assert_rejected(
        validate_event_fields(&event, 1000),
        "event.text: string size in UTF-8 bytes",
    );
}

#[test]
fn bad_archive_path_rejected() {
    for (bad, rule) in [
        ("../events/000000.jsonl", "unsafe archive path"),
        ("", "expected lower-case ASCII archive path"),
        ("EVENTS/x.jsonl", "expected lower-case ASCII archive path"),
        ("events\\x.jsonl", "expected lower-case ASCII archive path"),
        (
            "C:/events/x.jsonl",
            "expected lower-case ASCII archive path",
        ),
        ("events/x:y.jsonl", "expected lower-case ASCII archive path"),
        ("a//b", "unsafe archive path"),
        ("a/../b", "unsafe archive path"),
        ("events/", "unsafe archive path"),
    ] {
        assert_rejected(validate_entry_path(bad), rule);
    }
    validate_entry_path("events/000000.jsonl").expect("valid path");
    let longest = format!("{}.jsonl", "a".repeat(120));
    assert_eq!(longest.len(), 126);
    validate_entry_path(&longest).expect("126-byte path accepted");
    let boundary = "a".repeat(128);
    validate_entry_path(&boundary).expect("128-byte path accepted");
    assert_rejected(
        validate_entry_path(&"a".repeat(129)),
        "archive path bytes exceeds the limit",
    );
}

#[test]
fn typed_reader_enforces_the_same_json_limits() {
    let accept = format!("{}0{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
    from_slice_typed::<serde_json::Value>(accept.as_bytes(), JsonKind::Record, "event")
        .expect("32 nested containers accepted");
    let reject = format!(
        "{}0{}",
        "[".repeat(MAX_DEPTH + 1),
        "]".repeat(MAX_DEPTH + 1)
    );
    let error = from_slice_typed::<serde_json::Value>(reject.as_bytes(), JsonKind::Record, "event")
        .expect_err("33 nested containers rejected");
    let message = match error {
        JsonReadError::Contract(error) => error.to_string(),
        JsonReadError::Syntax(error) => error.to_string(),
    };
    assert!(
        message.contains("JSON container depth exceeds the limit of 32"),
        "{message}"
    );

    let wide = format!("[{}]", "0,".repeat(MAX_COLLECTION - 1) + "0");
    from_slice_typed::<serde_json::Value>(wide.as_bytes(), JsonKind::Record, "event")
        .expect("100,000 members accepted");
    let too_wide = format!("[{}]", "0,".repeat(MAX_COLLECTION) + "0");
    let error =
        from_slice_typed::<serde_json::Value>(too_wide.as_bytes(), JsonKind::Record, "event")
            .expect_err("100,001 members rejected");
    let message = match error {
        JsonReadError::Contract(error) => error.to_string(),
        JsonReadError::Syntax(error) => error.to_string(),
    };
    assert!(
        message.contains("collection members exceeds the limit of 100000"),
        "{message}"
    );

    let repeated = br#"{"a":1,"a":2}"#;
    let error = from_slice_typed::<serde_json::Value>(repeated, JsonKind::Record, "event")
        .expect_err("a repeated key is rejected");
    let message = match error {
        JsonReadError::Contract(error) => error.to_string(),
        JsonReadError::Syntax(error) => error.to_string(),
    };
    assert!(message.contains("duplicate JSON key 'a'"), "{message}");

    let duplicate_event =
        br#"{"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0","set":{},"clear":[],"tMs":1}"#;
    let error = from_slice_typed::<Event>(duplicate_event, JsonKind::Record, "event")
        .expect_err("a repeated typed field is rejected");
    let message = match error {
        JsonReadError::Contract(error) => error.to_string(),
        JsonReadError::Syntax(error) => error.to_string(),
    };
    assert!(message.contains("duplicate JSON key 'tMs'"), "{message}");

    // Wide objects switch to a hash set; a key from before the switch, a key
    // from after it, and an escaped spelling of a key all count as repeats.
    let wide: Vec<String> = (0..100).map(|key| format!(r#""k{key}":0"#)).collect();
    let wide = wide.join(",");
    let read = |text: String| {
        from_slice_typed::<serde_json::Value>(text.as_bytes(), JsonKind::Record, "event")
    };
    read(format!("{{{wide}}}")).expect("distinct keys are accepted");
    for repeated in [r#""k0""#, r#""k99""#, r#""\u006b5""#] {
        assert!(
            read(format!("{{{wide},{repeated}:0}}")).is_err(),
            "{repeated} repeats a key"
        );
    }
}

#[test]
fn json_depth_counts_containers_only() {
    assert_rejected(
        check_json_limits(b"\xef\xbb\xbf{}", JsonKind::Record, "event"),
        "byte-order mark is forbidden",
    );
    let accept = format!("{}0{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
    check_json_limits(accept.as_bytes(), JsonKind::Record, "event")
        .expect("32 nested containers with a scalar accepted");
    let reject = format!(
        "{}0{}",
        "[".repeat(MAX_DEPTH + 1),
        "]".repeat(MAX_DEPTH + 1)
    );
    assert_rejected(
        check_json_limits(reject.as_bytes(), JsonKind::Record, "event"),
        "JSON container depth exceeds the limit of 32",
    );
    check_json_limits(br#"{"a":1}"#, JsonKind::Record, "event").expect("small object accepted");
    check_json_limits(br#"{"a":{"b":[1,2]}}"#, JsonKind::Manifest, "manifest.json")
        .expect("small manifest accepted");
}

#[test]
fn json_collection_member_boundary() {
    let accept = format!("[{}]", "0,".repeat(MAX_COLLECTION - 1) + "0");
    check_json_limits(accept.as_bytes(), JsonKind::Record, "event")
        .expect("100,000 members accepted");
    let reject = format!("[{}]", "0,".repeat(MAX_COLLECTION) + "0");
    assert_rejected(
        check_json_limits(reject.as_bytes(), JsonKind::Record, "event"),
        "collection members exceeds the limit of 100000",
    );
    let accept_object = format!(
        "{{{}}}",
        (0..MAX_COLLECTION)
            .map(|index| format!("\"{index}\":0"))
            .collect::<Vec<_>>()
            .join(",")
    );
    check_json_limits(accept_object.as_bytes(), JsonKind::Record, "event")
        .expect("100,000 object members accepted");
    let reject_object = format!(
        "{{{}}}",
        (0..=MAX_COLLECTION)
            .map(|index| format!("\"{index}\":0"))
            .collect::<Vec<_>>()
            .join(",")
    );
    assert_rejected(
        check_json_limits(reject_object.as_bytes(), JsonKind::Record, "event"),
        "collection members exceeds the limit of 100000",
    );
}

#[test]
fn typed_and_json_sweeps_reject_representative_oversized_string_fields() {
    let big = "x".repeat(MAX_STRING_BYTES + 1);
    let cases = [
        serde_json::json!({"tMs":0,"seq":0,"kind":"chat.message","channel":0,
                "sender":{"steamId":null,"name":big},"text":"a"}),
        serde_json::json!({"tMs":0,"seq":0,"kind":"chat.message","channel":0,
                "sender":{"steamId":null,"name":null},"text":big}),
        serde_json::json!({"tMs":0,"seq":0,"kind":"stat.event","name":big,
                "subject":{"steamId":null,"name":null},"value":{"type":"none","value":null}}),
        serde_json::json!({"tMs":0,"seq":0,"kind":"stat.event","name":"n",
                "subject":{"steamId":null,"name":big},"value":{"type":"none","value":null}}),
        serde_json::json!({"tMs":0,"seq":0,"kind":"convar.event",
                "values":[{"name":big,"value":"0"}]}),
        serde_json::json!({"tMs":0,"seq":0,"kind":"convar.event",
                "values":[{"name":"n","value":big}]}),
        serde_json::json!({"tMs":0,"seq":0,"kind":"voice.event","speakerId":"1","bytes":1,
                "file":big,"offset":null}),
        serde_json::json!({"tMs":0,"seq":0,"kind":"fx.event","pooledStringId":1,
                "pooledStringName":big,"effectType":null,"number":null,"targetId":null,
                "origin":null,"normal":null,"scale":null,"bone":null,"sourceSteamId":null,
                "distanceOverride":null,"sourceEntityId":null}),
        serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
                "set":{"player":{"steamId":null,"name":big}},"clear":[]}),
        serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
                "set":{"io":{"inputs":[{"slot":0,"niceName":big,"rawType":null,
                "connectedId":null,"connectedEntity":null,"connectedToSlot":null,
                "inUse":null,"colour":null,"thickness":null,"origin":null,"points":[]}],
                "outputs":[]}},"clear":[]}),
    ];
    for case in cases {
        let event: Event = serde_json::from_value(case.clone()).expect("deserializes");
        let rule = "string size in UTF-8 bytes exceeds the limit";
        assert_rejected(sweep_event(&event), rule);
        assert_rejected(sweep_event_json(&event), rule);
    }
}

#[test]
fn typed_and_json_sweeps_accept_the_fixture() {
    for event in fixture_events() {
        sweep_event_json(&event).expect("value sweep accepts fixture");
        sweep_event(&event).expect("typed sweep accepts fixture");
    }
}

#[test]
fn spawn_requires_network() {
    let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.spawn","entity":"1:0",
            "components":{"player":{"steamId":null,"name":null}}});
    let event: Event = serde_json::from_value(text).expect("deserializes");
    assert_rejected(
        validate_event_fields(&event, 1000),
        "spawn requires network component",
    );
}

#[test]
fn transform_value_source_pairing() {
    for (position, source, rotation, rotation_source, rule) in [
        (
            serde_json::json!([0, 0, 0]),
            serde_json::json!(null),
            serde_json::json!(null),
            serde_json::json!(null),
            "position requires a source",
        ),
        (
            serde_json::json!(null),
            serde_json::json!("entity-position"),
            serde_json::json!(null),
            serde_json::json!(null),
            "position source requires a value",
        ),
        (
            serde_json::json!(null),
            serde_json::json!(null),
            serde_json::json!([0, 0, 0]),
            serde_json::json!(null),
            "rotation requires a source",
        ),
        (
            serde_json::json!(null),
            serde_json::json!(null),
            serde_json::json!(null),
            serde_json::json!("entity-position"),
            "rotation source requires a value",
        ),
    ] {
        let transform = serde_json::json!({"position":position,"rotation":rotation,
                "space":"world","positionSource":source,"rotationSource":rotation_source,
                "segment":0,"discontinuity":false});
        let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
                "set":{"transform":transform},"clear":[]});
        let event: Event = serde_json::from_value(text).expect("deserializes");
        assert_rejected(validate_event_fields(&event, 1000), rule);
    }
}

#[test]
fn reference_mismatch_rejected() {
    let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
            "set":{"parent":{"networkId":"5","entity":"6:0","bone":null}},"clear":[]});
    let event: Event = serde_json::from_value(text).expect("deserializes");
    assert_rejected(
        validate_event_fields(&event, 1000),
        "lifetime reference does not match network ID",
    );
    let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
            "set":{"baseMountable":{"mountedId":"5","mountedEntity":"6:0"}},"clear":[]});
    let event: Event = serde_json::from_value(text).expect("deserializes");
    assert_rejected(
        validate_event_fields(&event, 1000),
        "lifetime reference does not match network ID",
    );
}

#[test]
fn io_slots_must_increase() {
    let slot = |slot: u64| {
        serde_json::json!({"slot":slot,"niceName":null,"rawType":null,
            "connectedId":null,"connectedEntity":null,"connectedToSlot":null,"inUse":null,
            "colour":null,"thickness":null,"origin":null,"points":[]})
    };
    let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
            "set":{"io":{"inputs":[slot(1),slot(1)],"outputs":[]}},"clear":[]});
    let event: Event = serde_json::from_value(text).expect("deserializes");
    assert_rejected(
        validate_event_fields(&event, 1000),
        "IO slots must be unique and increasing",
    );
}

#[test]
fn network_clear_and_empty_patch_rejected() {
    let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
            "set":{},"clear":["network"]});
    let event: Event = serde_json::from_value(text).expect("deserializes");
    assert_rejected(validate_event_fields(&event, 1000), "network clear");
    let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
            "set":{},"clear":[]});
    let event: Event = serde_json::from_value(text).expect("deserializes");
    assert_rejected(validate_event_fields(&event, 1000), "empty patch");
}

#[test]
fn non_state_events_validate_and_reject_bad_values() {
    let valid = [
        serde_json::json!({"tMs":0,"seq":0,"kind":"fx.event","pooledStringId":42,
                "pooledStringName":"Water Splash","effectType":1,"number":0,"targetId":"9007199254740993",
                "origin":[1.0,2.0,3.0],"normal":[0.0,1.0,0.0],"scale":1.5,"bone":0,
                "sourceSteamId":"9007199254740995","distanceOverride":null,"sourceEntityId":null}),
        serde_json::json!({"tMs":1,"seq":1,"kind":"convar.event",
                "values":[{"name":"sv.cheats","value":"0"}]}),
        serde_json::json!({"tMs":2,"seq":2,"kind":"flags.event",
                "targetId":"9007199254740993","flags":1}),
        serde_json::json!({"tMs":3,"seq":3,"kind":"sync.event",
                "targetId":"9007199254740993","syncKind":3,"value":{"type":"raw","value":0},"secondaryId":null}),
        serde_json::json!({"tMs":4,"seq":4,"kind":"group.event",
                "targetId":"9007199254740993","token":7}),
        serde_json::json!({"tMs":5,"seq":5,"kind":"token.event","token":7}),
        serde_json::json!({"tMs":6,"seq":6,"kind":"voice.event",
                "speakerId":"4294967295","bytes":200,"file":null,"offset":null}),
    ];
    for event in &valid {
        let parsed: Event = serde_json::from_value(event.clone()).expect("deserializes");
        validate_event_fields(&parsed, 1000)
            .unwrap_or_else(|error| panic!("valid rejected: {event}: {error}"));
    }
    // Each value has the wrong JSON type for its field, so serde rejects it.
    for (event, rule) in [
        (
            serde_json::json!({"tMs":0,"seq":0,"kind":"fx.event","pooledStringId":"42",
                    "pooledStringName":"Water Splash","effectType":1,"number":0,"targetId":"9007199254740993",
                    "origin":[1.0,2.0,3.0],"normal":[0.0,1.0,0.0],"scale":1.5,"bone":0,
                    "sourceSteamId":"9007199254740995","distanceOverride":null,"sourceEntityId":null}),
            "invalid type",
        ),
        (
            serde_json::json!({"tMs":0,"seq":0,"kind":"fx.event","pooledStringId":42,
                    "pooledStringName":"Water Splash","effectType":1,"number":0,"targetId":"9007199254740993",
                    "origin":[0,0],"normal":[0.0,1.0,0.0],"scale":1.5,"bone":0,
                    "sourceSteamId":"9007199254740995","distanceOverride":null,"sourceEntityId":null}),
            "invalid length",
        ),
        (
            serde_json::json!({"tMs":1,"seq":1,"kind":"convar.event",
                    "values":[{"name":1,"value":"0"}]}),
            "invalid type",
        ),
        (
            serde_json::json!({"tMs":2,"seq":2,"kind":"flags.event",
                    "targetId":"9007199254740993","flags":4_294_967_296_u64}),
            "invalid value",
        ),
        (
            serde_json::json!({"tMs":3,"seq":3,"kind":"sync.event",
                    "targetId":"9007199254740993","syncKind":3,"value":"0.5","secondaryId":null}),
            "invalid type",
        ),
        (
            serde_json::json!({"tMs":4,"seq":4,"kind":"group.event",
                    "targetId":"9007199254740993","token":-1}),
            "invalid value",
        ),
        (
            serde_json::json!({"tMs":6,"seq":6,"kind":"voice.event",
                    "speakerId":"4294967296","bytes":200,"file":null,"offset":null}),
            "32-bit identifier out of range",
        ),
        (
            serde_json::json!({"tMs":6,"seq":6,"kind":"voice.event",
                    "speakerId":"9007199254740995","bytes":200,"file":null,"offset":null}),
            "32-bit identifier out of range",
        ),
    ] {
        let error =
            serde_json::from_value::<Event>(event.clone()).expect_err("wrong JSON type rejected");
        assert!(error.to_string().contains(rule), "{event}: {error}");
    }
}

#[test]
fn source_fields_and_stat_grammars() {
    let events = fixture_events();
    let encoded = serde_json::to_value(&events[0]).expect("encodes");
    let mut event = encoded.clone();
    event["components"]["player"]["steamId"] = serde_json::json!("18446744073709551615");
    let parsed: Event = serde_json::from_value(event).expect("deserializes");
    validate_event_fields(&parsed, 31000).expect("max steam identifier validates");
    for (tag, payload) in [
        ("none", None),
        ("number", Some("-2.5e+3")),
        ("number", Some("3.4028234663852886e38")),
        ("number", Some("3.4028235e38")),
        ("text", Some("Ω")),
        ("i64", Some("-9223372036854775808")),
    ] {
        let stat = serde_json::json!({"tMs":0,"seq":0,"kind":"stat.event","name":"crafted",
                "subject":{"steamId":null,"name":"Bob"},"value":{"type":tag,"value":payload}});
        let parsed: Event = serde_json::from_value(stat).expect("deserializes");
        validate_event_fields(&parsed, 1000)
            .unwrap_or_else(|error| panic!("stat {tag} rejected: {error}"));
    }
    for (tag, payload, rule) in [
        ("none", Some("0"), "none requires null"),
        ("number", Some("1e999"), "expected number in float32 range"),
        ("number", Some("NaN"), "expected finite JSON number text"),
        ("number", Some("01"), "expected finite JSON number text"),
        ("number", Some("1e39"), "expected number in float32 range"),
        ("text", None, "typed value requires payload"),
    ] {
        let stat = serde_json::json!({"tMs":0,"seq":0,"kind":"stat.event","name":"crafted",
                "subject":{"steamId":null,"name":"Bob"},"value":{"type":tag,"value":payload}});
        let parsed: Event = serde_json::from_value(stat.clone()).expect("deserializes");
        assert_rejected(validate_event_fields(&parsed, 1000), rule);
    }
    for (source, rule) in [
        (
            serde_json::json!({"record": 9_007_199_254_740_992_u64, "offset": 0, "rawType": 1, "subEvent": 0}),
            "event.source.record: expected safe integer",
        ),
        (
            serde_json::json!({"record": 0, "offset": MAX_INPUT_BYTES + 1, "rawType": 1, "subEvent": 0}),
            "source offset exceeds the limit",
        ),
        (
            serde_json::json!({"record": 0, "offset": 0, "rawType": 1, "subEvent": 9_007_199_254_740_992_u64}),
            "event.source.subEvent: expected safe integer",
        ),
    ] {
        let value = serde_json::json!({"tMs":0,"seq":0,"kind":"token.event","token":7,
                "source":source});
        let parsed: Event = serde_json::from_value(value).expect("deserializes");
        assert_rejected(validate_event_fields(&parsed, 1000), rule);
    }
}

#[test]
fn activity_fields_check_time_sequence_and_strings() {
    let row = |t_ms: u64, seq: u64, name: serde_json::Value| {
        serde_json::json!({"tMs":t_ms,"seq":seq,"kind":"died","steamId":null,
                "name":name,"clanId":null})
    };
    let valid: crate::contract::ActivityEvent =
        serde_json::from_value(row(10, 0, serde_json::json!("A"))).expect("row decodes");
    validate_activity_fields(&valid, 1000).expect("valid row accepted");
    for (value, rule) in [
        (
            row(2000, 0, serde_json::json!(null)),
            "time exceeds duration",
        ),
        (
            row(0, 9_007_199_254_740_992_u64, serde_json::json!(null)),
            "expected safe integer",
        ),
        (
            row(0, 0, serde_json::json!("x".repeat(MAX_STRING_BYTES + 1))),
            "string size in UTF-8 bytes exceeds the limit",
        ),
    ] {
        let activity: crate::contract::ActivityEvent =
            serde_json::from_value(value).expect("row decodes");
        assert_rejected(validate_activity_fields(&activity, 1000), rule);
    }
}

#[test]
fn manifest_rejects_bad_fields() {
    assert_rejected(
        check_manifest(&mutate_manifest("version", serde_json::json!(2))),
        "expected version 1",
    );
    assert_rejected(
        check_manifest(&mutate_manifest(
            "inputBytes",
            serde_json::json!(MAX_INPUT_BYTES + 1),
        )),
        "input size exceeds the limit",
    );
    assert_rejected(
        check_manifest(&mutate_manifest(
            "durationMs",
            serde_json::json!(MAX_DURATION_MS + 1),
        )),
        "duration exceeds the limit",
    );
    assert_rejected(
        check_manifest(&mutate_manifest(
            "demo",
            serde_json::json!({"version": 3, "recorderId": null, "recordedAtRaw": null,
                "recordedAtIso": "2026-01-01T00:00:00Z"}),
        )),
        "decoded date requires recordedAtRaw",
    );
    assert_rejected(
        check_manifest(&mutate_manifest(
            "map",
            serde_json::json!({"name": null, "sizeMetres": null, "seed": null,
                "checksum": "SHA256:ABC"}),
        )),
        "expected algorithm:hex checksum with lower-case hex",
    );
}

#[test]
fn manifest_rejects_bad_timeline_entries() {
    let mut fixture = fixture_value();
    fixture["manifest"]["events"][0]["firstSeq"] = serde_json::json!(1);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(check_manifest(&manifest), "invalid record count");

    assert_rejected(
        check_manifest(&mutate_manifest(
            "events",
            serde_json::json!([{"path": "events/000001.jsonl", "bytes": 10, "records": 1,
                "firstTMs": 0, "lastTMs": 0, "firstSeq": 0, "lastSeq": 0}]),
        )),
        "unexpected archive path",
    );

    let mut fixture = fixture_value();
    fixture["manifest"]["events"][1]["firstTMs"] = serde_json::json!(0);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(check_manifest(&manifest), "invalid time bounds/order");

    let mut fixture = fixture_value();
    fixture["manifest"]["events"][0]["lastTMs"] = serde_json::json!(20_000);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(check_manifest(&manifest), "chunk time span in ms");

    assert_rejected(
        check_manifest(&mutate_manifest(
            "events",
            serde_json::json!([{"path": "events/000000.jsonl", "bytes": 20 * 1024 * 1024,
                "records": 2, "firstTMs": 0, "lastTMs": 0, "firstSeq": 0, "lastSeq": 1}]),
        )),
        "chunk bytes exceeds the limit",
    );

    assert_rejected(
        check_manifest(&mutate_manifest(
            "events",
            serde_json::json!([{"path": "events/000000.jsonl", "bytes": MAX_RECORD_BYTES as u64 + 2,
                "records": 1, "firstTMs": 0, "lastTMs": 0, "firstSeq": 0, "lastSeq": 0}]),
        )),
        "single-record chunk bytes exceeds the limit",
    );

    check_manifest(&mutate_manifest(
        "aux.stats",
        serde_json::json!([{"path": "aux/stats/000000.jsonl",
            "bytes": MAX_RECORD_BYTES as u64 + 1, "records": 1, "firstTMs": 30000,
            "lastTMs": 30000, "firstSeq": 10, "lastSeq": 10}]),
    ))
    .expect("one record at the record limit plus LF is accepted");

    assert_rejected(
        check_manifest(&mutate_manifest(
            "aux.players",
            serde_json::json!({"path": "aux/players.json", "bytes": 0, "records": 0}),
        )),
        "empty entry",
    );

    assert_rejected(
        check_manifest(&mutate_manifest(
            "aux.players",
            serde_json::json!({"path": "aux/players.json",
                "bytes": MAX_ENTRY_BYTES as u64 + 1, "records": 0}),
        )),
        "decoded entry bytes exceeds the limit",
    );
}

#[test]
fn manifest_enforces_the_entry_count_cap() {
    // The timeline is otherwise valid, so the entry count is the only error.
    let events: Vec<serde_json::Value> = (0..16_384_u64)
        .map(|index| {
            serde_json::json!({
                "path": format!("events/{index:06}.jsonl"),
                "bytes": 2,
                "records": 1,
                "firstTMs": 0,
                "lastTMs": 0,
                "firstSeq": index,
                "lastSeq": index,
            })
        })
        .collect();
    let mut fixture = fixture_value();
    fixture["manifest"]["events"] = serde_json::Value::Array(events);
    fixture["manifest"]["checkpoints"][1]["afterSeq"] = serde_json::json!(16_383);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(check_manifest(&manifest), "archive entry count exceeds");
}

#[test]
fn manifest_accepts_exactly_the_entry_count_cap() {
    let events: Vec<serde_json::Value> = (0..16_378_u64)
        .map(|index| {
            serde_json::json!({
                "path": format!("events/{index:06}.jsonl"),
                "bytes": 2,
                "records": 1,
                "firstTMs": 0,
                "lastTMs": 0,
                "firstSeq": index,
                "lastSeq": index,
            })
        })
        .collect();
    let mut fixture = fixture_value();
    fixture["manifest"]["events"] = serde_json::Value::Array(events);
    fixture["manifest"]["checkpoints"][1]["afterSeq"] = serde_json::json!(16_377);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    check_manifest(&manifest).expect("16,384 entries accepted");
}

#[test]
fn manifest_rejects_oversized_collections() {
    let ids: Vec<u32> =
        (0..=u32::try_from(MAX_COLLECTION).expect("collection limit fits in u32")).collect();
    let manifest = mutate_manifest("coverage.unknownPrefabIds", serde_json::json!(ids));
    assert_rejected(
        check_manifest(&manifest),
        "collection members exceeds the limit of 100000",
    );
}

#[test]
fn manifest_rejects_the_total_byte_cap() {
    // 4,096 single-record chunks at the record limit exceed 64 GiB in total.
    let events: Vec<serde_json::Value> = (0..4_096_u64)
        .map(|index| {
            serde_json::json!({
                "path": format!("events/{index:06}.jsonl"),
                "bytes": crate::limits::MAX_RECORD_BYTES as u64 + 1,
                "records": 1,
                "firstTMs": 0,
                "lastTMs": 0,
                "firstSeq": index,
                "lastSeq": index,
            })
        })
        .collect();
    let mut fixture = fixture_value();
    fixture["manifest"]["events"] = serde_json::Value::Array(events);
    fixture["manifest"]["checkpoints"][1]["afterSeq"] = serde_json::json!(4_095);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(
        check_manifest(&manifest),
        "decoded archive bytes exceeds the limit",
    );
}

#[test]
fn checkpoint_shard_record_sum_overflow_rejected() {
    let mut fixture = fixture_value();
    fixture["manifest"]["checkpoints"][1]["entries"] = serde_json::json!([
        {"path": "checkpoints/000001/000000.jsonl", "bytes": 2, "records": u64::MAX},
        {"path": "checkpoints/000001/000001.jsonl", "bytes": 2, "records": u64::MAX},
    ]);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(check_manifest(&manifest), "entity count overflows");
}

#[test]
fn checkpoint_entities_accept_the_cap_and_reject_one_more() {
    let mut fixture = fixture_value();
    fixture["manifest"]["checkpoints"][1]["entities"] = serde_json::json!(MAX_ACTIVE_ENTITIES);
    fixture["manifest"]["checkpoints"][1]["entries"] = serde_json::json!([
        {"path": "checkpoints/000001/000000.jsonl", "bytes": 2, "records": 100_000},
        {"path": "checkpoints/000001/000001.jsonl", "bytes": 2, "records": 100_000},
        {"path": "checkpoints/000001/000002.jsonl", "bytes": 2, "records": 100_000},
    ]);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    check_manifest(&manifest).expect("the cap is inclusive");

    fixture["manifest"]["checkpoints"][1]["entities"] = serde_json::json!(MAX_ACTIVE_ENTITIES + 1);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(
        check_manifest(&manifest),
        "checkpoint entity count exceeds the limit of 300000",
    );
}

#[test]
fn activity_sequences_must_be_contiguous() {
    let mut fixture = fixture_value();
    fixture["manifest"]["aux"]["activity"] = serde_json::json!([
        {"path": "aux/activity/000000.jsonl", "bytes": 112, "records": 1,
            "firstTMs": 0, "lastTMs": 0, "firstSeq": 0, "lastSeq": 0},
        {"path": "aux/activity/000001.jsonl", "bytes": 112, "records": 1,
            "firstTMs": 500, "lastTMs": 500, "firstSeq": 2, "lastSeq": 2},
    ]);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(
        check_manifest(&manifest),
        "event sequences must be contiguous from zero",
    );
}

#[test]
fn single_record_entry_requires_equal_endpoints() {
    let mut fixture = fixture_value();
    fixture["manifest"]["events"][1]["records"] = serde_json::json!(1);
    fixture["manifest"]["events"][1]["firstTMs"] = serde_json::json!(29000);
    fixture["manifest"]["events"][1]["lastTMs"] = serde_json::json!(30000);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(
        check_manifest(&manifest),
        "single-record entry requires equal time and sequence endpoints",
    );
}

#[test]
fn manifest_rejects_bad_checkpoints() {
    let mut fixture = fixture_value();
    fixture["manifest"]["checkpoints"][1]["tMs"] = serde_json::json!(29_000);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(check_manifest(&manifest), "off the fixed checkpoint grid");

    let mut fixture = fixture_value();
    fixture["manifest"]["checkpoints"]
        .as_array_mut()
        .expect("array")
        .pop();
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(check_manifest(&manifest), "missing periodic checkpoint");

    let mut fixture = fixture_value();
    fixture["manifest"]["checkpoints"][0]["entities"] = serde_json::json!(3);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(
        check_manifest(&manifest),
        "before-events state must be empty",
    );

    let mut fixture = fixture_value();
    fixture["manifest"]["checkpoints"][1]["afterSeq"] = serde_json::json!(0);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(
        check_manifest(&manifest),
        "checkpoint omits completed chunk",
    );

    let mut fixture = fixture_value();
    fixture["manifest"]["checkpoints"][1]["entities"] = serde_json::json!(5);
    let manifest: Manifest =
        serde_json::from_value(fixture["manifest"].clone()).expect("deserializes");
    assert_rejected(
        check_manifest(&manifest),
        "entity count does not match shard records",
    );
}

#[test]
fn manifest_rejects_bad_coverage_and_terrain() {
    assert_rejected(
        check_manifest(&mutate_manifest(
            "coverage.packets",
            serde_json::json!([
                {"rawType": 2, "count": 1, "status": "partial"},
                {"rawType": 1, "count": 1, "status": "supported"}
            ]),
        )),
        "packet types must be unique and increasing",
    );
    assert_rejected(
        check_manifest(&mutate_manifest(
            "coverage.packets",
            serde_json::json!([{"rawType": 1, "count": 9_007_199_254_740_992_u64,
                "status": "partial"}]),
        )),
        "packet count exceeds safe integer",
    );
    assert_rejected(
        check_manifest(&mutate_manifest(
            "coverage.unknownPrefabIds",
            serde_json::json!([7, 7]),
        )),
        "duplicate unknown prefab ID",
    );
    assert_rejected(
        check_manifest(&mutate_manifest(
            "requiredAssets",
            serde_json::json!([
                {"prefabId": 1, "grade": null, "skinId": null, "modelId": null},
                {"prefabId": 1, "grade": null, "skinId": null, "modelId": null}
            ]),
        )),
        "duplicate asset combination",
    );
    assert_rejected(
        check_manifest(&mutate_manifest(
            "coverage.gaps",
            serde_json::json!([
                {"kind": "decodeFailure", "fromMs": 10, "toMs": 5, "detail": "x"}
            ]),
        )),
        "invalid data gap",
    );
    assert_rejected(
        check_manifest(&mutate_manifest("coverage.warnings", serde_json::json!([]))),
        "absent terrain requires a warning",
    );
    assert_rejected(
        check_manifest(&mutate_manifest(
            "terrain",
            serde_json::json!({
                "metadata": {"path": "terrain/metadata.json", "bytes": 10, "records": 2},
                "heights": {"path": "terrain/heights.bin", "bytes": 10, "records": 0},
                "surface": {"path": "terrain/surface.png", "bytes": 10, "records": 0}
            }),
        )),
        "invalid terrain record count",
    );
}

#[test]
fn terrain_metadata_accepts_16_mib_and_rejects_one_byte_more() {
    let terrain = |bytes: u64| {
        serde_json::json!({
            "metadata": {"path": "terrain/metadata.json", "bytes": bytes, "records": 1},
            "heights": {"path": "terrain/heights.bin", "bytes": 10, "records": 0},
            "surface": {"path": "terrain/surface.png", "bytes": 10, "records": 0}
        })
    };
    check_manifest(&mutate_manifest(
        "terrain",
        terrain(MAX_RECORD_BYTES as u64),
    ))
    .expect("the limit is inclusive");
    assert_rejected(
        check_manifest(&mutate_manifest(
            "terrain",
            terrain(MAX_RECORD_BYTES as u64 + 1),
        )),
        "terrain metadata bytes exceeds the limit of 16777216",
    );
}

#[test]
fn strict_json_rejects_trailing_bad_numbers_and_duplicates() {
    for data in [
        b"[] trailing".as_slice(),
        b"1e999",
        b"\"\xff\"",
        b"\"\\ud800\"",
        br#"{"x":1,"x":2}"#,
    ] {
        assert!(
            matches!(
                check_json_limits(data, JsonKind::Record, "event"),
                Err(ContractError::Json { .. })
            ),
            "{}",
            String::from_utf8_lossy(data)
        );
    }
}

#[test]
fn negative_mount_index_rejected() {
    let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
            "set":{"baseVehicle":{"mountPoints":[{"index":-1,"mountableId":null,"mountableEntity":null}]}},"clear":[]});
    let event: Event = serde_json::from_value(text).expect("deserializes");
    assert_rejected(
        validate_event_fields(&event, 1000),
        "mount index must be non-negative",
    );
}

#[test]
fn duplicate_mount_index_and_resolved_seat_without_index_rejected() {
    let point = |index: serde_json::Value, entity: serde_json::Value| serde_json::json!({"index": index, "mountableId": null, "mountableEntity": entity});
    for (points, rule) in [
        (
            serde_json::json!([
                point(serde_json::json!(0), serde_json::json!(null)),
                point(serde_json::json!(0), serde_json::json!(null))
            ]),
            "duplicate mount index",
        ),
        (
            serde_json::json!([point(serde_json::json!(null), serde_json::json!("1:0"))]),
            "resolved mount requires a seat index",
        ),
    ] {
        let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
                "set":{"baseVehicle":{"mountPoints":points}},"clear":[]});
        let event: Event = serde_json::from_value(text).expect("deserializes");
        assert_rejected(validate_event_fields(&event, 1000), rule);
    }
}

#[test]
fn vehicle_components_validate_full_and_null() {
    for (name, full, null) in [
        (
            "dudExplosive",
            serde_json::json!({"fuseTimeLeft":1.5}),
            serde_json::json!({"fuseTimeLeft":null}),
        ),
        (
            "motorBoat",
            serde_json::json!({"storageId":"77","storageEntity":"77:0","fuelStorageId":"77","fuelStorageEntity":"77:0"}),
            serde_json::json!({"storageId":"0","storageEntity":null,"fuelStorageId":"0","fuelStorageEntity":null}),
        ),
        (
            "miniCopter",
            serde_json::json!({"fuelStorageId":"77","fuelStorageEntity":null,"fuelFraction":0.5,"pitch":1.5,"roll":-2.5,"yaw":3.25}),
            serde_json::json!({"fuelStorageId":"0","fuelStorageEntity":null,"fuelFraction":0.0,"pitch":0.0,"roll":0.0,"yaw":0.0}),
        ),
        (
            "baseMountable",
            serde_json::json!({"mountedId":"77","mountedEntity":null}),
            serde_json::json!({"mountedId":"0","mountedEntity":null}),
        ),
        (
            "baseMelee",
            serde_json::json!({"canThrowAsProjectile":true,"onlyThrowAsProjectile":false}),
            serde_json::json!({"canThrowAsProjectile":false,"onlyThrowAsProjectile":false}),
        ),
        (
            "mountedWeapon",
            serde_json::json!({"ammoItemId":556,"ammoStackSize":64}),
            serde_json::json!({"ammoItemId":0,"ammoStackSize":0}),
        ),
        (
            "gunWeaponMod",
            serde_json::json!({"zoomLevel":4}),
            serde_json::json!({"zoomLevel":0}),
        ),
    ] {
        for (mode, value) in [("full", full), ("null", null)] {
            let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
                    "set":{name:value},"clear":[]});
            let event: Event = serde_json::from_value(text).expect("deserializes");
            validate_event_fields(&event, 1000)
                .unwrap_or_else(|error| panic!("{name} {mode} rejected: {error}"));
        }
    }
}

#[test]
fn vehicle_broken_reference_pairs_rejected() {
    // Each component carries a raw ID of 123 with a resolved entity of 456:0, so the pair mismatches.
    for (name, component) in [
        (
            "baseMountable",
            serde_json::json!({"mountedId":"123","mountedEntity":"456:0"}),
        ),
        (
            "miniCopter",
            serde_json::json!({"fuelStorageId":"123","fuelStorageEntity":"456:0","fuelFraction":0.5,"pitch":1.5,"roll":-2.5,"yaw":3.25}),
        ),
        (
            "motorBoat",
            serde_json::json!({"storageId":"123","storageEntity":"456:0","fuelStorageId":"0","fuelStorageEntity":null}),
        ),
    ] {
        let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
                "set":{name: component},"clear":[]});
        let event: Event = serde_json::from_value(text).expect("deserializes");
        assert_rejected(
            validate_event_fields(&event, 1000),
            "lifetime reference does not match network ID",
        );
    }
}

#[test]
fn vehicle_unknown_extra_field_fails() {
    for name in ["baseProjectile", "modularCar", "horse"] {
        let text = format!(
            r#"{{"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0","set":{{"{name}":{{"syntheticExtra":1}}}},"clear":[]}}"#
        );
        let value: serde_json::Value = serde_json::from_str(&text).expect("parses");
        let error = serde_json::from_value::<Event>(value)
            .expect_err("extra field must fail")
            .to_string();
        assert!(
            error.contains("unknown field `syntheticExtra`"),
            "{name} failed for the wrong reason: {error}"
        );
    }
}

#[test]
fn horse_containers_allow_cross_uid_reuse_but_inventory_rejects() {
    let item_a = serde_json::json!({"uid":"9001","itemId":-123,"slot":0,"amount":1,
            "skinId":"0","shortname":null,"displayName":null});
    let item_b = serde_json::json!({"uid":"9002","itemId":-123,"slot":0,"amount":1,
            "skinId":"0","shortname":null,"displayName":null});
    let horse = serde_json::json!({"stamina":0.0,"maxStamina":0.0,"gait":0,
            "equipmentSpeedMod":0.0,"breedIndex":0,"towEntityId":"0","towEntity":null,
            "equipmentContainer":{"uid":"1001","slots":6,"items":[item_a.clone(),item_b]},
            "storageContainer":{"uid":"1002","slots":6,"items":[item_a.clone()]},
            "numStorageSlots":0,"playerLeadingId":"0","playerLeadingEntity":null,"modifiers":[]});
    let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
            "set":{"horse":horse},"clear":[]});
    let event: Event = serde_json::from_value(text).expect("deserializes");
    validate_event_fields(&event, 1000)
        .unwrap_or_else(|error| panic!("horse cross-container reuse rejected: {error}"));
    let inventory = serde_json::json!({"main":null,
            "belt":{"uid":"1001","slots":6,"items":[item_a.clone()]},
            "wear":{"uid":"1002","slots":6,"items":[item_a]}});
    let text = serde_json::json!({"tMs":0,"seq":0,"kind":"entity.patch","entity":"1:0",
            "set":{"inventory":inventory},"clear":[]});
    let event: Event = serde_json::from_value(text).expect("deserializes");
    assert_rejected(
        validate_event_fields(&event, 1000),
        "duplicate inventory item UID",
    );
}
