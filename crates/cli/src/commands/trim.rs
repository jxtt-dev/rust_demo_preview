//! Trim subcommand: trim a demo to a time window.
//!
//! `run_trim` validates the window, resolves the destination, then writes the
//! trim summary as JSON.

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use demo_parser_core::demo::read_header;
use demo_parser_core::trim::{TrimRequest, TrimStyle, default_trim_output, trim_demo, trim_window};

use crate::args::StyleArg;
use crate::output::{OutputTarget, ensure_distinct_files, print_stdout};
use crate::progress::{Progress, clock};

/// Run the trim subcommand.
///
/// `-o -` names the file `-`. An existing folder uses the default trim name
/// inside that folder. An omitted `-o` uses the default trim name next to the
/// input.
pub(crate) fn run_trim(
    input: &Path,
    output: Option<&Path>,
    start_ms: u64,
    end_ms: Option<u64>,
    style: StyleArg,
    progress: &Progress,
) -> Result<()> {
    let parsed = match style {
        StyleArg::Synthetic => TrimStyle::Synthetic,
        StyleArg::Simple => TrimStyle::Simple,
    };
    let start_i64 = i64::try_from(start_ms).context("start out of range")?;
    let end_i64 = end_ms
        .map(|value| i64::try_from(value).context("end out of range"))
        .transpose()?;
    let header = read_header(input)?;
    let window = trim_window(start_i64, end_i64, header.duration_ms)?;
    let target = match output {
        Some(path) => OutputTarget::resolve(Some(path), 1, false)?,
        None => OutputTarget::File(default_trim_output(
            None,
            input,
            window.start_ms,
            window.end_ms,
            parsed,
        )),
    };
    let destination = match target {
        OutputTarget::File(path) => path,
        OutputTarget::Directory(dir) => {
            default_trim_output(Some(&dir), input, window.start_ms, window.end_ms, parsed)
        }
        OutputTarget::Stdout => return Err(anyhow!("trim does not write standard output")),
    };
    ensure_distinct_files(input, Some(&destination))?;
    if destination.is_file() {
        progress.warn(&format!("overwriting {}", destination.display()));
    }
    let summary = trim_demo(
        TrimRequest {
            input,
            output: &destination,
            start_ms: start_i64,
            end_ms: end_i64,
            style: parsed,
        },
        Some(&mut |fraction: f64, ordinal: u64, t_ms: u64| {
            progress.export_progress(fraction, &|| {
                format!(
                    "trim record {}; t {}",
                    ordinal.saturating_add(1),
                    clock(t_ms)
                )
            });
        }),
        Some(&mut |message: &str| {
            progress.line(message);
        }),
    )?;
    print_stdout(&serde_json::to_string(&summary).context("encode trim summary")?)
}
