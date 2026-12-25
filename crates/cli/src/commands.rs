//! Subcommand dispatch and shared result output.
//!
//! `execute` routes each `Commands` variant. Errors travel to the caller, so
//! `run_from_args` reports them in one place.

mod assets;
mod chat;
mod export;
mod inspect;
mod map;
mod pack;
mod players;
mod snapshot;
mod trim;

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use demo_parser_assets::map::MapSettings;
use demo_parser_assets::{RustFolder, inspect_rust_folder};
use demo_parser_core::replay::{is_pack, is_replay};
use serde::Serialize;

use crate::args::{AssetsCommands, Cli, Commands, MapFolderArgs, ProgressArgs};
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
    if is_pack(input) {
        return Err(anyhow!(
            "{command} cannot read a .rustpack file; export the demo with --format rustreplay: {}",
            input.display()
        ));
    }
    if !is_replay(input)? {
        return Err(anyhow!(
            "{command} requires a replay archive: {}",
            input.display()
        ));
    }
    Ok(())
}

/// Map lookup settings and the Rust client from the command-line flags.
fn map_settings(
    map: Option<&PathBuf>,
    cache_dir: Option<&PathBuf>,
    allow_download: bool,
    folders: &MapFolderArgs,
) -> Result<(MapSettings, Option<RustFolder>)> {
    let client = folders.rust_dir.as_deref().map(inspect_rust_folder);
    let client = client.transpose()?;
    let client_maps = client.as_ref().and_then(|client| client.maps.clone());
    let settings = MapSettings {
        map_path: map.cloned(),
        cache_dir: cache_dir.cloned(),
        maps_dirs: folders
            .maps_dirs
            .iter()
            .cloned()
            .chain(client_maps)
            .collect(),
        detect_installs: !folders.no_game_maps,
        allow_download,
        ..MapSettings::default()
    };
    Ok((settings, client))
}

/// Demo path of an input: a relative one that does not exist is in the client.
fn demo_input(input: &Path, client: Option<&RustFolder>) -> PathBuf {
    match client.and_then(|client| client.demos.as_deref()) {
        Some(demos) if input.is_relative() && !input.exists() => demos.join(input),
        _ => input.to_path_buf(),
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
#[expect(clippy::too_many_lines, reason = "one short arm for each subcommand")]
pub(crate) fn execute(cli: &Cli) -> Result<i32> {
    match &cli.command {
        Commands::Export {
            input,
            input_list,
            output,
            format,
            contents,
            overwrite,
            map,
            cache_dir,
            allow_download,
            folders,
            keep_maps,
            require_map,
            export_voice,
            jobs,
            reporting,
        } => with_batch(*jobs, reporting, |batch| {
            let (mut maps, client) =
                map_settings(map.as_ref(), cache_dir.as_ref(), *allow_download, folders)?;
            maps.keep_copies = keep_maps.unwrap_or(cache_dir.is_some());
            let input: Vec<PathBuf> = input
                .iter()
                .map(|input| demo_input(input, client.as_ref()))
                .collect();
            let options = ExportOptions {
                format: format.unwrap_or_else(|| export::format_of(output, export_voice.is_some())),
                contents: *contents,
                overwrite: *overwrite,
                maps: &maps,
                require_map: *require_map,
                voice_dir: export_voice.as_deref(),
            };
            let listed = input_list.as_deref().map(export::read_list).transpose()?;
            let input = listed.as_deref().unwrap_or(&input);
            export::run_export(input, output, &options, batch)
        }),
        Commands::Restore {
            input,
            output,
            jobs,
            reporting,
        } => with_batch(*jobs, reporting, |batch| {
            pack::run_restore(input, output.as_deref(), batch)
        }),
        Commands::Verify { input, reporting } => {
            with_batch(Some(1), reporting, |batch| pack::run_verify(input, batch))
        }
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
            folders,
            reporting,
        } => {
            let (maps, client) = map_settings(None, Some(cache_dir), *allow_download, folders)?;
            let input = demo_input(input, client.as_ref());
            map::run_map(&input, cache_dir, &maps, &reporting.reporter()).map(|()| 0)
        }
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
        AssetsCommands::Client { folder, .. } => assets::run_client(folder.as_deref()).map(|()| 0),
        AssetsCommands::VerifyMetadata { out, reporting } => {
            assets::run_verify_metadata(out, &reporting.reporter()).map(|()| 0)
        }
    }
}
