//! Rustpack files: conversion, restore, verify, and description.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use demo_parser_assets::map::Recording;
use demo_parser_core::demo::{Header, read_header};
use demo_parser_core::fsutil::same_file;
use demo_parser_core::replay::{PackContents, PackFile, PackSummary, Restored, is_pack, pack_demo};
use demo_parser_core::terrain::map_key;

use super::export::{
    ExportOptions, check_export_paths, error_chain, load_terrain, resolve_batch_outputs,
};
use crate::args::ContentsArg;
use crate::batch::{BatchOptions, reject_duplicate_inputs, resolve_inputs, run_batch};
use crate::maps::MapStore;
use crate::output::{OutputTarget, format_count, print_stdout};
use crate::progress::{PackLine, Progress, pack_json_line};

/// Demos that convert at the same time without `--jobs`. One demo already uses
/// every processor for a part of its work.
const CONVERT_JOBS: usize = 4;
/// Files that restore at the same time without `--jobs`.
const RESTORE_JOBS: usize = 2;

/// Memory that the running conversions may need together. A demo that needs
/// more converts alone.
const MEMORY_BUDGET: u64 = 3 << 30;
/// Memory of one conversion beside the part that grows with the demo.
const MEMORY_BASE: u64 = 300 << 20;
/// Memory per demo byte.
const MEMORY_FACTOR: u64 = 5;

/// Lets a demo start when the running ones leave enough memory.
struct MemoryGate {
    free: Mutex<u64>,
    changed: Condvar,
}

impl MemoryGate {
    fn new() -> Self {
        Self {
            free: Mutex::new(MEMORY_BUDGET),
            changed: Condvar::new(),
        }
    }

    /// Run `work` when there is room for a demo of this size.
    fn run<T>(&self, demo_bytes: u64, work: impl FnOnce() -> T) -> T {
        let cost = demo_bytes
            .saturating_mul(MEMORY_FACTOR)
            .saturating_add(MEMORY_BASE)
            .min(MEMORY_BUDGET);
        let free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        let mut free = self
            .changed
            .wait_while(free, |free| *free < cost)
            .unwrap_or_else(PoisonError::into_inner);
        *free -= cost;
        drop(free);
        let result = work();
        *self.free.lock().unwrap_or_else(PoisonError::into_inner) += cost;
        self.changed.notify_all();
        result
    }
}

/// Run `work` outside the thread pool of the batch, which has one thread per
/// file, so its parallel parts use every processor.
fn on_own_thread<T: Send>(work: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| scope.spawn(work).join())
        .map_err(|_| anyhow!("the worker stopped unexpectedly"))?
}

fn file_bytes(path: &Path) -> Result<u64> {
    Ok(std::fs::metadata(path)
        .with_context(|| format!("read {}", path.display()))?
        .len())
}

/// Result line of an earlier conversion that needs no repeat.
///
/// Fails when the file must not be replaced: it can hold the only copy of
/// another demo.
fn existing(input: &Path, output: &Path, options: &ExportOptions<'_>) -> Result<Option<PackLine>> {
    if options.overwrite || !output.exists() {
        return Ok(None);
    }
    if !is_pack(input)
        && let Ok(pack) = PackFile::open(output)
        && pack.is_from(input)
    {
        let has_demo = pack.demo().is_some();
        let complete = match options.contents {
            ContentsArg::Full => has_demo && pack.is_playable(),
            ContentsArg::Replay => pack.is_playable(),
            ContentsArg::Demo => has_demo,
        };
        if complete {
            return Ok(Some(PackLine {
                input_bytes: file_bytes(input)?,
                output_bytes: pack.bytes(),
                duration_ms: pack.duration_ms(),
                events: pack.events(),
                skipped: true,
                no_replay: None,
            }));
        }
        // The new file has everything that the old one has.
        if !has_demo || options.contents == ContentsArg::Full {
            return Ok(None);
        }
    }
    Err(anyhow!(
        "a different file with this name already exists; use --overwrite to replace it: {}",
        output.display()
    ))
}

/// Header of the demo, or `None` for a damaged demo, which can still be stored.
fn header_of(input: &Path) -> Option<Header> {
    // A pack file was a demo that has passed these checks.
    (!is_pack(input)).then(|| read_header(input).ok()).flatten()
}

