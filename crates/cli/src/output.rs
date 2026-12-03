//! Standard output lines, resolved output targets, and the input/output guard.
//!
//! Serializes stdout writes and publishes files through sibling temporary
//! files.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::PoisonError;

use anyhow::{Context, Result, anyhow};
use demo_parser_core::fsutil::write_atomic;

/// Standard output channel shared across batch workers.
static STDOUT_LOCK: Mutex<()> = Mutex::new(());

/// One output destination, resolved from `-o` before a command runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OutputTarget {
    /// Write the result to standard output.
    Stdout,
    /// Write one named file.
    File(PathBuf),
    /// Write one file per input inside this folder.
    Directory(PathBuf),
}

impl OutputTarget {
    /// Resolve `-o` once for one command.
    ///
    /// With one input, `-` is standard output when `dash_is_stdout` is set,
    /// otherwise the file named `-`, even when a folder named `-` exists. With
    /// several inputs, `-` is always a folder. A missing `-o` uses standard
    /// output for one input and is an error for several inputs.
    pub(crate) fn resolve(
        output: Option<&Path>,
        inputs: usize,
        dash_is_stdout: bool,
    ) -> Result<Self> {
        let Some(output) = output else {
            return if inputs > 1 {
                Err(anyhow!("batch mode requires -o <folder>"))
            } else {
                Ok(Self::Stdout)
            };
        };
        if inputs > 1 {
            if output.is_file() {
                return Err(anyhow!(
                    "several inputs need an output folder, but {} is a file",
                    output.display()
                ));
            }
            return Ok(Self::Directory(output.to_path_buf()));
        }
        if dash_is_stdout && output == Path::new("-") {
            return Ok(Self::Stdout);
        }
        if output != Path::new("-") && output.is_dir() {
            return Ok(Self::Directory(output.to_path_buf()));
        }
        Ok(Self::File(output.to_path_buf()))
    }
}

/// Reject an output path that names the input file.
///
/// Uses [`demo_parser_core::fsutil::same_file`], so hard links, 8.3 short
/// names, and Windows case differences are all caught. `Some` always names a
/// file; a caller that writes to standard output passes `None`.
pub(crate) fn ensure_distinct_files(input: &Path, output: Option<&Path>) -> Result<()> {
    let Some(output) = output else {
        return Ok(());
    };
    if demo_parser_core::fsutil::same_file(input, output) {
        return Err(anyhow!(
            "input and output must be different files: {}",
            output.display()
        ));
    }
    Ok(())
}

/// Print one line to standard output without interleaving.
///
/// A closed pipe is not an error, so a consumer that stops early cannot make
/// the process panic.
pub(crate) fn print_stdout(line: &str) -> Result<()> {
    let _guard = STDOUT_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut stdout = std::io::stdout().lock();
    let result = stdout
        .write_all(line.as_bytes())
        .and_then(|()| stdout.write_all(b"\n"))
        .and_then(|()| stdout.flush());
    finish_stdout(result)
}

/// Write text to standard output under the shared lock.
pub(crate) fn write_stdout(text: &str) -> Result<()> {
    let _guard = STDOUT_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut stdout = std::io::stdout().lock();
    let result = stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush());
    finish_stdout(result)
}

/// Write text to a file atomically.
pub(crate) fn write_file(path: &Path, text: &str) -> Result<()> {
    write_atomic(path, text.as_bytes()).with_context(|| format!("write {}", path.display()))
}

/// Map a stdout write result, treating a closed pipe as success.
fn finish_stdout(result: std::io::Result<()>) -> Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(error).context("write standard output"),
    }
}

/// Format an integer with thousands separators.
pub(crate) fn format_count(value: u64) -> String {
    let text = value.to_string();
    let mut out = String::with_capacity(text.len() + text.len() / 3);
    for (index, byte) in text.bytes().enumerate() {
        if index > 0 && (text.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(byte as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn formats_counts_with_thousands_separators() {
        for (value, want) in [
            (0, "0"),
            (7, "7"),
            (999, "999"),
            (1_000, "1,000"),
            (12_345, "12,345"),
            (1_000_000, "1,000,000"),
        ] {
            assert_eq!(format_count(value), want, "{value}");
        }
    }

    #[test]
    fn resolves_the_dash_rules_by_input_count() {
        let dir = tempfile::tempdir().expect("temp dir");
        let dash_folder = dir.path().join("-");
        fs::create_dir(&dash_folder).expect("folder named -");
        let dash = Path::new("-");
        assert_eq!(
            OutputTarget::resolve(Some(dash), 1, true).expect("stream stdout"),
            OutputTarget::Stdout
        );
        assert_eq!(
            OutputTarget::resolve(Some(dash), 1, false).expect("file named -"),
            OutputTarget::File(PathBuf::from("-")),
            "the dash rule does not consult the folder state"
        );
        assert_eq!(
            OutputTarget::resolve(Some(dash), 2, true).expect("batch folder"),
            OutputTarget::Directory(PathBuf::from("-"))
        );
        assert_eq!(
            OutputTarget::resolve(Some(&dash_folder), 1, false).expect("existing folder"),
            OutputTarget::Directory(dash_folder)
        );
        assert_eq!(
            OutputTarget::resolve(None, 1, true).expect("omitted output"),
            OutputTarget::Stdout
        );
        assert!(OutputTarget::resolve(None, 2, true).is_err());
    }

    #[test]
    fn rejects_a_file_as_a_batch_folder() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("out.rustreplay");
        fs::write(&file, b"x").expect("write file");
        assert!(OutputTarget::resolve(Some(&file), 2, false).is_err());
    }

    #[test]
    fn rejects_an_output_that_names_the_input() {
        let dir = tempfile::tempdir().expect("temp dir");
        let input = dir.path().join("clip.dem");
        fs::write(&input, b"x").expect("write input");
        assert!(ensure_distinct_files(&input, Some(&input)).is_err());
        assert!(ensure_distinct_files(&input, None).is_ok());
        assert!(ensure_distinct_files(&input, Some(&dir.path().join("other.dem"))).is_ok());
    }
}
