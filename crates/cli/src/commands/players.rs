//! Players subcommand: the players seen in a demo or replay.
//!
//! `run_players` lists them from a `.dem` file or an archive.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use demo_parser_core::replay::{for_each_player, is_replay};

use crate::batch::{BatchOptions, resolve_inputs, run_stream};
use crate::output::OutputTarget;

/// Stream players for one input into an in-memory JSON document.
///
/// Returns the text, the player count, and the decoder warnings.
fn render_players(input: &Path, at_ms: Option<u64>) -> Result<(String, usize, Vec<String>)> {
    if at_ms.is_some() && !is_replay(input)? {
        return Err(anyhow!(
            "players --at requires a replay archive: {}",
            input.display()
        ));
    }
    let mut players = Vec::new();
    let warnings = for_each_player(input, at_ms, &mut |entry| players.push(entry.clone()))?;
    let count = players.len();
    let document = serde_json::json!({ "players": players });
    let mut text = serde_json::to_string(&document)?;
    text.push('\n');
    Ok((text, count, warnings))
}

/// Run the players subcommand.
///
/// `--at` needs one replay archive, so it is rejected for several inputs.
pub(crate) fn run_players(
    inputs: &[PathBuf],
    output: Option<&Path>,
    at_ms: Option<u64>,
    batch: &BatchOptions<'_>,
) -> Result<i32> {
    let resolved = resolve_inputs(inputs)?;
    if at_ms.is_some() && resolved.len() > 1 {
        return Err(anyhow!("players --at requires a single replay archive"));
    }
    let target = OutputTarget::resolve(output, resolved.len(), true)?;
    run_stream(
        &resolved,
        &target,
        batch,
        "player(s)",
        |input| render_players(input, at_ms),
        "-players.json",
    )
}
