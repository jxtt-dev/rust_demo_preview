//! Subcommand dispatch and shared result output.
//!
//! `execute` routes each `Commands` variant. Errors travel to the caller, so
//! `run_from_args` reports them in one place.

mod assets;
mod chat;
mod export;
mod inspect;
mod map;
mod players;
mod snapshot;
mod trim;

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use demo_parser_core::replay::is_replay;
use serde::Serialize;

use crate::args::{AssetsCommands, Cli, Commands, ProgressArgs};
use crate::batch::BatchOptions;
use crate::commands::export::ExportOptions;
use crate::output::{OutputTarget, ensure_distinct_files, write_file, write_stdout};
use crate::progress::Progress;

/// Serialize one command result as pretty JSON to `target`.
///
/// The same-file guard runs before the write, so a command cannot replace its
/// input file.
pub(crate) fn run_value<T: Serialize>(
    input: &Path,
    target: &OutputTarget,
    value: &T,
    progress: &Progress,
    name: &str,
    started: Instant,
) -> Result<()> {
    let mut text = serde_json::to_string_pretty(value).context("encode value")?;
    text.push('\n');
    match target {
        OutputTarget::Stdout => write_stdout(&text)?,
        OutputTarget::File(path) => {
            ensure_distinct_files(input, Some(path))?;
            write_file(path, &text)?;
        }
        OutputTarget::Directory(dir) => {
            return Err(anyhow!(
                "--output must be a file, not a folder: {}",
                dir.display()
            ));
        }
    }
    progress.line(&format!(
        "{name} complete in {:.1} s",
        started.elapsed().as_secs_f64()
    ));
    Ok(())
}

/// Fail when `input` is not a readable replay archive.
pub(crate) fn require_replay(input: &Path, command: &str) -> Result<()> {
    if !input.is_file() {
        return Err(anyhow!("file not found: {}", input.display()));
    }
    if !is_replay(input)? {
        return Err(anyhow!(
            "{command} requires a replay archive: {}",
            input.display()
        ));
    }
    Ok(())
}

/// Export input paths and flags shared by single and batch mode.
fn export_options<'a>(
    map: Option<&'a PathBuf>,
    cache_dir: Option<&'a PathBuf>,
    allow_download: bool,
    voice_dir: Option<&'a PathBuf>,
) -> ExportOptions<'a> {
    ExportOptions {
        map: map.map(PathBuf::as_path),
        cache_dir: cache_dir.map(PathBuf::as_path),
        allow_download,
        voice_dir: voice_dir.map(PathBuf::as_path),
    }
}

/// Build one batch reporter and pass it to `run`.
fn with_batch<R>(
    jobs: Option<usize>,
    reporting: &ProgressArgs,
    run: impl FnOnce(&BatchOptions<'_>) -> R,
) -> R {
    let reporter = reporting.reporter();
    run(&BatchOptions {
        jobs,
        progress: &reporter,
    })
}

/// Execute the parsed command line and return an exit code.
pub(crate) fn execute(cli: &Cli) -> Result<i32> {
    match &cli.command {
        Commands::Export {
            input,
            output,
            map,
            cache_dir,
            allow_download,
            export_voice,
            jobs,
            reporting,
        } => with_batch(*jobs, reporting, |batch| {
            let options = export_options(
                map.as_ref(),
                cache_dir.as_ref(),
                *allow_download,
                export_voice.as_ref(),
            );
            export::run_export(input, output, &options, batch)
        }),
        Commands::Players {
            input,
            output,
            at,
            jobs,
            reporting,
        } => with_batch(*jobs, reporting, |batch| {
            players::run_players(input, output.as_deref(), *at, batch)
        }),
        Commands::Chat {
            input,
            output,
            from,
            to,
            include_end,
            jobs,
            reporting,
        } => with_batch(*jobs, reporting, |batch| {
            chat::run_chat(input, output.as_deref(), *from, *to, *include_end, batch)
        }),
        Commands::Snapshot {
            input,
            at,
            output,
            reporting,
        } => {
            snapshot::run_snapshot(input, *at, output.as_deref(), &reporting.reporter()).map(|()| 0)
        }
        Commands::Inspect {
            input,
            output,
            reporting,
        } => inspect::run_inspect(input, output.as_deref(), &reporting.reporter()).map(|()| 0),
        Commands::Map {
            input,
            cache_dir,
            allow_download,
            reporting,
        } => map::run_map(input, cache_dir, *allow_download, &reporting.reporter()).map(|()| 0),
        Commands::Trim {
            input,
            output,
            start,
            end,
            style,
            reporting,
        } => trim::run_trim(
            input,
            output.as_deref(),
            *start,
            *end,
            *style,
            &reporting.reporter(),
        )
        .map(|()| 0),
        Commands::Assets { command } => execute_assets(command),
    }
}

fn execute_assets(command: &AssetsCommands) -> Result<i32> {
    match command {
        AssetsCommands::Fetch { out, reporting } => {
            assets::run_assets_fetch(out, &reporting.reporter()).map(|()| 0)
        }
        AssetsCommands::VerifyMetadata { out, reporting } => {
            assets::run_verify_metadata(out, &reporting.reporter()).map(|()| 0)
        }
    }
}
