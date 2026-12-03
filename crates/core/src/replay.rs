//! Replay archives: open, validate, query, and export.
//!
//! [`ReplayArchive::open`] checks the archive structure and the manifest only.
//! [`ReplayArchive::validate`] also replays the timeline and compares the
//! checkpoints, auxiliary logs, player catalog, and terrain.
//! [`export_demo_to_replay`] builds an archive from a demo.
mod archive;
mod driver;
mod error;
mod export;
mod paths;
mod players;
mod zip;

pub use crate::state::Snapshot;
pub use archive::ReplayArchive;
pub use archive::{for_each_chat, for_each_player, is_replay};
pub use error::{ArchiveError, PipelineError, QueryError, ReplayError};
pub use export::{ExportProgress, ExportSummary, export_demo_to_replay};
