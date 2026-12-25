//! Models and textures straight from an installed game.
//!
//! Nothing is copied to disk: the game files are read when the viewer asks. An
//! update of the game replaces them, so every answer is checked against the state
//! of the files afterwards, and the files are opened again when they changed.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use demo_parser_gamefiles::{GameAssets, GameFilesError, Model};

use crate::describe;
use crate::viewer::local_catalog;

/// Times that a request starts over because the game files changed meanwhile.
const ATTEMPTS: usize = 3;
/// Most threads that check prefabs for the catalog.
const MAX_THREADS: usize = 8;

/// The models of one state of a game install.
pub struct LocalModels {
    game: GameAssets,
    /// Empty until the first request, which holds the lock while it works.
    catalog: Mutex<Option<Vec<u8>>>,
}

impl LocalModels {
    /// Open the asset store in a game folder.
    pub fn open(root: &Path) -> Result<Self, GameFilesError> {
        Ok(Self {
            game: GameAssets::open(root)?,
            catalog: Mutex::default(),
        })
    }

    /// Number of prefabs in the store.
    pub fn prefab_count(&self) -> usize {
        self.game.prefabs().count()
    }

    /// Which of these prefabs have something to show. One that cannot be read
    /// counts, so that its error shows up later.
    fn draws(&self, prefabs: &[String]) -> Vec<bool> {
        let threads = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(MAX_THREADS);
        let share = prefabs.len().div_ceil(threads).max(1);
        let check = |prefab: &String| self.game.draws(prefab).unwrap_or(true);
        std::thread::scope(|scope| {
            let workers: Vec<_> = prefabs
                .chunks(share)
                .map(|part| {
                    let worker = scope.spawn(move || part.iter().map(check).collect());
                    (part.len(), worker)
                })
                .collect();
            workers
                .into_iter()
                .flat_map(|(count, worker)| worker.join().unwrap_or_else(|_| vec![true; count]))
                .collect()
        })
    }
}

/// Why a local model or texture is not available.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LocalError {
    /// No game folder is set, or it has no asset store.
    #[error("no game files are in use")]
    Off,
    /// The game files do not have it, or it draws nothing.
    #[error("{0}")]
    Absent(GameFilesError),
    /// The game files could not be read.
    #[error("{0}")]
    Failed(String),
}

impl From<GameFilesError> for LocalError {
    fn from(error: GameFilesError) -> Self {
        match error {
            GameFilesError::Missing | GameFilesError::Empty => Self::Absent(error),
            error => Self::Failed(describe(&error)),
        }
    }
}

#[derive(Default)]
struct State {
    root: Option<PathBuf>,
    open: Option<Arc<LocalModels>>,
}

/// The game folder that supplies models, opened on first use.
///
/// Requests run side by side: the lock is only held while the store opens.
#[derive(Default)]
pub struct LocalSource {
    state: Mutex<State>,
}

impl LocalSource {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Use another game folder, or none.
    pub fn set_root(&self, root: Option<PathBuf>) {
        let mut state = self.state();
        if state.root != root {
            *state = State { root, open: None };
        }
    }

    /// Close the game files. The next request opens them again.
    pub fn close(&self) {
        self.state().open = None;
    }

    fn models(&self) -> Result<Arc<LocalModels>, LocalError> {
        let mut state = self.state();
        if let Some(models) = &state.open {
            return Ok(Arc::clone(models));
        }
        let root = state.root.as_deref().ok_or(LocalError::Off)?;
        let models = Arc::new(LocalModels::open(root)?);
        state.open = Some(Arc::clone(&models));
        Ok(models)
    }

    /// Run a request, again when the game was updated in the middle of it.
    fn ask<T>(
        &self,
        request: impl Fn(&LocalModels) -> Result<T, LocalError>,
    ) -> Result<T, LocalError> {
        for _ in 0..ATTEMPTS {
            let models = self.models()?;
            let answer = request(&models);
            if models.game.is_current() {
                return answer;
            }
            let mut state = self.state();
            if state
                .open
                .as_ref()
                .is_some_and(|open| Arc::ptr_eq(open, &models))
            {
                state.open = None;
            }
        }
        Err(LocalError::Failed(
            "the game files are being updated".to_owned(),
        ))
    }

    /// Catalog JSON of the local models.
    pub fn catalog(&self) -> Result<Vec<u8>, LocalError> {
        self.ask(|models| {
            let mut known = models
                .catalog
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(catalog) = &*known {
                return Ok(catalog.clone());
            }
            let draws = |prefabs: &[String]| models.draws(prefabs);
            let catalog = local_catalog(models.game.prefabs(), models.game.stamp(), draws)
                .map_err(|error| LocalError::Failed(describe(&error)))?;
            Ok(known.insert(catalog).clone())
        })
    }

    /// A model by its prefab path without the extension, without the detail levels
    /// finer than number `finest`.
    pub fn model(&self, name: &str, finest: usize) -> Result<Model, LocalError> {
        let prefab = format!("{name}.prefab");
        self.ask(|models| Ok(models.game.model(&prefab, finest)?))
    }

    /// A texture by the name that a model gives, without mips above `limit` pixels.
    pub fn texture(&self, name: &str, limit: u32) -> Result<Vec<u8>, LocalError> {
        self.ask(|models| Ok(models.game.texture(name, limit)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_without_a_store_answers_with_an_error() {
        let source = LocalSource::default();
        assert!(matches!(source.catalog(), Err(LocalError::Off)));
        let dir = tempfile::tempdir().expect("tempdir");
        source.set_root(Some(dir.path().to_path_buf()));
        let error = source.model("a", 0).expect_err("no store");
        assert!(matches!(error, LocalError::Failed(_)), "{error}");
        assert!(error.to_string().contains("no asset store"), "{error}");
    }
}
