//! Demo trimming by rebasing a kept time span to zero.
//!
//! [`TrimRequest`] carries the kept window, [`trim_demo`] copies it, and the
//! copy pass writes a baseline burst at `t = 0` when the trim starts after
//! zero. A kept record whose time is at most `end_ms` is kept, so the end bound
//! is inclusive.

mod copy;
mod header;
#[cfg(test)]
mod tests;
mod window;

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use thiserror::Error;

use crate::demo::{DemoError, DemoReader, MAGIC};
use crate::fsutil::same_file;
use crate::time::format_seconds_label;

use copy::CopyPass;
use header::patch_header_duration;
use window::resolve_window;

/// Trim style controlling the baseline burst at `t = 0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TrimStyle {
    /// Replay the pre-window state of every live entity, plus convar dumps.
    ///
    /// Each live entity keeps every delta and inventory RPC of its current
    /// lifetime, but only its last position, flags, and sync sample.
    Synthetic,
    /// Replay pre-window convar dumps only.
    Simple,
}

impl TrimStyle {
    /// Style name used in default file names and the launcher.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Synthetic => "synthetic",
            Self::Simple => "simple",
        }
    }

    /// Parse a lowercase style name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "synthetic" => Some(Self::Synthetic),
            "simple" => Some(Self::Simple),
            _ => None,
        }
    }
}

/// Inputs for one trim operation.
#[derive(Debug, Clone, Copy)]
pub struct TrimRequest<'a> {
    /// Source demo path.
    pub input: &'a Path,
    /// Destination file. The caller resolves a folder or a default name first.
    pub output: &'a Path,
    /// Kept window start in milliseconds since recording start.
    pub start_ms: i64,
    /// Kept window end in milliseconds, inclusive; `None` keeps the full tail.
    pub end_ms: Option<i64>,
    /// Baseline burst style.
    pub style: TrimStyle,
}

/// Kept trim window in milliseconds, with inclusive bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrimWindow {
    /// First kept time, inclusive.
    pub start_ms: u64,
    /// Last kept time, inclusive.
    pub end_ms: u64,
}

/// Check trim bounds against a recording duration and return the kept window.
///
/// A caller uses this to reject a bad window before it touches an existing
/// output file. [`trim_demo`] applies the same checks.
///
/// # Errors
///
/// Returns [`TrimError::BadBounds`], [`TrimError::EndExceedsDuration`],
/// [`TrimError::StartBeforeEnd`], [`TrimError::StartAfterRecording`], or
/// [`TrimError::NoCut`] for a window that does not cut the recording.
pub fn trim_window(
    start_ms: i64,
    end_ms: Option<i64>,
    duration_ms: u64,
) -> Result<TrimWindow, TrimError> {
    let window = resolve_window(start_ms, end_ms, duration_ms)?;
    Ok(TrimWindow {
        start_ms: window.start,
        end_ms: window.effective_end,
    })
}

/// Summary of one trim operation.
///
/// The JSON form is the CLI machine output; `style` serializes as its
/// lowercase name.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrimSummary {
    /// Destination path as text.
    pub output: String,
    /// Source header duration in milliseconds.
    pub input_duration_ms: u64,
    /// Trimmed duration in milliseconds.
    pub duration_ms: u64,
    /// Kept window start in milliseconds.
    pub start_ms: u64,
    /// Kept window end in milliseconds.
    pub end_ms: u64,
    /// Style used for the baseline burst.
    pub style: TrimStyle,
    /// Records written including the baseline burst.
    pub records: u64,
    /// Destination file size in bytes.
    pub size_bytes: u64,
}

