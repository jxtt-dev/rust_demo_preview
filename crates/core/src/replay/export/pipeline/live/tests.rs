//! A live session must show the same recording as the exported archive.

use std::io::Read;

use serde_json::{Map, Value, json};

use super::pack::tests::{as_doubles, unpack};
use super::*;
use crate::demo::MAGIC;
use crate::replay::export_demo_to_replay;

const WAIT: Duration = Duration::from_secs(20);

fn varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value > 127 {
        out.push((value & 0x7f) as u8 | 128);
        value >>= 7;
    }
    out.push((value & 0x7f) as u8);
    out
}

fn field(number: u64, value: u64) -> Vec<u8> {
    [varint(number << 3), varint(value)].concat()
}

fn message(number: u64, body: &[u8]) -> Vec<u8> {
    [
        varint((number << 3) | 2),
        varint(body.len() as u64),
        body.to_vec(),
    ]
    .concat()
}

fn record(t_ms: u64, raw_type: u8, body: &[u8]) -> Vec<u8> {
    let size = u32::try_from(body.len() + 1).expect("body fits");
    let mut out = vec![0];
    out.extend(size.to_le_bytes());
    out.extend(t_ms.to_le_bytes());
    out.push(raw_type);
    out.extend_from_slice(body);
    out.push(0);
    out
}

/// Spawn of one named player.
fn spawn_record(t_ms: u64, network: u64) -> Vec<u8> {
    let base = [field(1, network), field(2, 0), field(3, 42)].concat();
    let mut body = vec![0; 4];
    body.extend(message(1, &base));
    let name = message(1, format!("Player {network}").as_bytes());
    let steam = field(2, 76_561_198_000_000_000 + network);
    body.extend(message(3, &[name, steam].concat()));
    record(t_ms, 145, &body)
}

fn position_record(t_ms: u64, network: u64, x: f32) -> Vec<u8> {
    let mut body = network.to_le_bytes().to_vec();
    for value in [x, 1.25, -x / 3.0, 0.0, 0.0, 0.0, 1.0] {
        body.extend(value.to_le_bytes());
    }
    record(t_ms, 150, &body)
}

/// Demo of `duration_ms` with players that join over time and keep moving.
pub(crate) fn demo(duration_ms: u64) -> Vec<u8> {
    let mut records = Vec::new();
    for (index, t_ms) in (0..duration_ms).step_by(100).enumerate() {
        let index = index as u64;
        if index.is_multiple_of(90) {
            records.extend(spawn_record(t_ms, 1 + index / 90));
        }
        let x = f32::from(u16::try_from(index).expect("small")) * 0.1;
        records.extend(position_record(t_ms, 1 + index % (1 + index / 90), x));
    }
    let header = [field(1, 3), field(11, duration_ms)].concat();
    let mut out = MAGIC.to_vec();
    out.extend(u32::try_from(header.len()).expect("fits").to_le_bytes());
    out.extend(header);
    out.extend(records);
    out.push(0);
    out
}

/// Read updates until the session ends.
fn follow(live: &LiveReplay) -> Vec<Value> {
    let mut updates: Vec<Value> = Vec::new();
    loop {
        let fresh = live.updates(updates.len(), WAIT);
        assert!(!fresh.is_empty(), "the session stalled");
        updates.extend(
            fresh
                .iter()
                .map(|line| serde_json::from_str(line).expect("update line")),
        );
        let has = |kinds: &[&str]| {
            updates
                .iter()
                .any(|update| kinds.contains(&update["type"].as_str().expect("type")))
        };
        if has(&["done", "error"]) && has(&["terrain"]) {
            return updates;
        }
    }
}

fn of_type<'a>(updates: &'a [Value], kind: &str) -> Vec<&'a Value> {
    updates
        .iter()
        .filter(|update| update["type"] == kind)
        .collect()
}

