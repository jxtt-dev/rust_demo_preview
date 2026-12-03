//! Shared batch helpers for export, players, and chat.
//!
//! Resolves globs, maps inputs to output paths, and runs one batch item per
//! input through an outcome target.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{Context, Result, anyhow};

use crate::output::{OutputTarget, ensure_distinct_files, print_stdout, write_file, write_stdout};
use crate::progress::{Progress, ProgressMode, error_json};

/// Expand glob wildcards in inputs; fail cleanly on empty matches.
pub(crate) fn resolve_inputs(inputs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    if inputs.is_empty() {
        return Err(anyhow!("no input files"));
    }
    let mut out = Vec::new();
    for input in inputs {
        if input.is_file() {
            out.push(input.clone());
            continue;
        }
        let text = input.to_string_lossy();
        if text.contains('*') || text.contains('?') || text.contains('[') {
            let mut matched = glob::glob(&text)
                .with_context(|| format!("invalid glob {}", input.display()))?
                .collect::<Result<Vec<_>, _>>()
                .with_context(|| format!("read glob {}", input.display()))?;
            matched.sort();
            if matched.is_empty() {
                return Err(anyhow!("no files match {}", input.display()));
            }
            out.extend(matched);
        } else {
            out.push(input.clone());
        }
    }
    Ok(out)
}

/// Text form that identifies a path for duplicate checks.
///
/// Windows file names are case-insensitive, so two output names that differ
/// only in case are the same file there.
fn duplicate_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.into_owned()
    }
}

/// Fail when the input list names the same path twice.
pub(crate) fn reject_duplicate_inputs(inputs: &[PathBuf]) -> Result<()> {
    let mut seen: HashMap<String, &Path> = HashMap::with_capacity(inputs.len());
    for input in inputs {
        if seen.insert(duplicate_key(input), input).is_some() {
            return Err(anyhow!("input listed twice: {}", input.display()));
        }
    }
    Ok(())
}

/// Fail when two paths name the same output file.
pub(crate) fn reject_duplicates(paths: &[PathBuf], what: &str) -> Result<()> {
    let mut seen: HashMap<String, &Path> = HashMap::with_capacity(paths.len());
    for path in paths {
        if let Some(first) = seen.insert(duplicate_key(path), path) {
            return Err(anyhow!(
                "duplicate {what}: {} and {}",
                first.display(),
                path.display()
            ));
        }
    }
    Ok(())
}

/// Base file stem without extension.
pub(crate) fn file_stem(path: &Path) -> Result<String> {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::to_owned)
        .with_context(|| format!("input {} has no file stem", path.display()))
}

/// Output path for one batch item, built from the input stem and `suffix`.
pub(crate) fn batch_output(dir: &Path, input: &Path, suffix: &str) -> Result<PathBuf> {
    Ok(dir.join(format!("{}{suffix}", file_stem(input)?)))
}

/// Default job count: inputs clamped to the available parallelism.
pub(crate) fn default_jobs(inputs: usize) -> usize {
    let parallel = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    inputs.clamp(1, parallel.max(1))
}

/// Batch run inputs shared by the export, players, and chat subcommands.
#[derive(Debug)]
pub(crate) struct BatchOptions<'a> {
    /// Worker thread override.
    pub(crate) jobs: Option<usize>,
    /// Batch-level reporter; per-file reporters derive from it.
    pub(crate) progress: &'a Progress,
}

/// Run one batch item per input in a thread pool.
///
/// `run_one` does the file work and returns the standard-output line.
pub(crate) fn run_batch(
    resolved: &[PathBuf],
    outputs: &[PathBuf],
    options: &BatchOptions<'_>,
    run_one: impl Fn(&Path, &Path, usize, &Progress) -> Result<String> + Sync,
) -> Result<i32> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(options.jobs.unwrap_or_else(|| default_jobs(resolved.len())))
        .build()
        .context("build thread pool")?;
    let failed = AtomicBool::new(false);
    let json = options.progress.mode == ProgressMode::Json;
    let report_error = |error: &anyhow::Error, input: &Path, index: usize| {
        failed.store(true, Ordering::SeqCst);
        let message = format!("{error:#}");
        if json {
            let line = error_json(&message, Some(&input.to_string_lossy()), Some(index));
            Progress::emit_stderr(&format!("{line}\n"));
        } else if message.contains(input.to_string_lossy().as_ref()) {
            // The core error already names the file, so the prefix would repeat it.
            Progress::emit_stderr(&format!("rdp-cli: {message}\n"));
        } else {
            Progress::emit_stderr(&format!("rdp-cli: {}: {message}\n", input.display()));
        }
    };
    pool.install(|| {
        use rayon::prelude::*;
        resolved
            .par_iter()
            .zip(outputs)
            .enumerate()
            .for_each(|(index, (input, dest))| {
                let file_progress = options.progress.for_file(&input.to_string_lossy(), index);
                match run_one(input, dest, index, &file_progress) {
                    Ok(line) => {
                        if let Err(error) = print_stdout(&line) {
                            report_error(&error, input, index);
                        }
                    }
                    Err(error) => report_error(&error, input, index),
                }
            });
    });
    Ok(if failed.load(Ordering::SeqCst) { 2 } else { 0 })
}

