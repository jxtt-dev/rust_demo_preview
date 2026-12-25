//! Read-only access to the models and textures of an installed Rust client.
//!
//! The client that Facepunch ships since December 2026 keeps its assets in one
//! index file and a folder of shards. This crate reads them where they are,
//! without a copy on disk, and turns a prefab into one file that the viewer draws
//! as it is. Textures keep the compressed blocks of the game.
//!
//! The formats are documented in `docs/game-files.md`. Every file starts with a
//! version number, and a version that this crate does not know is refused, so a
//! game update leads to an error and never to a wrong picture. All offsets and
//! sizes are checked: the files are treated as untrusted input.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

mod bytes;
mod chain;
mod error;
mod graph;
mod material;
mod matrix;
mod mesh;
mod model;
mod scene;
mod seen;
mod store;
mod texture;

pub use error::GameFilesError;
pub use model::{Detail, Model};

use crate::error::Result;
use crate::material::{Look, Material};
use crate::store::{Entry, Guid, Kind, Store};
use crate::texture::Texture;

/// Folder of the asset store inside a game install.
pub const CONTENT_FOLDER: &str = "data/content";
/// File inside [`CONTENT_FOLDER`] that marks an asset store.
pub const INDEX_FILE: &str = "client.fpack";
/// Largest texture side that [`GameAssets::texture`] returns.
pub const MAX_TEXTURE_SIDE: u32 = 4096;

/// The assets of one game install.
pub struct GameAssets {
    store: Store,
    /// Prefabs by lowercase path.
    prefabs: HashMap<String, Entry>,
    /// Detail level chains by number.
    chains: HashMap<i64, Entry>,
    /// Materials that were already read. `None` marks one that shows nothing.
    looks: Mutex<HashMap<Guid, Option<Arc<Look>>>>,
}

impl GameAssets {
    /// Open the asset store of a game install.
    pub fn open(install: &Path) -> Result<Self> {
        let mut store = Store::open(&install.join(CONTENT_FOLDER))?;
        let scan = store.scan()?;
        Ok(Self {
            prefabs: scan
                .prefabs
                .into_iter()
                .map(|(path, entry)| (path.to_lowercase(), entry))
                .collect(),
            chains: scan.chains,
            looks: Mutex::new(HashMap::new()),
            store,
        })
    }

    /// Text that changes with every update of the game files.
    pub fn stamp(&self) -> &str {
        self.store.stamp()
    }

    /// True until the game replaces its files.
    pub fn is_current(&self) -> bool {
        self.store.is_current()
    }

    /// Lowercase paths of all prefabs, such as `assets/prefabs/npc/bear/bear.prefab`.
    pub fn prefabs(&self) -> impl Iterator<Item = &str> {
        self.prefabs.keys().map(String::as_str)
    }

    /// False when a prefab, named by its lowercase path, has nothing to show. This
    /// is much cheaper than building its model.
    pub fn draws(&self, prefab: &str) -> Result<bool> {
        let entry = self.prefabs.get(prefab).ok_or(GameFilesError::Missing)?;
        model::draws(self, entry)
    }

    /// Build the model of a prefab, named by its lowercase path, without the detail
    /// levels finer than number `finest`. Zero gives all of them.
    pub fn model(&self, prefab: &str, finest: usize) -> Result<Model> {
        let entry = self.prefabs.get(prefab).ok_or(GameFilesError::Missing)?;
        model::build(self, prefab, entry, finest)
    }

    /// The texture file for a name that a model lists, without the mips that are
    /// larger than `limit` pixels.
    pub fn texture(&self, name: &str, limit: u32) -> Result<Vec<u8>> {
        let (guid, srgb) = texture::parse_id(name).ok_or(GameFilesError::Missing)?;
        Texture::find(&self.store, &guid)?
            .ok_or(GameFilesError::Missing)?
            .encode(&self.store, srgb, limit.min(MAX_TEXTURE_SIDE))
    }

    /// How a material looks, or `None` when it shows nothing.
    fn look(&self, guid: &Guid) -> Result<Option<Arc<Look>>> {
        let known = || self.looks.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(look) = known().get(guid) {
            return Ok(look.clone());
        }
        let look = match self.store.find_kind(guid, Kind::Material)? {
            None => Some(Look::unknown()),
            Some(entry) => Material::parse(&self.store.read(&entry)?)?.look(|guid, srgb| {
                Ok(Texture::find(&self.store, guid)?.map(|texture| texture.reference(srgb)))
            })?,
        }
        .map(Arc::new);
        known().insert(*guid, look.clone());
        Ok(look)
    }
}
