//! Export subcommand: single-file and batch archive writes.
//!
//! `run_export` routes single files to `run_single_export` and multi-file runs
//! to the batch runner. Both print the same JSON shape.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use demo_parser_assets::map::{MapFetchError, MapProof, MapSettings, Recording};
use demo_parser_core::demo::{Header, read_header};
use demo_parser_core::fsutil::same_file;
use demo_parser_core::replay::{ReplayError, export_demo_to_replay, is_pack};
use demo_parser_core::terrain::{PreparedMap, map_key};

use crate::args::{ContentsArg, FormatArg};
use crate::batch::{
    BatchOptions, batch_output, file_stem, reject_duplicate_inputs, reject_duplicates,
    resolve_inputs, run_batch,
};
use crate::maps::{MapStore, approximate};
use crate::output::{OutputTarget, ensure_distinct_files, format_count, print_stdout};
use crate::progress::{Progress, clock, export_json_line};

/// Export inputs shared by the single and batch paths.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExportOptions<'a> {
    pub(crate) format: FormatArg,
    /// What a rustpack file holds.
    pub(crate) contents: ContentsArg,
    /// Convert again although the rustpack file exists.
    pub(crate) overwrite: bool,
    /// Where to look for the map.
    pub(crate) maps: &'a MapSettings,
    /// Fail when no map is found.
    pub(crate) require_map: bool,
    /// Write decoded voice payload bytes into this folder.
    pub(crate) voice_dir: Option<&'a Path>,
}

/// Progress fraction of `input_bytes` reached by `offset`.
#[expect(
    clippy::cast_precision_loss,
    reason = "byte counts below 2^53 convert exactly; the progress ratio needs no integer precision"
)]
fn progress_ratio(offset: u64, input_bytes: u64) -> f64 {
    if input_bytes == 0 {
        0.0
    } else {
        offset as f64 / input_bytes as f64
    }
}

/// True when `path` is `dir` or a file inside it.
///
/// Existing paths compare through their canonical forms, so a case difference
/// or a `..` step does not hide a clash. A missing path falls back to the
/// lexical component check.
fn is_inside(path: &Path, dir: &Path) -> bool {
    match (path.canonicalize(), dir.canonicalize()) {
        (Ok(path), Ok(dir)) => path.starts_with(dir),
        _ => path.starts_with(dir),
    }
}

/// Reject a voice folder that names the output or contains an input or the
/// output.
///
/// The voice writer appends to `<voice>/<speaker>.bin` and
/// `<voice>/index.jsonl`, so an input or the output in that folder would be
/// corrupted.
fn check_voice_dir(voice: &Path, inputs: &[&Path], output: &Path) -> Result<()> {
    let clashes = same_file(voice, output)
        || is_inside(output, voice)
        || inputs.iter().any(|input| is_inside(input, voice));
    if clashes {
        return Err(anyhow!(
            "voice export folder must not contain an input or the output: {}",
            voice.display()
        ));
    }
    Ok(())
}

/// Reject an output that is the input, the map, or the voice folder.
pub(super) fn check_export_paths(
    input: &Path,
    output: &Path,
    options: &ExportOptions<'_>,
) -> Result<()> {
    ensure_distinct_files(input, Some(output))?;
    if let Some(map) = &options.maps.map_path
        && same_file(map, output)
    {
        return Err(anyhow!(
            "map and output must be different files: {}",
            output.display()
        ));
    }
    if let Some(voice) = options.voice_dir {
        check_voice_dir(voice, &[input], output)?;
    }
    Ok(())
}

/// Read one export input, returning its header and byte count.
fn read_export_input(
    input: &Path,
    output: &Path,
    options: &ExportOptions<'_>,
) -> Result<(Header, u64)> {
    check_export_paths(input, output, options)?;
    let header = read_header(input)?;
    if let Some(cache_dir) = &options.maps.cache_dir {
        let cached = cache_dir.join(format!("{}.map", map_key(&header)));
        if same_file(&cached, output) {
            return Err(anyhow!(
                "cached map and output must be different files: {}",
                output.display()
            ));
        }
    }
    let input_bytes = std::fs::metadata(input)
        .with_context(|| format!("read {}", input.display()))?
        .len();
    Ok((header, input_bytes))
}