/// Run a stream subcommand in single or batch mode.
///
/// `render` builds the output text, the record count, and the decoder warnings
/// for one input. A [`OutputTarget::Directory`] writes one file per input, named
/// from the input stem and `suffix`. `label` names the records in the "wrote"
/// progress line.
pub(crate) fn run_stream(
    resolved: &[PathBuf],
    target: &OutputTarget,
    batch: &BatchOptions<'_>,
    label: &str,
    render: impl Fn(&Path) -> Result<(String, usize, Vec<String>)> + Sync,
    suffix: &str,
) -> Result<i32> {
    reject_duplicate_inputs(resolved)?;
    let input = resolved
        .first()
        .expect("resolve_inputs rejects an empty input list");
    match target {
        OutputTarget::Stdout => {
            let started = Instant::now();
            batch
                .progress
                .line(&format!("reading {}...", input.display()));
            let (text, count, warnings) = render(input)?;
            for warning in &warnings {
                batch.progress.warn(warning);
            }
            write_stdout(&text)?;
            batch.progress.line(&format!(
                "wrote {count} {label} in {:.1} s",
                started.elapsed().as_secs_f64()
            ));
            Ok(0)
        }
        OutputTarget::File(path) => {
            let started = Instant::now();
            batch
                .progress
                .line(&format!("reading {}...", input.display()));
            let (text, count, warnings) = render(input)?;
            for warning in &warnings {
                batch.progress.warn(warning);
            }
            ensure_distinct_files(input, Some(path))?;
            write_file(path, &text)?;
            batch.progress.line(&format!(
                "wrote {count} {label} in {:.1} s",
                started.elapsed().as_secs_f64()
            ));
            print_stdout(
                &serde_json::json!({
                    "input": input.to_string_lossy(),
                    "output": path.to_string_lossy(),
                    "records": count,
                })
                .to_string(),
            )?;
            Ok(0)
        }
        OutputTarget::Directory(dir) => {
            let outputs = resolved
                .iter()
                .map(|input| batch_output(dir, input, suffix))
                .collect::<Result<Vec<_>>>()?;
            reject_duplicates(&outputs, "output filenames")?;
            run_batch(
                resolved,
                &outputs,
                batch,
                |input, dest, _, file_progress| {
                    let started = Instant::now();
                    file_progress.line(&format!("reading {}...", input.display()));
                    ensure_distinct_files(input, Some(dest))?;
                    let (text, count, warnings) = render(input)?;
                    for warning in &warnings {
                        file_progress.warn(warning);
                    }
                    write_file(dest, &text)?;
                    file_progress.line(&format!(
                        "wrote {count} {label} in {:.1} s",
                        started.elapsed().as_secs_f64()
                    ));
                    Ok(serde_json::json!({
                        "input": input.to_string_lossy(),
                        "output": dest.to_string_lossy(),
                        "records": count,
                    })
                    .to_string())
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_literals_and_globs() {
        let dir = tempfile::tempdir().expect("temp dir");
        let first = dir.path().join("a.dem");
        let second = dir.path().join("b.dem");
        std::fs::write(&first, b"x").expect("write first");
        std::fs::write(&second, b"x").expect("write second");
        let pattern = dir.path().join("*.dem");
        let resolved = resolve_inputs(std::slice::from_ref(&pattern)).expect("glob resolves");
        assert_eq!(resolved.len(), 2);
        let literal = resolve_inputs(std::slice::from_ref(&first)).expect("literal resolves");
        assert_eq!(literal, vec![first]);
    }

    #[test]
    fn rejects_empty_glob() {
        let dir = tempfile::tempdir().expect("temp dir");
        let pattern = dir.path().join("*.dem");
        let error = resolve_inputs(std::slice::from_ref(&pattern)).expect_err("empty glob");
        assert!(error.to_string().starts_with("no files match"), "{error}");
        let empty: Vec<PathBuf> = Vec::new();
        let error = resolve_inputs(&empty).expect_err("no inputs");
        assert_eq!(error.to_string(), "no input files");
    }

    #[test]
    fn maps_batch_outputs() {
        let dir = Path::new("out");
        let input = Path::new("recording.dem");
        assert_eq!(
            batch_output(dir, input, ".rustreplay").expect("export path"),
            Path::new("out/recording.rustreplay")
        );
        assert_eq!(
            batch_output(dir, input, "-players.json").expect("players path"),
            Path::new("out/recording-players.json")
        );
        assert_eq!(
            batch_output(dir, input, "-chat.jsonl").expect("chat path"),
            Path::new("out/recording-chat.jsonl")
        );
    }

    #[test]
    fn detects_output_collisions_the_way_the_file_system_does() {
        let lower = PathBuf::from("out").join("clip.rustreplay");
        let upper = PathBuf::from("out").join("CLIP.rustreplay");
        let result = reject_duplicates(&[lower, upper], "output filenames");
        if cfg!(windows) {
            let error = result.expect_err("case-only collision");
            assert!(error.to_string().contains("duplicate output filenames"));
        } else {
            result.expect("distinct names");
        }
        reject_duplicates(
            &[PathBuf::from("a.dem"), PathBuf::from("b.dem")],
            "input files",
        )
        .expect("distinct inputs");
    }

    #[test]
    fn names_an_input_that_is_listed_twice() {
        let input = PathBuf::from("clip.dem");
        let error = reject_duplicate_inputs(&[input.clone(), input.clone()])
            .expect_err("the input repeats");
        assert_eq!(error.to_string(), "input listed twice: clip.dem");
        reject_duplicate_inputs(&[PathBuf::from("a.dem"), PathBuf::from("b.dem")])
            .expect("distinct inputs");
    }

    #[test]
    fn default_jobs_stays_within_the_input_count() {
        assert_eq!(default_jobs(0), 1);
        assert_eq!(default_jobs(1), 1);
        assert!(default_jobs(1000) <= 1000);
    }
}
