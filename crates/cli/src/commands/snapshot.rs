//! Snapshot subcommand: time-correct state at a target time.
//!
//! `run_snapshot` restores the world at `--at` and prints pretty JSON.

use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use demo_parser_core::replay::ReplayArchive;

use crate::output::OutputTarget;
use crate::progress::{Progress, clock};

/// Run the snapshot subcommand.
pub(crate) fn run_snapshot(
    input: &Path,
    at: u64,
    output: Option<&Path>,
    reporter: &Progress,
) -> Result<()> {
    let started = Instant::now();
    super::require_replay(input, "snapshot")?;
    let target = OutputTarget::resolve(output, 1, true)?;
    reporter.line(&format!("snapshot at {}...", clock(at)));
    let snapshot = ReplayArchive::open(input)?.snapshot(at)?;
    super::run_value(input, &target, &snapshot, reporter, "snapshot", started)
}
