//! Approximate terrain from every local recording of a map.
//!
//! The ground points of a map that cannot be found are kept in the map cache,
//! one file per map, so they grow with every recording. Recordings of the same
//! map in the demo folder also add their plants, because plants grow at other
//! places after a server restart. Nothing is written next to the recordings.

use std::path::{Path, PathBuf};

use demo_parser_core::demo::{Header, read_header};
use demo_parser_core::fsutil::{same_file, write_atomic};
use demo_parser_core::terrain::{GroundSurvey, MapError, PreparedMap, map_key};

use super::MapSettings;

/// Folder in the map cache for the ground points.
const GROUND_FOLDER: &str = "ground";
/// Largest ground file that is read.
const MAX_GROUND_BYTES: u64 = 64 * 1024 * 1024;
/// Part of another recording that is read, in milliseconds. The tree list and
/// the objects around the recorder come at the start.
const START_MS: u64 = 10_000;
/// Most other recordings that are read, and most files whose header is read.
const MAX_OTHERS: usize = 32;
const MAX_HEADERS: usize = 2_000;

/// A recording as the caller has it.
#[derive(Debug, Clone, Copy)]
pub enum Recording<'a> {
    /// Demo file.
    File(&'a Path),
    /// Whole demo in memory, with its path when it came from a file.
    Memory(&'a [u8], Option<&'a Path>),
}

/// Rebuild approximate terrain for a recording without a map file.
///
/// # Errors
///
/// Returns [`MapError`] when the recording cannot be read or the ground points
/// are too few. A problem with the cache or with another recording only leaves
/// its points out.
pub fn rebuild_terrain(
    header: &Header,
    recording: Recording<'_>,
    settings: &MapSettings,
) -> Result<PreparedMap, MapError> {
    let mut survey = GroundSurvey::new(header)?;
    let store = settings.cache_dir.as_deref().map(|dir| {
        dir.join(GROUND_FOLDER)
            .join(format!("{}.ground", map_key(header)))
    });
    if let Some(bytes) = store.as_deref().and_then(read_store) {
        // A damaged file is replaced below.
        let _ = survey.add_saved(&bytes);
    }
    let saved = survey.len();
    let path = match recording {
        Recording::File(path) => {
            survey.add_recording(path, None)?;
            Some(path)
        }
        Recording::Memory(bytes, path) => {
            survey.add_bytes(bytes)?;
            path
        }
    };
    for other in path.map_or_default(|path| others(header, path)) {
        let _ = survey.add_recording(&other, Some(START_MS));
    }
    if let Some(store) = store
        && survey.len() != saved
    {
        write_store(&store, &survey);
    }
    survey.build()
}

/// Other recordings of the same map in the folder of `demo`, by name.
fn others(header: &Header, demo: &Path) -> Vec<PathBuf> {
    let folder = match demo.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let key = map_key(header);
    let mut demos: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("dem"))
        })
        .take(MAX_HEADERS)
        .collect();
    demos.sort_unstable();
    demos
        .into_iter()
        .filter(|path| {
            !same_file(path, demo) && read_header(path).is_ok_and(|other| map_key(&other) == key)
        })
        .take(MAX_OTHERS)
        .collect()
}

fn read_store(path: &Path) -> Option<Vec<u8>> {
    let size = std::fs::metadata(path).ok()?.len();
    (size <= MAX_GROUND_BYTES)
        .then(|| std::fs::read(path).ok())
        .flatten()
}

/// Keep the points for the next recording. A failed write only loses that.
fn write_store(path: &Path, survey: &GroundSurvey) {
    if let Some(folder) = path.parent()
        && std::fs::create_dir_all(folder).is_ok()
    {
        let _ = write_atomic(path, &survey.to_bytes());
    }
}

#[cfg(test)]
mod tests;
