//! Pinned metadata snapshot verification and rewrite.
//!
//! Downloads the Carbon snapshots, checks each response against its pinned
//! SHA-256 digest, and rewrites `prefabs.json` and `items.json` in
//! `crates/core/data`. See `crates/core/data/README.md` for the pin update
//! checklist.

use std::collections::BTreeMap;
use std::path::Path;

use demo_parser_core::catalog::{CATALOG_REVISION, ITEM_CATALOG_REVISION};
use serde::{Deserialize, Serialize};

use crate::AssetsError;
use crate::http::{METADATA_TIMEOUT, http_client, http_get, sha256_hex};
use crate::pins::{ENTITIES_SHA256, ITEMS_LIMIT, ITEMS_SHA256, METADATA_LIMIT, PREFABS_SHA256};
use crate::prefab::PrefabFile;

/// One prefab record as written to `prefabs.json`.
#[derive(Debug, Serialize)]
struct PrefabRecord {
    name: String,
    path: String,
    components: Vec<String>,
}

/// Prefab records keyed by prefab id, with the fetch sources.
struct PrefabSnapshot {
    sources: Vec<serde_json::Value>,
    entries: BTreeMap<String, PrefabRecord>,
}

/// One item record as written to `items.json`.
#[derive(Debug, Deserialize, Serialize)]
struct ItemRecord {
    short: String,
    display: String,
}

/// Item records keyed by item id, with the fetch source and digest.
struct ItemSnapshot {
    url: String,
    digest: String,
    items: BTreeMap<String, ItemRecord>,
}

/// Shape of `items.json` as the core reader expects it.
#[derive(Debug, Deserialize)]
struct ItemsFile {
    revision: String,
    items: BTreeMap<String, ItemRecord>,
}

fn text_field(item: &serde_json::Value, key: &str) -> String {
    item.get(key)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Parse one Carbon prefab or entity listing into records keyed by prefab id.
fn prefab_records(source: &str, raw: &[u8]) -> Result<Vec<(u32, PrefabRecord)>, AssetsError> {
    let records: Vec<serde_json::Value> = serde_json::from_slice(raw)?;
    let mut out = Vec::with_capacity(records.len());
    for record in records {
        let id = record
            .get("ID")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| {
                AssetsError::RemoteChanged(format!("{source} entry without a numeric ID"))
            })?;
        // ID 0 is not used as a prefab key in the catalog, so it is skipped.
        if id == 0 {
            continue;
        }
        let id = u32::try_from(id).map_err(|_| {
            AssetsError::RemoteChanged(format!("{source} prefab ID {id} does not fit u32"))
        })?;
        let components = record
            .get("Components")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| {
                AssetsError::RemoteChanged(format!(
                    "{source} prefab ID {id} has no Components array"
                ))
            })?
            .iter()
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect();
        let name = text_field(&record, "Name");
        let path = text_field(&record, "Path");
        // A renamed upstream field must not produce a snapshot with empty
        // paths: the asset fetch and the viewer reject such a catalog.
        if name.is_empty() || path.is_empty() {
            return Err(AssetsError::RemoteChanged(format!(
                "{source} prefab ID {id} has no Name or Path"
            )));
        }
        out.push((
            id,
            PrefabRecord {
                name,
                path,
                components,
            },
        ));
    }
    Ok(out)
}

/// Parse the Carbon item listing into records keyed by item id.
fn item_records(raw: &[u8]) -> Result<BTreeMap<String, ItemRecord>, AssetsError> {
    let records: Vec<serde_json::Value> = serde_json::from_slice(raw)?;
    let mut out = BTreeMap::new();
    for record in records {
        let id = record
            .get("Id")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| AssetsError::RemoteChanged("item without a numeric Id".to_owned()))?;
        let id = i32::try_from(id)
            .map_err(|_| AssetsError::RemoteChanged(format!("item ID {id} does not fit i32")))?;
        let short = text_field(&record, "ShortName");
        if short.is_empty() {
            continue;
        }
        let display = record
            .get("DisplayName")
            .and_then(serde_json::Value::as_str)
            .filter(|display| !display.is_empty())
            .unwrap_or(&short)
            .to_owned();
        if out
            .insert(id.to_string(), ItemRecord { short, display })
            .is_some()
        {
            return Err(AssetsError::RemoteChanged(format!("item ID {id} repeats")));
        }
    }
    Ok(out)
}

