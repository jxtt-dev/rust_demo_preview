//! Replay archives: open, validate, query, and export.
//!
//! [`ReplayArchive::open`] checks the archive structure and the manifest only.
//! [`ReplayArchive::validate`] also replays the timeline and compares the
//! checkpoints, auxiliary logs, player catalog, and terrain.
//! [`export_demo_to_replay`] builds an archive from a demo.
//! [`LiveReplay`] plays a demo without an archive.
//! [`pack_demo`] stores a demo in one small file, and [`PackFile`] reads it.
mod archive;
mod driver;
mod error;
mod export;
mod pack;
mod paths;
mod players;
mod zip;

pub use crate::state::Snapshot;
pub use archive::ReplayArchive;
pub use archive::{for_each_chat, for_each_player, is_replay};
pub use error::{ArchiveError, PipelineError, QueryError, ReplayError};
pub use export::{
    ExportProgress, ExportSummary, LiveReplay, LiveTerrain, LiveTerrainPart, export_demo_to_replay,
};
pub use pack::{PackContents, PackFile, PackSummary, PackedDemo, Restored, is_pack, pack_demo};
