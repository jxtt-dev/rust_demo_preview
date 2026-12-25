//! Map cache shared across export threads.
//!
//! Finds each map one time through the assets crate, then bakes terrain and
//! decor with core. A demo without a map gets approximate terrain from its own
//! recording and the other local recordings of the same map.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;

use demo_parser_assets::map::{
    MapFetchError, MapSettings, Recording, ResolvedMap, keep_copy, needs_copy, rebuild_terrain,
    resolve,
};
use demo_parser_core::demo::Header;
use demo_parser_core::terrain::{MapError, PreparedMap, map_key, prepare};

/// A baked map with the file that it came from.
#[derive(Debug, Clone)]
pub(crate) struct LoadedMap {
    pub(crate) prepared: Arc<PreparedMap>,
    pub(crate) file: ResolvedMap,
}

/// One lookup-and-bake result shared by every thread with the same key.
type Slot = Arc<OnceLock<Result<LoadedMap, MapFetchError>>>;

/// Everything that decides which file a lookup returns.
type Key = (Option<PathBuf>, Vec<PathBuf>, Option<PathBuf>, String);

/// Copy of a map into the cache on its own thread.
type Copying = JoinHandle<Result<Option<PathBuf>, MapFetchError>>;

/// Thread-safe cache sharing one lookup and bake per map key.
#[derive(Debug, Default)]
pub(crate) struct MapStore {
    inner: Mutex<HashMap<Key, Slot>>,
    copies: Mutex<Vec<Copying>>,
}

fn load(header: &Header, settings: &MapSettings) -> Result<LoadedMap, MapFetchError> {
    let file = resolve(header, settings)?;
    let prepared = prepare(header, &file.path)?;
    if prepared.terrain.heights.is_empty() {
        return Err(MapError::Terrain("terrain preparation produced no height data").into());
    }
    Ok(LoadedMap {
        prepared: Arc::new(prepared),
        file,
    })
}

impl MapStore {
    /// Fetch a cached map or build it exactly once per key.
    pub(crate) fn get(
        &self,
        header: &Header,
        settings: &MapSettings,
    ) -> Result<LoadedMap, MapFetchError> {
        let key = (
            settings.map_path.clone(),
            settings.maps_dirs.clone(),
            settings.demo_maps_dir.clone(),
            map_key(header),
        );
        let slot = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            Arc::clone(guard.entry(key).or_default())
        };
        slot.get_or_init(|| {
            let loaded = load(header, settings)?;
            self.keep(header, &loaded.file, settings);
            Ok(loaded)
        })
        .clone()
    }

    /// Copy a map of the game into the cache while the export goes on.
    fn keep(&self, header: &Header, file: &ResolvedMap, settings: &MapSettings) {
        if !needs_copy(file, settings) {
            return;
        }
        let (header, file, settings) = (header.clone(), file.clone(), settings.clone());
        let copying = std::thread::spawn(move || {
            keep_copy(&header, &file, &settings, &AtomicBool::new(false))
        });
        self.copies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(copying);
    }

    /// Wait for the copies and return one note per copy.
    pub(crate) fn finish_copies(&self) -> Vec<String> {
        let copies =
            std::mem::take(&mut *self.copies.lock().unwrap_or_else(PoisonError::into_inner));
        copies
            .into_iter()
            .filter_map(|copying| match copying.join() {
                Ok(Ok(None)) => None,
                Ok(Ok(Some(path))) => Some(format!("kept a copy of the map: {}", path.display())),
                Ok(Err(error)) => Some(format!("no copy of the map was kept: {error}")),
                Err(_) => Some("no copy of the map was kept: the copy failed".to_owned()),
            })
            .collect()
    }
}

/// Approximate terrain for a demo without a map, or the reason why the
/// recording cannot give one.
pub(crate) fn approximate(
    recording: Recording<'_>,
    header: &Header,
    settings: &MapSettings,
) -> Result<Arc<PreparedMap>, MapError> {
    rebuild_terrain(header, recording, settings).map(Arc::new)
}
