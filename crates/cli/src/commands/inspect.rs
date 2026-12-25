//! Inspect subcommand: validate and describe a replay archive.
//!
//! `run_inspect` opens the archive, validates it, and prints pretty JSON.

use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use demo_parser_core::replay::{ReplayArchive, is_pack};

use crate::output::OutputTarget;
use crate::progress::Progress;

/// Run the inspect subcommand.
pub(crate) fn run_inspect(input: &Path, output: Option<&Path>, reporter: &Progress) -> Result<()> {
    let started = Instant::now();
    let target = OutputTarget::resolve(output, 1, true)?;
    if is_pack(input) {
        let facts = super::pack::describe(input, reporter)?;
        return super::run_value(input, &target, &facts, reporter, "inspect", started);
    }
    super::require_replay(input, "inspect")?;
    reporter.line("validating archive...");
    let inspected = ReplayArchive::open(input)?.inspect()?;
    reporter.line("validation OK");
    super::run_value(input, &target, &inspected, reporter, "inspect", started)
}
