//! Map cache shared across export threads.
//!
//! Resolves each map key one time through the assets downloader, then bakes
//! terrain and decor with core.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use demo_parser_assets::map::MapFetchError;
use demo_parser_core::demo::Header;
use demo_parser_core::terrain::{PreparedMap, map_key, prepare};

/// One resolve-and-bake result shared by every thread with the same key.
type Slot = Arc<OnceLock<Result<Arc<PreparedMap>, MapFetchError>>>;

/// Thread-safe cache sharing one resolve and bake per map key.
#[derive(Debug, Default)]
pub(crate) struct MapStore {
    /// One slot per explicit map path and map key.
    inner: Mutex<HashMap<(Option<PathBuf>, String), Slot>>,
}

impl MapStore {
    /// Fetch a cached prepared map or build it exactly once per key.
    pub(crate) fn get(
        &self,
        header: &Header,
        map_path: Option<&Path>,
        cache_dir: Option<&Path>,
        allow_download: bool,
    ) -> Result<Arc<PreparedMap>, MapFetchError> {
        let key: (Option<PathBuf>, String) = (map_path.map(Path::to_path_buf), map_key(header));
        let slot = {
            let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            Arc::clone(guard.entry(key).or_default())
        };
        let prepared = slot.get_or_init(|| {
            let resolved =
                demo_parser_assets::map::resolve_map(header, map_path, cache_dir, allow_download)?;
            Ok(prepare(header, &resolved).map(Arc::new)?)
        });
        match prepared {
            Ok(value) => Ok(Arc::clone(value)),
            Err(error) => Err(error.clone()),
        }
    }
}
