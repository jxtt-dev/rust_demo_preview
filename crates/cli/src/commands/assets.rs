//! Assets subcommand: viewer fetch and metadata verification.
//!
//! `run_assets_fetch` downloads models. `run_verify_metadata` checks the pinned
//! Carbon snapshots and writes them into the output folder.

use std::path::Path;

use anyhow::Result;
use demo_parser_assets::{fetch_assets, verify_metadata};

use crate::output::print_stdout;
use crate::progress::Progress;

/// Run the assets fetch subcommand.
pub(crate) fn run_assets_fetch(out: &Path, progress: &Progress) -> Result<()> {
    let summary = fetch_assets(
        out,
        &|fraction| {
            progress.export_progress(fraction, &|| format!("assets {:.0}%", fraction * 100.0));
        },
        &|message| progress.line(message),
    )?;
    print_stdout(
        &serde_json::json!({
            "models": summary.models,
            "downloaded": summary.downloaded,
            "skipped": summary.skipped,
            "bytes": summary.bytes,
        })
        .to_string(),
    )
}

/// Verify the pinned metadata snapshots and write them into `out`.
pub(crate) fn run_verify_metadata(out: &Path, progress: &Progress) -> Result<()> {
    verify_metadata(out, &|message| progress.line(message))?;
    print_stdout(
        &serde_json::json!({
            "out": out.to_string_lossy(),
        })
        .to_string(),
    )
}