fn fetch_prefabs(client: &reqwest::blocking::Client) -> Result<PrefabSnapshot, AssetsError> {
    let mut sources = Vec::new();
    let mut entries: BTreeMap<String, PrefabRecord> = BTreeMap::new();
    for (name, want) in [("prefabs", PREFABS_SHA256), ("entities", ENTITIES_SHA256)] {
        let url = format!("https://api.carbonmod.gg/meta/rust/{name}.json");
        let raw = http_get(client, &url, METADATA_LIMIT)?;
        let digest = sha256_hex(&raw);
        if digest != want {
            return Err(AssetsError::RemoteChanged(format!(
                "{name} snapshot changed; expected SHA256 {want}, got {digest}"
            )));
        }
        sources.push(serde_json::json!({"url": url, "sha256": digest}));
        for (id, record) in prefab_records(name, &raw)? {
            let key = id.to_string();
            // The two listings overlap. A repeated id is valid when both records
            // name the same prefab path, and is a conflict when they do not.
            if let Some(previous) = entries.get(&key)
                && previous.path != record.path
            {
                return Err(AssetsError::RemoteChanged(format!(
                    "conflicting prefab ID {key}"
                )));
            }
            entries.insert(key, record);
        }
    }
    Ok(PrefabSnapshot { sources, entries })
}

fn fetch_items(client: &reqwest::blocking::Client) -> Result<ItemSnapshot, AssetsError> {
    let url = "https://api.carbonmod.gg/meta/rust/items.json".to_owned();
    let raw = http_get(client, &url, ITEMS_LIMIT)?;
    let digest = sha256_hex(&raw);
    if digest != ITEMS_SHA256 {
        return Err(AssetsError::RemoteChanged(format!(
            "items snapshot changed; expected SHA256 {ITEMS_SHA256}, got {digest}"
        )));
    }
    Ok(ItemSnapshot {
        url,
        digest,
        items: item_records(&raw)?,
    })
}

/// Serialized `prefabs.json` bytes for a snapshot.
fn prefab_snapshot_bytes(snapshot: &PrefabSnapshot) -> Result<Vec<u8>, AssetsError> {
    // A renamed Components field empties every list, and the viewer then binds
    // only decor models, so reject the snapshot before it is written.
    if snapshot
        .entries
        .values()
        .all(|record| record.components.is_empty())
    {
        return Err(AssetsError::RemoteChanged(
            "prefab snapshot has no components".to_owned(),
        ));
    }
    let data = serde_json::json!({
        "revision": CATALOG_REVISION,
        "sources": snapshot.sources,
        "note": "Content-pinned public API snapshot; the upstream game build is not specified.",
        "prefabs": snapshot.entries,
    });
    let mut bytes = serde_json::to_vec_pretty(&data)?;
    bytes.push(b'\n');
    let parsed: PrefabFile = serde_json::from_slice(&bytes)?;
    if parsed.revision != CATALOG_REVISION || parsed.prefabs.len() != snapshot.entries.len() {
        return Err(AssetsError::RemoteChanged(
            "prefab snapshot revision or size does not match the catalog".to_owned(),
        ));
    }
    Ok(bytes)
}