/// Reject an output that would replace the input or a map.
fn check_paths(input: &Path, output: &Path, options: &ExportOptions<'_>) -> Result<()> {
    if is_pack(input) {
        return Ok(());
    }
    check_export_paths(input, output, options)?;
    if let Some(cache_dir) = &options.maps.cache_dir
        && let Some(header) = header_of(input)
        && same_file(&cache_dir.join(format!("{}.map", map_key(&header))), output)
    {
        return Err(anyhow!(
            "cached map and output must be different files: {}",
            output.display()
        ));
    }
    Ok(())
}

/// Fail before the work when the map is required and missing.
fn check_map(input: &Path, options: &ExportOptions<'_>, store: &MapStore) -> Result<()> {
    if options.contents != ContentsArg::Demo
        && (options.require_map || options.maps.map_path.is_some())
        && let Some(header) = header_of(input)
    {
        store.get(&header, &options.maps.for_demo(input))?;
    }
    Ok(())
}

/// Convert one demo and return its standard-output line.
fn convert(
    input: &Path,
    output: &Path,
    index: usize,
    options: &ExportOptions<'_>,
    progress: &Progress,
    store: &MapStore,
) -> Result<String> {
    let line = |facts: &PackLine| {
        pack_json_line(
            &input.to_string_lossy(),
            &output.to_string_lossy(),
            index,
            facts,
        )
    };
    check_paths(input, output, options)?;
    if let Some(facts) = existing(input, output, options)? {
        progress.line(&format!("already converted: {}", output.display()));
        return Ok(line(&facts));
    }
    check_map(input, options, store)?;
    let started = Instant::now();
    progress.line(&format!("converting {}...", input.display()));
    let contents = match options.contents {
        ContentsArg::Full => PackContents::Full,
        ContentsArg::Replay => PackContents::Replay,
        ContentsArg::Demo => PackContents::Original,
    };
    let summary: PackSummary = pack_demo(
        input,
        output,
        contents,
        |header, demo| {
            let recording = Recording::Memory(demo, Some(input));
            match load_terrain(input, recording, output, header, options, progress, store) {
                Ok(Some(prepared)) => Ok(Some(prepared)),
                Ok(None) => Err("no map, and too few plants to rebuild the terrain".to_owned()),
                Err(error) => {
                    let problem = error_chain(&error);
                    progress.warn(&format!("converting without terrain: {problem}"));
                    Err(problem)
                }
            }
        },
        &|share| {
            progress.export_progress(share, &|| format!("converted {:.0}%", share * 100.0));
        },
    )?;
    if let Some(reason) = &summary.no_replay {
        progress.warn(&format!(
            "the demo is stored without a replay, because it cannot be decoded completely: {reason}"
        ));
    }
    progress.line(&format!(
        "checked and wrote {} in {:.1} s; {} -> {} bytes",
        output.display(),
        started.elapsed().as_secs_f64(),
        format_count(summary.demo_bytes),
        format_count(summary.pack_bytes),
    ));
    if summary.pack_bytes > summary.demo_bytes && !is_pack(input) {
        progress.line("this file is larger than the demo: a short demo saves less than the terrain of its replay takes");
    }
    Ok(line(&PackLine {
        input_bytes: summary.demo_bytes,
        output_bytes: summary.pack_bytes,
        duration_ms: summary.duration_ms,
        events: summary.events,
        skipped: false,
        no_replay: summary.no_replay,
    }))
}

/// Convert every input. A failed one does not stop the others.
pub(super) fn convert_all(
    resolved: &[PathBuf],
    output: &Path,
    options: &ExportOptions<'_>,
    batch: &BatchOptions<'_>,
    store: &MapStore,
) -> Result<i32> {
    if options.voice_dir.is_some() {
        return Err(anyhow!("--export-voice needs --format rustreplay"));
    }
    match OutputTarget::resolve(Some(output), resolved.len(), false)? {
        OutputTarget::File(dest) => {
            let line = convert(&resolved[0], &dest, 0, options, batch.progress, store)?;
            print_stdout(&line)?;
            Ok(0)
        }
        OutputTarget::Directory(dir) => {
            let outputs = resolve_batch_outputs(resolved, &dir, options)?;
            let gate = MemoryGate::new();
            let limited = BatchOptions {
                jobs: Some(batch.jobs.unwrap_or(CONVERT_JOBS).min(resolved.len())),
                progress: batch.progress,
            };
            run_batch(
                resolved,
                &outputs,
                &limited,
                |input, dest, index, progress| {
                    // A missing file gives its error in the conversion.
                    let bytes = std::fs::metadata(input).map_or(0, |file| file.len());
                    gate.run(bytes, || {
                        on_own_thread(|| convert(input, dest, index, options, progress, store))
                    })
                },
            )
        }
        OutputTarget::Stdout => unreachable!("export resolves - to a file, not standard output"),
    }
}