/// Find and bake the map of one demo.
///
/// A demo without a usable map still exports: with approximate terrain from
/// the recording, or without terrain when the recording has too few plants.
/// Both cases print a warning. `--map` and `--require-map` keep the failure.
pub(super) fn load_terrain(
    input: &Path,
    recording: Recording<'_>,
    output: &Path,
    header: &Header,
    options: &ExportOptions<'_>,
    progress: &Progress,
    store: &MapStore,
) -> Result<Option<Arc<PreparedMap>>, ReplayError> {
    let settings = options.maps.for_demo(input);
    let problem = match store.get(header, &settings) {
        Ok(map) => {
            if same_file(&map.file.path, output) {
                return Err(ReplayError::MapDownload(format!(
                    "map and output must be different files: {}",
                    output.display()
                )));
            }
            progress.line(&format!(
                "map {} (from {}, match: {})",
                map.file.path.display(),
                map.file.source.as_str(),
                map.file.proof.as_str()
            ));
            if map.file.proof == MapProof::Unverified && header.checksum.is_some() {
                progress.warn(&format!(
                    "the objects in {} differ from the checksum in the demo; the terrain can be wrong",
                    map.file.path.display()
                ));
            }
            return Ok(Some(map.prepared));
        }
        Err(error) if options.require_map || settings.map_path.is_some() => {
            return Err(match error {
                MapFetchError::Map(error) => ReplayError::Map(error),
                error => ReplayError::MapDownload(error.to_string()),
            });
        }
        Err(error) => error_chain(&error),
    };
    match approximate(recording, header, &settings) {
        Ok(prepared) => {
            progress.warn(&format!(
                "no map: {problem}; using approximate terrain rebuilt from the recording"
            ));
            Ok(Some(prepared))
        }
        Err(error) => {
            progress.warn(&format!(
                "no map: {problem}; exporting without terrain ({})",
                error_chain(&error)
            ));
            Ok(None)
        }
    }
}

/// Error text with its sources.
pub(super) fn error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// Format of an export without `--format`. Only the archive comes with voice
/// files.
pub(crate) fn format_of(output: &Path, voice: bool) -> FormatArg {
    let archive = output
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("rustreplay"));
    if archive || voice {
        FormatArg::Rustreplay
    } else {
        FormatArg::Rustpack
    }
}

/// Paths of a list file, one per line.
pub(crate) fn read_list(list: &Path) -> Result<Vec<PathBuf>> {
    let text = std::fs::read_to_string(list).with_context(|| format!("read {}", list.display()))?;
    Ok(text
        .lines()
        .filter(|line| !line.is_empty())
        .map(PathBuf::from)
        .collect())
}

/// Run one export and return its standard-output line.
fn run_single_export(
    input: &Path,
    output: &Path,
    index: usize,
    options: &ExportOptions<'_>,
    progress: &Progress,
    store: &MapStore,
) -> Result<String> {
    let (header, input_bytes) = read_export_input(input, output, options)?;
    let started = Instant::now();
    progress.line(&format!(
        "input {} ({} bytes, {})",
        input.display(),
        format_count(input_bytes),
        clock(header.duration_ms)
    ));
    progress.line("preparing terrain...");
    let summary = export_demo_to_replay(
        input,
        output,
        |header| {
            let prepared = load_terrain(
                input,
                Recording::File(input),
                output,
                header,
                options,
                progress,
                store,
            )?;
            if let Some(prepared) = &prepared {
                let (surface, height) = prepared.terrain.surface_size;
                progress.line(&format!(
                    "terrain ready: {surface}x{height} surface, {} warning(s)",
                    prepared.terrain.warnings.len()
                ));
                progress.line(&format!(
                    "decor ready: {} placement(s)",
                    prepared.decor.len()
                ));
            }
            progress.line("writing replay archive and validating...");
            Ok(prepared)
        },
        options.voice_dir,
        Some(&|report| {
            let ratio = progress_ratio(report.offset, input_bytes);
            progress.export_progress(ratio, &|| {
                format!(
                    "export {} records ({:.1}% of input); t {}",
                    format_count(report.ordinal.saturating_add(1)),
                    ratio * 100.0,
                    clock(report.t_ms)
                )
            });
        }),
    )?;
    progress.line(&format!(
        "validated {} events in {:.1} s; wrote {}",
        format_count(summary.events),
        started.elapsed().as_secs_f64(),
        output.display()
    ));
    if let Some(voice) = options.voice_dir {
        progress.line(&format!("voice bytes written to {}", voice.display()));
    }
    Ok(export_json_line(
        &input.to_string_lossy(),
        &output.to_string_lossy(),
        index,
        summary.duration_ms,
        summary.events,
    ))
}