/// Records of one archive entry.
fn archive_rows(path: &Path, prefix: &str) -> Vec<Vec<Value>> {
    let file = std::fs::File::open(path).expect("archive opens");
    let mut zip = zip::ZipArchive::new(file).expect("zip");
    let mut names: Vec<String> = zip.file_names().map(str::to_owned).collect();
    names.retain(|name| name.starts_with(prefix));
    names.sort();
    names
        .iter()
        .map(|name| {
            let mut text = String::new();
            zip.by_name(name)
                .expect("entry")
                .read_to_string(&mut text)
                .expect("text");
            text.lines()
                .map(|line| as_doubles(serde_json::from_str(line).expect("row")))
                .collect()
        })
        .collect()
}

fn packed_rows(chunks: &[impl AsRef<[u8]>]) -> Vec<Value> {
    chunks
        .iter()
        .flat_map(|chunk| unpack(chunk.as_ref()))
        .map(as_doubles)
        .collect()
}

/// World state by entity key after a checkpoint answer.
fn apply(world: &mut Map<String, Value>, chunks: &[Vec<u8>]) {
    for key in unpack(&chunks[0]) {
        assert!(world.remove(key.as_str().expect("key")).is_some());
    }
    for row in packed_rows(&chunks[1..]) {
        let key = row["entity"].as_str().expect("key").to_owned();
        world.insert(key, row["components"].clone());
    }
}

#[test]
fn a_live_session_equals_the_exported_archive() {
    let bytes = demo(95_000);
    let dir = tempfile::tempdir().expect("temp dir");
    let (demo_path, replay_path) = (dir.path().join("a.dem"), dir.path().join("a.rustreplay"));
    std::fs::write(&demo_path, &bytes).expect("write demo");
    export_demo_to_replay(&demo_path, &replay_path, |_| Ok(None), None, None).expect("export");

    let live = LiveReplay::open(&demo_path, |_, _| Ok(None)).expect("session");
    let updates = follow(&live);

    let entries: Vec<&Value> = of_type(&updates, "events")
        .into_iter()
        .flat_map(|update| update["entries"].as_array().expect("entries"))
        .collect();
    let chunks = live.events(0, entries.len() - 1).expect("all chunks");
    assert!(live.events(0, entries.len()).is_none(), "no such chunk");
    for (entry, chunk) in entries.iter().zip(&chunks) {
        let rows = unpack(chunk);
        let (first, last) = (&rows[0], &rows[rows.len() - 1]);
        let expected = json!([
            first["tMs"],
            last["tMs"],
            first["seq"],
            last["seq"],
            rows.len(),
            chunk.len()
        ]);
        assert_eq!(**entry, expected);
    }
    let mut archived = archive_rows(&replay_path, "events/").concat();
    for row in &mut archived {
        row.as_object_mut().expect("event").remove("source");
    }
    assert!(archived.len() > 900);
    assert_eq!(packed_rows(&chunks), archived);

    let checkpoints = of_type(&updates, "checkpoint");
    let mut states = vec![Map::new()];
    for rows in archive_rows(&replay_path, "checkpoints/") {
        states.push(
            rows.into_iter()
                .map(|row| {
                    let key = row["entity"].as_str().expect("key").to_owned();
                    (key, row["components"].clone())
                })
                .collect(),
        );
    }
    assert_eq!(states.len(), checkpoints.len() + 1);
    assert!(checkpoints.len() >= 3);
    for (base, before) in states.iter().enumerate() {
        for (index, after) in states.iter().enumerate() {
            let chunks = live
                .checkpoint(base, index)
                .expect("packs")
                .expect("exists");
            let mut world = before.clone();
            apply(&mut world, &chunks);
            assert_eq!(&world, after, "checkpoint {base} to {index}");
        }
    }
    assert!(
        live.checkpoint(0, states.len())
            .expect("no error")
            .is_none()
    );

    let manifest = archive_rows(&replay_path, "manifest.json")
        .concat()
        .concat_json();
    assert_eq!(updates[0]["type"], "open");
    assert_eq!(updates[0]["manifest"]["durationMs"], 95_000);
    assert_eq!(
        as_doubles(updates[0]["manifest"]["map"].clone()),
        manifest["map"]
    );
    let done = of_type(&updates, "done")[0];
    assert_eq!(
        as_doubles(done["coverage"]["gaps"].clone()),
        manifest["coverage"]["gaps"]
    );
    let players = of_type(&updates, "players");
    assert_eq!(
        players.len(),
        2,
        "one catalog for the first frame, one at the end"
    );
    assert_eq!(players[1]["recorderId"], manifest["demo"]["recorderId"]);
    assert_eq!(live.terrain(LiveTerrainPart::Heights), None);
}

