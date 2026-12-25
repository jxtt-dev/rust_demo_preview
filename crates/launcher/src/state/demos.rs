//! Demo folder scan for the launcher tables.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::{Value, json};

/// One demo file row.
struct DemoEntry {
    name: String,
    /// Lowercase name used for the case-insensitive sort.
    sort_key: String,
    /// Seconds since the Unix epoch, or `None` when the time is unreadable.
    mtime: Option<f64>,
    size_bytes: u64,
}

impl DemoEntry {
    /// Frontend row shape.
    fn json(&self) -> Value {
        json!({
            "name": self.name,
            "mtime": self.mtime,
            "size_bytes": self.size_bytes,
        })
    }
}

/// List `.dem` files in `folder`, sorted by lowercased name.
pub(crate) fn scan_demos(folder: &Path) -> Result<Vec<Value>, String> {
    let read_error =
        |error: std::io::Error| format!("Cannot read demos in {}: {error}.", folder.display());
    let entries = std::fs::read_dir(folder).map_err(read_error)?;
    let mut demos = Vec::new();
    for entry in entries {
        let entry = entry.map_err(read_error)?;
        if let Some(demo) = demo_entry(&entry.path(), "dem") {
            demos.push(demo);
        }
    }
    demos.sort_by(|left, right| {
        left.sort_key
            .cmp(&right.sort_key)
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(demos.iter().map(DemoEntry::json).collect())
}

/// Demo or pack file in `folder` whose name is exactly `name`.
///
/// The name is only compared with the folder listing, so it cannot reach a
/// file elsewhere, whatever it holds.
pub(crate) fn find_demo(folder: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(folder)
        .ok()?
        .filter_map(Result::ok)
        .find(|entry| entry.file_name() == name)
        .map(|entry| entry.path())
        .filter(|path| {
            ["dem", "rustpack"]
                .iter()
                .any(|kind| demo_entry(path, kind).is_some())
        })
}

/// Build one row when `path` is a file with this extension and readable metadata.
///
/// A name that is not UTF-8 cannot cross the RPC as a demo name, and the CLI
/// rejects it, so the table leaves such a file out.
fn demo_entry(path: &Path, kind: &str) -> Option<DemoEntry> {
    let extension = path.extension()?;
    if !extension.eq_ignore_ascii_case(kind) {
        return None;
    }
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let name = path.file_name()?.to_str()?.to_owned();
    Some(DemoEntry {
        sort_key: name.to_lowercase(),
        name,
        mtime: metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs_f64()),
        size_bytes: metadata.len(),
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::scan_demos;

    fn names(dir: &Path) -> Vec<String> {
        scan_demos(dir)
            .expect("scan")
            .iter()
            .map(|row| row["name"].as_str().expect("name").to_owned())
            .collect()
    }

    #[test]
    fn scans_only_demo_files_in_case_insensitive_name_order() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("b.dem"), b"x").expect("b.dem");
        std::fs::write(dir.path().join("A.DEM"), b"x").expect("A.DEM");
        std::fs::write(dir.path().join("notes.txt"), b"x").expect("notes.txt");
        std::fs::create_dir(dir.path().join("folder.dem")).expect("folder.dem");
        assert_eq!(
            names(dir.path()),
            vec!["A.DEM".to_owned(), "b.dem".to_owned()]
        );
    }
}
