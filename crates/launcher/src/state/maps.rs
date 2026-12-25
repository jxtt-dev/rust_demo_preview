//! Map lookup and the map status of each demo.
//!
//! The status check runs on its own thread, because the first look at a big
//! map folder reads every file once. It makes no network request.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use demo_parser_assets::map::{MapLibrary, MapProof, MapSettings, MapSource, kept_maps, locate};
use demo_parser_core::demo::read_header;
use serde_json::{Value, json};

/// Map lookup part of the launcher state.
pub(super) struct MapPanel {
    /// Folders with map files, in search order.
    folders: Vec<PathBuf>,
    /// Folder for downloaded maps and the folder index.
    cache_dir: PathBuf,
    /// Copy the maps of the game that a demo uses into the cache.
    keep_maps: bool,
    /// Status of one demo at a time from the check thread.
    results: Option<Receiver<(String, Value)>>,
    recheck: bool,
}

impl MapPanel {
    pub(super) fn new(cache_dir: &Path, folders: Vec<PathBuf>, keep_maps: bool) -> Self {
        Self {
            folders,
            cache_dir: cache_dir.to_path_buf(),
            keep_maps,
            results: None,
            recheck: false,
        }
    }

    pub(super) fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Folders with map files, in search order.
    pub(super) fn folders(&self) -> &[PathBuf] {
        &self.folders
    }

    pub(super) fn set_folders(&mut self, folders: Vec<PathBuf>) {
        self.folders = folders;
    }

    /// Every local place to look for a map, without a download.
    pub(super) fn lookup(&self) -> MapSettings {
        MapSettings {
            cache_dir: Some(self.cache_dir.clone()),
            maps_dirs: self.folders.clone(),
            detect_installs: true,
            keep_copies: self.keep_maps,
            ..MapSettings::default()
        }
    }

    pub(super) fn set_keep_maps(&mut self, keep: bool) {
        self.keep_maps = keep;
    }

    /// Folder and size of the kept maps, for the page.
    pub(super) fn kept_json(&self, note: &str) -> Value {
        let (count, bytes) = kept_maps(&self.cache_dir);
        json!({
            "keep": self.keep_maps,
            "folder": super::path_text(&self.cache_dir),
            "count": count,
            "bytes": bytes,
            "note": note,
        })
    }

    /// Look up the map of every demo on a new thread.
    ///
    /// A check that still runs stops at its next demo, because nobody
    /// receives its results any more.
    pub(super) fn check(&mut self, demo_dir: &Path, demos: &[Value]) {
        self.results = None;
        let paths: Vec<(String, PathBuf)> = demos
            .iter()
            .filter_map(|demo| demo["name"].as_str())
            .map(|name| (name.to_owned(), demo_dir.join(name)))
            .collect();
        let Some((_, first)) = paths.first() else {
            return;
        };
        // All demos share one folder, so one list of map folders fits all.
        let settings = self.lookup().for_demo(first);
        let (sender, receiver) = mpsc::channel();
        self.results = Some(receiver);
        std::thread::spawn(move || {
            let mut library = MapLibrary::open(&settings);
            for (name, path) in paths {
                let status = demo_status(&path, &settings, &mut library);
                if sender.send((name, status)).is_err() {
                    return;
                }
            }
        });
    }

    /// Check the maps again when the current run ends.
    pub(super) fn recheck_after_run(&mut self) {
        self.recheck = true;
    }

    /// True once after a run that asked for a new check.
    pub(super) fn take_recheck(&mut self) -> bool {
        std::mem::take(&mut self.recheck)
    }

    pub(super) fn is_checking(&self) -> bool {
        self.results.is_some()
    }

    /// Statuses that arrived since the last call, by demo name.
    pub(super) fn drain(&mut self) -> BTreeMap<String, Value> {
        let mut new = BTreeMap::new();
        while let Some(results) = &self.results {
            match results.try_recv() {
                Ok((name, status)) => {
                    new.insert(name, status);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.results = None,
            }
        }
        new
    }
}

/// Page status of one demo: state name, short text, and a longer explanation.
fn demo_status(demo: &Path, settings: &MapSettings, library: &mut MapLibrary) -> Value {
    let status = |state: &str, text: &str, detail: String| json!({ "state": state, "text": text, "detail": detail });
    let header = match read_header(demo) {
        Ok(header) => header,
        Err(error) => return status("error", "Unreadable", error.to_string()),
    };
    match locate(&header, settings, library) {
        Ok(Some(map)) => {
            let place = match map.source {
                MapSource::Cache => "Map cache",
                MapSource::GameInstall => "Rust install",
                MapSource::DemoFolder => "Next to demos",
                _ => "Maps folder",
            };
            let proof = match map.proof {
                MapProof::Checksum => "The checksum matches the demo.",
                MapProof::Name => "Matched by file name and world size.",
                _ => "The checksum could not be confirmed.",
            };
            status("found", place, format!("{}\n{proof}", map.path.display()))
        }
        Ok(None) => {
            let next = if header
                .level_url
                .as_deref()
                .is_some_and(|url| !url.is_empty())
            {
                "The export tries to download it. If that fails, it"
            } else {
                "The demo names no download. The export"
            };
            status(
                "missing",
                "Not found",
                format!(
                    "No local file is the map of this demo. {next} uses approximate terrain rebuilt from the recording."
                ),
            )
        }
        Err(error) => status("error", "Unreadable", error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_demo_gets_a_status() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("a.dem"), b"x").expect("demo");
        let mut panel = MapPanel::new(&dir.path().join("cache"), Vec::new(), true);
        panel.check(dir.path(), &[json!({ "name": "a.dem" })]);
        let mut all = BTreeMap::new();
        while panel.is_checking() {
            all.extend(panel.drain());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(all["a.dem"]["state"], "error");
        assert_eq!(all["a.dem"]["text"], "Unreadable");
        panel.check(dir.path(), &[]);
        assert!(!panel.is_checking(), "an empty folder needs no check");
    }
}