/// Restore the recorded demos of rustpack files.
pub(super) fn run_restore(
    inputs: &[PathBuf],
    output: Option<&Path>,
    batch: &BatchOptions<'_>,
) -> Result<i32> {
    let resolved = resolve_inputs(inputs)?;
    reject_duplicate_inputs(&resolved)?;
    let target = output
        .map(|output| OutputTarget::resolve(Some(output), resolved.len(), false))
        .transpose()?;
    let restore = |input: &Path, index: usize, progress: &Progress| {
        let started = Instant::now();
        let pack = PackFile::open(input)?;
        let demo = pack
            .demo()
            .ok_or_else(|| anyhow!("{} holds no recorded demo", input.display()))?;
        let target = match &target {
            Some(OutputTarget::File(path)) => path.clone(),
            Some(OutputTarget::Directory(dir)) => dir.join(&demo.name),
            _ => input.with_file_name(&demo.name),
        };
        let restored = pack.restore(&target)?;
        progress.line(&match restored {
            Restored::Written => format!(
                "restored and checked {} in {:.1} s",
                target.display(),
                started.elapsed().as_secs_f64()
            ),
            Restored::Unchanged => format!("already there: {}", target.display()),
        });
        Ok(serde_json::json!({
            "input": input.to_string_lossy(),
            "output": target.to_string_lossy(),
            "index": index,
            "outputBytes": demo.bytes,
            "sha256": demo.sha256,
            "skipped": restored == Restored::Unchanged,
        })
        .to_string())
    };
    if let [input] = &resolved[..] {
        print_stdout(&restore(input, 0, batch.progress)?)?;
        return Ok(0);
    }
    let limited = BatchOptions {
        jobs: Some(batch.jobs.unwrap_or(RESTORE_JOBS)),
        progress: batch.progress,
    };
    run_batch(
        &resolved,
        &resolved,
        &limited,
        |input, _, index, progress| on_own_thread(|| restore(input, index, progress)),
    )
}

/// Read rustpack files completely and check them.
pub(super) fn run_verify(inputs: &[PathBuf], batch: &BatchOptions<'_>) -> Result<i32> {
    let resolved = resolve_inputs(inputs)?;
    run_batch(&resolved, &resolved, batch, |input, _, index, progress| {
        on_own_thread(|| {
            let started = Instant::now();
            let pack = PackFile::open(input)?;
            pack.verify()?;
            progress.line(&format!(
                "{} is intact ({:.1} s)",
                input.display(),
                started.elapsed().as_secs_f64()
            ));
            Ok(serde_json::json!({
                "input": input.to_string_lossy(),
                "index": index,
                "bytes": pack.bytes(),
                "replay": pack.duration_ms().is_some(),
                "demo": pack.demo().is_some(),
            })
            .to_string())
        })
    })
}

/// Check one rustpack file and describe it.
pub(super) fn describe(input: &Path, progress: &Progress) -> Result<serde_json::Value> {
    let pack = PackFile::open(input)?;
    progress.line("checking every part...");
    pack.verify()?;
    progress.line("the file is intact");
    let playable = pack.is_playable();
    let manifest = playable.then(|| pack.manifest()).transpose()?;
    let replay = pack.duration_ms().map(|duration_ms| {
        serde_json::json!({
            "durationMs": duration_ms,
            "events": pack.events(),
            "playable": playable,
            "manifest": manifest,
        })
    });
    Ok(serde_json::json!({
        "format": "rustpack",
        "bytes": pack.bytes(),
        "replay": replay,
        "demo": pack.demo().map(|demo| serde_json::json!({
            "name": demo.name,
            "bytes": demo.bytes,
            "storedBytes": demo.stored_bytes,
            "sha256": demo.sha256,
        })),
    }))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn a_large_demo_converts_alone_and_small_ones_together() {
        let peak = |demo_bytes: u64| {
            let gate = MemoryGate::new();
            let (running, peak) = (AtomicUsize::new(0), AtomicUsize::new(0));
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        gate.run(demo_bytes, || {
                            let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                            peak.fetch_max(now, Ordering::SeqCst);
                            std::thread::sleep(std::time::Duration::from_millis(50));
                            running.fetch_sub(1, Ordering::SeqCst);
                        });
                    });
                }
            });
            peak.into_inner()
        };
        assert_eq!(peak(u64::MAX), 1);
        assert!(peak(1 << 20) > 1);
    }
}