/// Helper for the single-document manifest entry.
trait ConcatJson {
    fn concat_json(self) -> Value;
}

impl ConcatJson for Vec<Value> {
    fn concat_json(self) -> Value {
        self.into_iter().next().expect("one document")
    }
}

#[test]
fn a_broken_record_keeps_the_part_before_it() {
    let mut bytes = demo(40_000);
    let end = bytes.len() - 1;
    // The last record ends in the middle, as after a crash of the game.
    bytes.truncate(end - 20);
    let live = LiveReplay::start(bytes, |_, _| Ok(None)).expect("session");
    let updates = follow(&live);
    let error = of_type(&updates, "error");
    assert_eq!(error.len(), 1);
    assert_ne!(error[0]["message"].as_str().expect("text").len(), 0);
    assert_ne!(of_type(&updates, "events").len(), 0);
    assert!(live.events(0, 0).is_some());
}

#[test]
fn a_failed_terrain_load_is_only_a_warning() {
    for reason in ["no map file", "panic"] {
        let live = LiveReplay::start(demo(1_000), move |_, _| {
            assert!(reason != "panic", "loader bug");
            Err(reason.to_owned())
        })
        .expect("session");
        let updates = follow(&live);
        let terrain = of_type(&updates, "terrain")[0];
        assert_eq!(terrain["present"], false);
        assert_ne!(terrain["warnings"][0].as_str().expect("text").len(), 0);
        assert_eq!(of_type(&updates, "done").len(), 1);
    }
}

#[test]
fn a_header_error_is_reported_at_once() {
    assert!(LiveReplay::start(b"not a demo".to_vec(), |_, _| Ok(None)).is_err());
}

#[test]
fn a_batch_splits_by_rows_and_time() {
    let item = |t_ms: u64, seq: u64| {
        let key = EntityKey::new(1, 0).expect("key");
        let event = crate::state::test_helpers::spawn_event(seq, key, ComponentMap::default());
        let Event::Spawn(mut spawn) = event else {
            panic!("spawn helper makes a spawn");
        };
        spawn.t_ms = t_ms;
        ExportItem::Full(Box::new(Event::Spawn(spawn)))
    };
    let dense: Vec<ExportItem> = (0..EVENT_CHUNK_ROWS as u64 + 10)
        .map(|seq| item(0, seq))
        .collect();
    let sizes = |chunks: Vec<&[ExportItem]>| chunks.iter().map(|c| c.len()).collect::<Vec<_>>();
    assert_eq!(sizes(split_batch(&dense)), [EVENT_CHUNK_ROWS, 10]);
    let sparse = [
        item(0, 0),
        item(CHUNK_SPAN_MS, 1),
        item(CHUNK_SPAN_MS + 1, 2),
    ];
    assert_eq!(sizes(split_batch(&sparse)), [2, 1]);
    assert!(split_batch(&[]).is_empty());
}

/// Column blocks and their rows, which the viewer tests decode as well.
const COLUMNS_FIXTURE: &str = include_str!("../../../../../tests/fixtures/event-columns.json");

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        write!(text, "{byte:02x}").expect("text");
        text
    })
}