/// Serialized `items.json` bytes for a snapshot.
fn item_snapshot_bytes(snapshot: &ItemSnapshot) -> Result<Vec<u8>, AssetsError> {
    // A renamed ShortName field drops every item, and an empty item list is
    // not a usable catalog.
    if snapshot.items.is_empty() {
        return Err(AssetsError::RemoteChanged(
            "item snapshot has no items".to_owned(),
        ));
    }
    let data = serde_json::json!({
        "revision": ITEM_CATALOG_REVISION,
        "sources": [{"url": snapshot.url, "sha256": snapshot.digest}],
        "note": "Content-pinned public item API snapshot (Id -> ShortName/DisplayName); images follow https://cdn.carbonmod.gg/items/<shortname>.png. The upstream game build is not specified.",
        "items": snapshot.items,
    });
    let mut bytes = serde_json::to_vec_pretty(&data)?;
    bytes.push(b'\n');
    let parsed: ItemsFile = serde_json::from_slice(&bytes)?;
    if parsed.revision != ITEM_CATALOG_REVISION || parsed.items.len() != snapshot.items.len() {
        return Err(AssetsError::RemoteChanged(
            "item snapshot does not match the item catalog revision".to_owned(),
        ));
    }
    Ok(bytes)
}

/// Stage both snapshot files, then publish them together.
///
/// Both files are written and synced before either destination changes. When a
/// publish step fails, the files already published are restored, so a failed
/// run keeps the old pair.
fn publish_snapshots(data_dir: &Path, snapshots: [(&str, Vec<u8>); 2]) -> Result<(), AssetsError> {
    use std::io::Write as _;

    let mut staged = Vec::with_capacity(snapshots.len());
    for (name, bytes) in snapshots {
        let mut file = tempfile::NamedTempFile::new_in(data_dir)
            .map_err(|error| AssetsError::io(data_dir.display(), error))?;
        file.write_all(&bytes)
            .and_then(|()| file.as_file().sync_all())
            .map_err(|error| AssetsError::io(data_dir.display(), error))?;
        staged.push((name, file));
    }
    // Published destinations with the backup of the previous file, if any.
    let mut published: Vec<(std::path::PathBuf, Option<std::path::PathBuf>)> = Vec::new();
    for (name, file) in staged {
        let dest = data_dir.join(name);
        let backup = if dest.exists() {
            let backup = data_dir.join(format!(".{name}.bak"));
            std::fs::rename(&dest, &backup)
                .map_err(|error| AssetsError::io(dest.display(), error))?;
            Some(backup)
        } else {
            None
        };
        if let Err(error) = file.persist(&dest) {
            if let Some(backup) = &backup {
                let _ = std::fs::rename(backup, &dest);
            }
            for (published_dest, published_backup) in &published {
                let _ = std::fs::remove_file(published_dest);
                if let Some(backup) = published_backup {
                    let _ = std::fs::rename(backup, published_dest);
                }
            }
            return Err(AssetsError::io(dest.display(), std::io::Error::from(error)));
        }
        published.push((dest, backup));
    }
    for (_, backup) in published {
        if let Some(backup) = backup {
            let _ = std::fs::remove_file(backup);
        }
    }
    Ok(())
}

