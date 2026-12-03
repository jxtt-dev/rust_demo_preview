//! Chat subcommand: chat log from demo or replay.
//!
//! `run_chat` reads a `.dem` file or a replay archive and writes JSONL.

use std::path::{Path, PathBuf};

use anyhow::Result;
use demo_parser_core::replay::for_each_chat;

use crate::batch::{BatchOptions, resolve_inputs, run_stream};
use crate::output::OutputTarget;

/// Stream chat for one input into JSON Lines text.
///
/// Returns the text, the record count, and the decoder warnings.
fn render_chat(
    input: &Path,
    from_ms: u64,
    to_ms: Option<u64>,
    include_end: bool,
) -> Result<(String, usize, Vec<String>)> {
    let mut text = String::new();
    let mut count = 0_usize;
    let mut encode_error: Option<serde_json::Error> = None;
    let warnings = for_each_chat(input, from_ms, to_ms, include_end, &mut |event| {
        if encode_error.is_some() {
            return;
        }
        match serde_json::to_string(event) {
            Ok(mut line) => {
                line.push('\n');
                text.push_str(&line);
                count += 1;
            }
            Err(error) => encode_error = Some(error),
        }
    })?;
    if let Some(error) = encode_error {
        return Err(error.into());
    }
    Ok((text, count, warnings))
}

/// Run the chat subcommand.
pub(crate) fn run_chat(
    inputs: &[PathBuf],
    output: Option<&Path>,
    from_ms: u64,
    to_ms: Option<u64>,
    include_end: bool,
    batch: &BatchOptions<'_>,
) -> Result<i32> {
    let resolved = resolve_inputs(inputs)?;
    let target = OutputTarget::resolve(output, resolved.len(), true)?;
    run_stream(
        &resolved,
        &target,
        batch,
        "chat record(s)",
        |input| render_chat(input, from_ms, to_ms, include_end),
        "-chat.jsonl",
    )
}