/// Event row with the field order of the contract, but with free values.
#[derive(Serialize)]
#[serde(untagged)]
enum OddRow {
    #[serde(rename_all = "camelCase")]
    Movement {
        kind: &'static str,
        t_ms: u64,
        seq: u64,
        entity: String,
        set: OddSet,
        clear: Value,
    },
    #[serde(rename_all = "camelCase")]
    Stat {
        kind: &'static str,
        t_ms: u64,
        seq: u64,
        name: &'static str,
        subject: OddSubject,
        value: OddValue,
    },
}

#[derive(Serialize)]
struct OddSet {
    transform: OddTransform,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OddTransform {
    position: Value,
    rotation: Value,
    space: &'static str,
    position_source: &'static str,
    rotation_source: Value,
    segment: u64,
    discontinuity: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OddSubject {
    steam_id: Value,
    name: Value,
}

#[derive(Serialize)]
struct OddValue {
    r#type: &'static str,
    value: Value,
}

/// Rows that the columns can hold only in part.
fn odd_rows() -> Vec<OddRow> {
    let movement = |seq: u64, position: Value, rotation: Value, clear: Value| OddRow::Movement {
        kind: "entity.patch",
        t_ms: 10 + seq,
        seq,
        entity: format!("{}:0", seq % 2),
        set: OddSet {
            transform: OddTransform {
                position,
                rotation,
                space: "unverified",
                position_source: "player-tick",
                rotation_source: Value::Null,
                segment: 7 - seq,
                discontinuity: seq == 0,
            },
        },
        clear,
    };
    let stat = |seq: u64, name: Value, value: Value| OddRow::Stat {
        kind: "stat.event",
        t_ms: 20,
        seq,
        name: "kills",
        subject: OddSubject {
            steam_id: Value::Null,
            name,
        },
        value: OddValue {
            r#type: "number",
            value,
        },
    };
    vec![
        movement(
            0,
            json!([1.5, -0.0, 3.0]),
            json!([1e-12, 200.25, -7.0]),
            json!([]),
        ),
        movement(1, json!(null), json!([0.1, 0.2, 0.3]), json!([])),
        movement(
            2,
            json!([-1.234_567, 1e-7, 3.25]),
            json!([359.999, 4e-30, 1e25]),
            json!([]),
        ),
        // Too many digits, and a cleared component: both stay packed rows.
        movement(
            3,
            json!([0.123_456_789_012_345_6, 1.0, 2.0]),
            json!(null),
            json!([]),
        ),
        movement(4, json!([1.0, 2.0, 3.0]), json!(null), json!(["health"])),
        stat(5, json!("Ä \"x\""), json!("1")),
        stat(6, json!(null), json!("2")),
        stat(7, json!("Ä \"x\""), json!([1, 2])),
    ]
}

#[test]
fn event_columns_match_the_shared_fixture() {
    let live = LiveReplay::start(demo(12_000), |_, _| Ok(None)).expect("session");
    follow(&live);
    let moving = live.events(0, 0).expect("first chunk").remove(0);
    let odd = pack_rows(&odd_rows(), |row| row).expect("chunk");
    let blocks: Vec<Value> = [&*moving, &odd]
        .into_iter()
        .map(|chunk| {
            let columns = columns::split_columns(chunk).expect("columns");
            json!({"hex": hex(&columns), "rows": packed_rows(&[chunk])})
        })
        .collect();
    let fixture: Value = serde_json::from_str(COLUMNS_FIXTURE).expect("fixture");
    // Reading a number from text can move its last bit, so both sides do it.
    let text = json!(blocks).to_string();
    assert_eq!(serde_json::from_str::<Value>(&text).expect("json"), fixture);
}

#[test]
fn a_damaged_chunk_has_no_columns() {
    let chunk = pack_rows(&odd_rows(), |row| row).expect("chunk");
    assert!(columns::split_columns(&chunk[..12]).is_none());
    for at in 0..chunk.len() {
        let mut bad = chunk.clone();
        bad[at] ^= 0xff;
        // Any answer is fine, as long as it ends.
        let _ = columns::split_columns(&bad);
    }
}