/// Download the pinned metadata snapshots, verify their digests, and rewrite
/// `prefabs.json` and `items.json` in `data_dir`.
///
/// Both files are fetched and validated before either is written, and a failed
/// publish restores the old pair.
pub fn verify_metadata(data_dir: &Path, log: &dyn Fn(&str)) -> Result<(), AssetsError> {
    let client = http_client(METADATA_TIMEOUT)?;
    let prefabs = fetch_prefabs(&client)?;
    let items = fetch_items(&client)?;
    let prefab_bytes = prefab_snapshot_bytes(&prefabs)?;
    let item_bytes = item_snapshot_bytes(&items)?;
    let prefab_count = prefabs.entries.len();
    let item_count = items.items.len();
    let prefab_len = prefab_bytes.len();
    let item_len = item_bytes.len();
    publish_snapshots(
        data_dir,
        [("prefabs.json", prefab_bytes), ("items.json", item_bytes)],
    )?;
    log(&format!(
        "Prefab snapshot: {prefab_count} entries, {prefab_len} bytes"
    ));
    log(&format!(
        "Item snapshot: {item_count} entries, {item_len} bytes"
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_records_accept_negative_ids() {
        let raw = br#"[
            {"Id": -1000573653, "ShortName": "boots.frog", "DisplayName": "Frog Boots"},
            {"Id": 5, "ShortName": "wood", "DisplayName": ""}
        ]"#;
        let items = item_records(raw).expect("parse");
        assert_eq!(items.len(), 2);
        assert_eq!(
            items.get("-1000573653").expect("negative id").short,
            "boots.frog"
        );
        assert_eq!(items.get("5").expect("positive id").display, "wood");
    }

    #[test]
    fn repeated_item_ids_are_rejected() {
        let raw = br#"[
            {"Id": 7, "ShortName": "wood"},
            {"Id": 7, "ShortName": "stone"}
        ]"#;
        let error = item_records(raw).expect_err("duplicate id");
        assert!(error.to_string().contains("item ID 7 repeats"), "{error}");
    }

    #[test]
    fn item_ids_outside_i32_are_rejected() {
        let raw = br#"[{"Id": 2147483648, "ShortName": "x"}]"#;
        let error = item_records(raw).expect_err("out of range");
        assert!(error.to_string().contains("i32"), "{error}");
    }

    #[test]
    fn items_without_an_id_or_short_name_are_handled() {
        let raw = br#"[{"ShortName": "x"}, {"Id": 7, "ShortName": ""}]"#;
        assert!(item_records(raw).is_err(), "an id is required");
        let items = item_records(br#"[{"Id": 7, "ShortName": ""}]"#).expect("empty short name");
        assert!(items.is_empty(), "items without a short name are skipped");
    }

    #[test]
    fn prefab_records_reject_missing_or_empty_text_fields() {
        for raw in [
            br#"[
                {"ID": 0, "Name": "skipped"},
                {"ID": 12, "Components": ["Model"]}
            ]"#
            .as_slice(),
            br#"[{"ID": 12, "Name": "", "Path": "assets/box.prefab", "Components": []}]"#,
            br#"[{"ID": 12, "Name": "box", "Path": "", "Components": []}]"#,
            br#"[{"ID": 12, "Name": 7, "Path": "assets/box.prefab", "Components": []}]"#,
        ] {
            let error = prefab_records("prefabs", raw).expect_err("missing Name or Path");
            assert!(error.to_string().contains("no Name or Path"), "{error}");
        }
        let raw = br#"[
            {"ID": 13, "Name": "box", "Path": "assets/box.prefab", "Components": ["A", 3]}
        ]"#;
        let records = prefab_records("prefabs", raw).expect("parse");
        assert_eq!(records.len(), 1);
        let (id, record) = &records[0];
        assert_eq!(*id, 13);
        assert_eq!(record.name, "box");
        assert_eq!(record.path, "assets/box.prefab");
        assert_eq!(record.components, ["A"]);
    }

    #[test]
    fn prefab_records_require_a_components_array() {
        for raw in [
            br#"[{"ID": 12, "Name": "box", "Path": "assets/box.prefab"}]"#.as_slice(),
            br#"[{"ID": 12, "Name": "box", "Path": "assets/box.prefab", "Components": null}]"#,
            br#"[{"ID": 12, "Name": "box", "Path": "assets/box.prefab", "Components": "Model"}]"#,
        ] {
            let error = prefab_records("prefabs", raw).expect_err("no Components array");
            assert!(error.to_string().contains("Components array"), "{error}");
        }
    }

    #[test]
    fn prefab_snapshot_without_components_is_rejected() {
        let mut entries = BTreeMap::new();
        entries.insert(
            "12".to_owned(),
            PrefabRecord {
                name: "box".to_owned(),
                path: "assets/box.prefab".to_owned(),
                components: Vec::new(),
            },
        );
        let snapshot = PrefabSnapshot {
            sources: Vec::new(),
            entries,
        };
        let error = prefab_snapshot_bytes(&snapshot).expect_err("no components");
        assert!(error.to_string().contains("no components"), "{error}");
    }

    #[test]
    fn item_snapshot_without_items_is_rejected() {
        let raw = br#"[{"Id": 7}]"#;
        let items = item_records(raw).expect("skip a record without ShortName");
        assert!(items.is_empty());
        let snapshot = ItemSnapshot {
            url: "https://example.test/items.json".to_owned(),
            digest: ITEMS_SHA256.to_owned(),
            items,
        };
        let error = item_snapshot_bytes(&snapshot).expect_err("no items");
        assert!(error.to_string().contains("no items"), "{error}");
    }

    #[test]
    fn prefab_ids_outside_u32_are_rejected() {
        let raw = br#"[{"ID": 4294967296, "Name": "x", "Path": "assets/x.prefab"}]"#;
        let error = prefab_records("prefabs", raw).expect_err("out of range");
        assert!(error.to_string().contains("u32"), "{error}");
    }

    #[test]
    fn written_snapshots_parse_as_core_shapes_with_the_exact_notes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut entries = BTreeMap::new();
        entries.insert(
            "12".to_owned(),
            PrefabRecord {
                name: "box".to_owned(),
                path: "assets/box.prefab".to_owned(),
                components: vec!["Model".to_owned()],
            },
        );
        let prefabs = PrefabSnapshot {
            sources: Vec::new(),
            entries,
        };
        let mut items = BTreeMap::new();
        items.insert(
            "-1000573653".to_owned(),
            ItemRecord {
                short: "boots.frog".to_owned(),
                display: "Frog Boots".to_owned(),
            },
        );
        items.insert(
            "5".to_owned(),
            ItemRecord {
                short: "wood".to_owned(),
                display: "Wood".to_owned(),
            },
        );
        let snapshot = ItemSnapshot {
            url: "https://example.test/items.json".to_owned(),
            digest: ITEMS_SHA256.to_owned(),
            items,
        };
        let prefab_bytes = prefab_snapshot_bytes(&prefabs).expect("prefab bytes");
        let item_bytes = item_snapshot_bytes(&snapshot).expect("item bytes");
        publish_snapshots(
            dir.path(),
            [("prefabs.json", prefab_bytes), ("items.json", item_bytes)],
        )
        .expect("publish");

        let text = std::fs::read_to_string(dir.path().join("items.json")).expect("read");
        let parsed: ItemsFile = serde_json::from_str(&text).expect("items shape");
        assert_eq!(parsed.revision, ITEM_CATALOG_REVISION);
        assert!(parsed.items.contains_key("-1000573653"));
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        assert_eq!(
            value["note"],
            "Content-pinned public item API snapshot (Id -> ShortName/DisplayName); images follow https://cdn.carbonmod.gg/items/<shortname>.png. The upstream game build is not specified."
        );

        let text = std::fs::read_to_string(dir.path().join("prefabs.json")).expect("read");
        let parsed: PrefabFile = serde_json::from_str(&text).expect("prefab shape");
        assert_eq!(parsed.revision, CATALOG_REVISION);
        assert!(parsed.prefabs.contains_key("12"));
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        assert_eq!(
            value["note"],
            "Content-pinned public API snapshot; the upstream game build is not specified."
        );

        // A second publish replaces both files and leaves no backup behind.
        std::fs::write(dir.path().join("prefabs.json"), b"stale").expect("stale");
        let prefab_bytes = prefab_snapshot_bytes(&prefabs).expect("prefab bytes");
        let item_bytes = item_snapshot_bytes(&snapshot).expect("item bytes");
        publish_snapshots(
            dir.path(),
            [("prefabs.json", prefab_bytes), ("items.json", item_bytes)],
        )
        .expect("republish");
        let mut names: Vec<String> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        names.sort();
        assert_eq!(names, ["items.json", "prefabs.json"]);
    }
}