/// Map batch inputs to output files, rejecting duplicates and clashes.
pub(super) fn resolve_batch_outputs(
    resolved: &[PathBuf],
    dir: &Path,
    options: &ExportOptions<'_>,
) -> Result<Vec<PathBuf>> {
    let suffix = match (options.format, options.contents) {
        (FormatArg::Rustreplay, _) => ".rustreplay",
        // Its own name keeps it apart from a file that holds the demo.
        (FormatArg::Rustpack, ContentsArg::Replay) => "-replay.rustpack",
        (FormatArg::Rustpack, _) => ".rustpack",
    };
    let outputs = resolved
        .iter()
        .map(|input| batch_output(dir, input, suffix))
        .collect::<Result<Vec<_>>>()?;
    reject_duplicates(&outputs, "output filenames")?;
    for (input, dest) in resolved.iter().zip(outputs.iter()) {
        check_export_paths(input, dest, options)?;
    }
    if let Some(voice) = options.voice_dir {
        let inputs: Vec<&Path> = resolved.iter().map(PathBuf::as_path).collect();
        check_voice_dir(voice, &inputs, dir)?;
    }
    Ok(outputs)
}

/// Run the export subcommand, including multi-file batch mode.
pub(crate) fn run_export(
    inputs: &[PathBuf],
    output: &Path,
    options: &ExportOptions<'_>,
    batch: &BatchOptions<'_>,
) -> Result<i32> {
    let resolved = resolve_inputs(inputs)?;
    reject_duplicate_inputs(&resolved)?;
    let store = MapStore::default();
    let result = match options.format {
        FormatArg::Rustpack => super::pack::convert_all(&resolved, output, options, batch, &store),
        FormatArg::Rustreplay => match resolved.iter().find(|input| is_pack(input)) {
            Some(pack) => Err(anyhow!(
                "restore the demo of a .rustpack file before a .rustreplay export: {}",
                pack.display()
            )),
            None => export_all(&resolved, output, options, batch, &store),
        },
    };
    // Also after a failure, so no copy is cut off by the end of the process.
    for note in store.finish_copies() {
        batch.progress.line(&note);
    }
    result
}

fn export_all(
    resolved: &[PathBuf],
    output: &Path,
    options: &ExportOptions<'_>,
    batch: &BatchOptions<'_>,
    store: &MapStore,
) -> Result<i32> {
    match OutputTarget::resolve(Some(output), resolved.len(), false)? {
        OutputTarget::File(dest) => {
            let line = run_single_export(&resolved[0], &dest, 0, options, batch.progress, store)?;
            print_stdout(&line)?;
            Ok(0)
        }
        OutputTarget::Directory(dir) => {
            let outputs = resolve_batch_outputs(resolved, &dir, options)?;
            run_batch(
                resolved,
                &outputs,
                batch,
                |input, dest, index, file_progress| {
                    let scoped_voice = match options.voice_dir {
                        Some(dir) => Some(dir.join(file_stem(input)?)),
                        None => None,
                    };
                    let scoped = ExportOptions {
                        voice_dir: scoped_voice.as_deref(),
                        ..*options
                    };
                    run_single_export(input, dest, index, &scoped, file_progress, store)
                },
            )
        }
        OutputTarget::Stdout => unreachable!("export resolves - to a file, not standard output"),
    }
}