/// Failure while trimming a demo container.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum TrimError {
    /// Underlying demo container is invalid.
    #[error(transparent)]
    Demo(#[from] DemoError),
    /// Header protobuf payload is malformed.
    #[error(transparent)]
    Wire(#[from] crate::wire::WireError),
    /// Underlying file operation failed.
    #[error("i/o error for {}", path.display())]
    Io {
        /// Path of the file that failed.
        path: PathBuf,
        /// Underlying failure.
        #[source]
        source: std::io::Error,
    },
    /// Packet decoding failed while staging the trim.
    #[error(transparent)]
    Decode(#[from] crate::decode::DecodeError),
    /// The reducer rejected a pre-window observation.
    #[error(transparent)]
    Contract(#[from] crate::contract::ContractError),
    /// Trim bounds are not valid integers or are negative.
    #[error("trim bounds must be nonnegative integer milliseconds")]
    BadBounds,
    /// Trim end exceeds the recording duration.
    #[error("trim end exceeds recording duration")]
    EndExceedsDuration,
    /// Trim start is at or after the explicit trim end.
    #[error("trim start must be before trim end")]
    StartBeforeEnd,
    /// Trim start is at or after the recording end.
    #[error("trim start must be before the recording end")]
    StartAfterRecording,
    /// Trim must cut at least one side.
    #[error("trim must cut at least one side")]
    NoCut,
    /// Input and output resolve to the same file.
    #[error("input and output must be different files")]
    SameFile,
    /// The input header has no duration field or an out-of-range duration span.
    #[error("malformed demo header: {0}")]
    MalformedHeader(&'static str),
    /// The staged file holds a different record count than was written.
    #[error("staged trim reads {read} records but {written} were written")]
    RecordCount {
        /// Records the verify pass read back.
        read: u64,
        /// Records the copy pass wrote.
        written: u64,
    },
    /// The staged file header duration differs from the kept window.
    #[error("staged trim header duration does not match the kept window")]
    DurationMismatch,
}

impl TrimError {
    /// Build an IO failure that names the file.
    fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

/// Build the default trim destination file name.
///
/// The name holds the style, so a synthetic and a simple trim of the same
/// window do not overwrite each other. `output_dir` of `None` names the input's
/// folder. The CLI resolves an omitted `-o` and a folder `-o` with this helper.
#[must_use]
pub fn default_trim_output(
    output_dir: Option<&Path>,
    input_path: &Path,
    start_ms: u64,
    end_ms: u64,
    style: TrimStyle,
) -> PathBuf {
    let base: &Path =
        output_dir.unwrap_or_else(|| input_path.parent().unwrap_or_else(|| Path::new("")));
    let stem = input_path
        .file_stem()
        .map_or_else(|| "demo".to_owned(), |s| s.to_string_lossy().into_owned());
    let name = format!(
        "{stem}-trim-{}s-{}s-{}.dem",
        format_seconds_label(start_ms),
        format_seconds_label(end_ms),
        style.as_str()
    );
    base.join(name)
}

/// Create the staged output file with the container prefix and patched header.
fn staged_output(dst: &Path, new_payload: &[u8]) -> Result<tempfile::NamedTempFile, TrimError> {
    if let Some(parent) = dst.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|source| TrimError::io(parent, source))?;
    }
    let parent_dir = dst
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let tmp_prefix = dst
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("trim")
        .to_owned();
    let mut tmp = tempfile::Builder::new()
        .prefix(&tmp_prefix)
        .suffix(".tmp")
        .tempfile_in(&parent_dir)
        .map_err(|source| TrimError::io(&parent_dir, source))?;
    tmp.write_all(MAGIC)
        .map_err(|source| TrimError::io(tmp.path(), source))?;
    let new_len =
        u32::try_from(new_payload.len()).expect("the patched header stays below MAX_HEADER_BYTES");
    tmp.write_all(&new_len.to_le_bytes())
        .map_err(|source| TrimError::io(tmp.path(), source))?;
    tmp.write_all(new_payload)
        .map_err(|source| TrimError::io(tmp.path(), source))?;
    Ok(tmp)
}

/// Trim `request` rebased to zero.
///
/// `request.output` names the destination file; the caller resolves a folder or
/// a default name before the call. `end_ms` of `None` keeps the full recording
/// tail. Records whose time equals `end_ms` are kept. `progress` receives
/// `(fraction, record ordinal, t_ms)` and `log` receives status lines.
///
/// # Errors
///
/// Returns [`TrimError`] when the bounds are invalid or the end exceeds the
/// recording duration, when the input and output resolve to the same file,
/// when the input header is malformed, when a pre-window packet cannot be
/// decoded for a synthetic baseline, or when the container cannot be read or
/// written.
pub fn trim_demo(
    request: TrimRequest<'_>,
    progress: Option<&mut dyn FnMut(f64, u64, u64)>,
    mut log: Option<&mut dyn FnMut(&str)>,
) -> Result<TrimSummary, TrimError> {
    let mut source = DemoReader::open(request.input)?;
    let header = source.header().clone();
    let window = resolve_window(request.start_ms, request.end_ms, header.duration_ms)?;
    let dst = request.output;
    if same_file(request.input, dst) {
        return Err(TrimError::SameFile);
    }

    let new_payload = patch_header_duration(source.header_payload(), window.new_duration)?;
    let mut tmp = staged_output(dst, &new_payload)?;
    let staged_path = tmp.path().to_path_buf();

    let mut pass = CopyPass::new(header, request, &window, progress)?;
    {
        let mut writer = BufWriter::new(&mut tmp);
        pass.run(&mut source, &mut writer, dst)?;
        writer
            .write_all(&[0])
            .map_err(|source| TrimError::io(&staged_path, source))?;
        writer
            .flush()
            .map_err(|source| TrimError::io(&staged_path, source))?;
    }

    if window.start > 0
        && let Some(logger) = &mut log
    {
        let (convar_count, burst_count, bytes) = pass.baseline_counts;
        logger(&format!(
            "baseline {convar_count} convar dump(s), {burst_count} burst packet(s), {bytes} bytes"
        ));
    }
    let size_bytes = persist_and_verify(dst, tmp, pass.kept, window.new_duration)?;
    if let Some(logger) = &mut log {
        logger(&format!(
            "trimmed {} -> {} ({} records)",
            request.input.display(),
            dst.display(),
            pass.kept
        ));
    }
    Ok(TrimSummary {
        output: dst.to_string_lossy().into_owned(),
        input_duration_ms: window.duration,
        duration_ms: window.new_duration,
        start_ms: window.start,
        end_ms: window.effective_end,
        style: request.style,
        records: pass.kept,
        size_bytes,
    })
}

/// Check the staged file in debug builds, then persist it to its destination.
///
/// The check re-reads the whole output. It runs only in debug builds, so a
/// release trim does not pay for the second pass.
fn persist_and_verify(
    dst: &Path,
    tmp: tempfile::NamedTempFile,
    kept: u64,
    new_duration: u64,
) -> Result<u64, TrimError> {
    let size = if cfg!(debug_assertions) {
        verify_staged(tmp.path(), kept, new_duration)?
    } else {
        std::fs::metadata(tmp.path())
            .map_err(|source| TrimError::io(tmp.path(), source))?
            .len()
    };
    tmp.as_file()
        .sync_all()
        .map_err(|source| TrimError::io(tmp.path(), source))?;
    tmp.persist(dst)
        .map_err(|error| TrimError::io(dst, error.error))?;
    Ok(size)
}

/// Check the staged file's record count and duration before it is persisted.
fn verify_staged(path: &Path, kept: u64, new_duration: u64) -> Result<u64, TrimError> {
    let mut verify = DemoReader::open(path)?;
    let mut count: u64 = 0;
    let mut body: Vec<u8> = Vec::new();
    while verify.next_record_into(&mut body)?.is_some() {
        count = count.saturating_add(1);
    }
    if count != kept {
        return Err(TrimError::RecordCount {
            read: count,
            written: kept,
        });
    }
    if verify.header().duration_ms != new_duration {
        return Err(TrimError::DurationMismatch);
    }
    Ok(std::fs::metadata(path)
        .map_err(|source| TrimError::io(path, source))?
        .len())
}
