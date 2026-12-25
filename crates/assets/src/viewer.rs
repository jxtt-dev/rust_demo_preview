//! Viewer asset fetch, model selection, and check.
//!
//! Downloads pinned GLB models, binds each prefab to its models, and verifies a
//! downloaded asset directory. Buildings bind one model for each grade or skin
//! token, boats bind their pieces, and many prefabs stay unbound.

pub(crate) use crate::prefab::{PrefabEntry, PrefabFile, embedded_prefabs};

mod catalog;
mod check;
mod classify;
mod fetch;
mod local;
mod select;
#[cfg(test)]
mod tests;

pub use check::check_assets;
pub use fetch::fetch_assets;
pub(crate) use local::local_catalog;

/// Summary of one `fetch_assets` run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchSummary {
    /// Number of models recorded in the catalog.
    pub models: usize,
    /// Number of models downloaded (not already cached).
    pub downloaded: usize,
    /// Number of models reused from the local cache.
    pub skipped: usize,
    /// Total model bytes recorded in the catalog.
    pub bytes: u64,
}
