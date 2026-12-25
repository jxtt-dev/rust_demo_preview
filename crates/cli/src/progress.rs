//! Text and JSON progress reporting on standard error.
//!
//! `-v` enables log and progress events in both formats. Errors and warnings
//! are always reported, because they describe a result that the caller must
//! see.

use std::io::Write;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::time::{Duration, Instant};

use clap::ValueEnum;

/// Throttle interval between progress emissions.
const PROGRESS_INTERVAL: Duration = Duration::from_secs(1);

/// Standard error channel shared across batch workers.
static STDERR_LOCK: Mutex<()> = Mutex::new(());

/// Standard error output mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ProgressMode {
    /// Human `rdp-cli: ...` lines.
    Text,
    /// One JSON object per line.
    Json,
}

/// Format a millisecond timestamp as a human replay clock.
pub(crate) fn clock(milliseconds: u64) -> String {
    let whole = milliseconds / 1000;
    let fraction = milliseconds % 1000;
    let minutes = whole / 60;
    let seconds = whole % 60;
    let hours = minutes / 60;
    let minutes = minutes % 60;
    format!("{hours}:{minutes:02}:{seconds:02}.{fraction:03}")
}

/// Round a progress fraction to four decimals with half-away-from-zero rounding.
fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

/// Build a JSON event line with a shared `file`/`index` guard.
fn event_json(
    event: &str,
    fields: &[(&str, serde_json::Value)],
    file: Option<&str>,
    index: Option<usize>,
) -> String {
    let mut obj = serde_json::Map::new();
    obj.insert(
        "event".to_owned(),
        serde_json::Value::String(event.to_owned()),
    );
    for (key, value) in fields {
        obj.insert((*key).to_owned(), value.clone());
    }
    if let (Some(file), Some(index)) = (file, index) {
        obj.insert(
            "file".to_owned(),
            serde_json::Value::String(file.to_owned()),
        );
        obj.insert(
            "index".to_owned(),
            serde_json::Value::Number(serde_json::Number::from(index)),
        );
    }
    serde_json::Value::Object(obj).to_string()
}

/// Build a JSON progress event line.
fn progress_json(fraction: f64, file: Option<&str>, index: Option<usize>) -> String {
    event_json(
        "progress",
        &[("fraction", serde_json::json!(round4(fraction)))],
        file,
        index,
    )
}

/// Build a JSON log event line.
fn log_json(message: &str, file: Option<&str>, index: Option<usize>) -> String {
    event_json(
        "log",
        &[("message", serde_json::Value::String(message.to_owned()))],
        file,
        index,
    )
}

/// Build a JSON error event line.
pub(crate) fn error_json(message: &str, file: Option<&str>, index: Option<usize>) -> String {
    event_json(
        "error",
        &[("message", serde_json::Value::String(message.to_owned()))],
        file,
        index,
    )
}

/// Throttled progress reporter writing to standard error.
#[derive(Debug)]
pub(crate) struct Progress {
    /// True when `-v` was given.
    pub(crate) enabled: bool,
    /// Output format for events.
    pub(crate) mode: ProgressMode,
    /// Time of the last progress emission, kept per reporter.
    last: Mutex<Instant>,
    /// Batch input file, repeated in JSON events.
    file: Option<String>,
    /// Batch input index, repeated in JSON events.
    index: Option<usize>,
}

impl Progress {
    pub(crate) fn new(enabled: bool, mode: ProgressMode) -> Self {
        Self {
            enabled,
            mode,
            last: Mutex::new(
                Instant::now()
                    .checked_sub(2 * PROGRESS_INTERVAL)
                    .unwrap_or_else(Instant::now),
            ),
            file: None,
            index: None,
        }
    }

    /// Reporter for one batch file that keeps this reporter's mode.
    pub(crate) fn for_file(&self, file: &str, index: usize) -> Self {
        let mut reporter = Self::new(self.enabled, self.mode);
        reporter.file = Some(file.to_owned());
        reporter.index = Some(index);
        reporter
    }

    /// Write one complete line to standard error without interleaving.
    pub(crate) fn emit_stderr(line: &str) {
        let _guard = STDERR_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stderr = std::io::stderr().lock();
        // A closed stderr has no reader left to report to.
        let _ = stderr.write_all(line.as_bytes());
    }

    /// Report a log message when `-v` is given.
    pub(crate) fn line(&self, message: &str) {
        if !self.enabled {
            return;
        }
        let line = match self.mode {
            ProgressMode::Json => log_json(message, self.file.as_deref(), self.index),
            ProgressMode::Text => format!("rdp-cli: {message}"),
        };
        Self::emit_stderr(&format!("{line}\n"));
    }

    /// Report a warning, which text and JSON modes always print.
    pub(crate) fn warn(&self, message: &str) {
        let line = match self.mode {
            ProgressMode::Json => log_json(message, self.file.as_deref(), self.index),
            ProgressMode::Text => format!("rdp-cli: {message}"),
        };
        Self::emit_stderr(&format!("{line}\n"));
    }

    /// Report an error, which text and JSON modes always print.
    pub(crate) fn error(&self, message: &str) {
        let line = match self.mode {
            ProgressMode::Json => error_json(message, self.file.as_deref(), self.index),
            ProgressMode::Text => format!("rdp-cli: {message}"),
        };
        Self::emit_stderr(&format!("{line}\n"));
    }

    /// Report throttled export progress when `-v` is given.
    pub(crate) fn export_progress(&self, value: f64, message: &impl Fn() -> String) {
        if !self.enabled || !self.take_interval() {
            return;
        }
        match self.mode {
            ProgressMode::Json => self.emit_fraction(value),
            ProgressMode::Text => Self::emit_stderr(&format!("rdp-cli: {}\n", message())),
        }
    }

    /// True when the throttle interval has passed since the last emission.
    fn take_interval(&self) -> bool {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if now.duration_since(*last) < PROGRESS_INTERVAL {
            return false;
        }
        *last = now;
        true
    }

    /// Emit one JSON progress event.
    fn emit_fraction(&self, value: f64) {
        let line = progress_json(value, self.file.as_deref(), self.index);
        Self::emit_stderr(&format!("{line}\n"));
    }
}

/// JSON log event line, as `--progress json` writes it.
///
/// The launcher parses these lines. The launcher test calls this function, so
/// a field rename here breaks that test.
#[doc(hidden)]
#[must_use]
pub fn log_json_line(message: &str, file: Option<&str>, index: Option<usize>) -> String {
    log_json(message, file, index)
}

/// JSON progress event line, as `--progress json` writes it.
#[doc(hidden)]
#[must_use]
pub fn progress_json_line(fraction: f64, file: Option<&str>, index: Option<usize>) -> String {
    progress_json(fraction, file, index)
}

/// JSON error event line, as `--progress json` writes it.
#[doc(hidden)]
#[must_use]
pub fn error_json_line(message: &str, file: Option<&str>, index: Option<usize>) -> String {
    error_json(message, file, index)
}

/// JSON export result line, as the export command writes it to standard output.
///
/// The launcher parses these lines. The launcher test calls this function, so a
/// field rename here breaks that test.
#[doc(hidden)]
#[must_use]
pub fn export_json_line(
    input: &str,
    output: &str,
    index: usize,
    duration_ms: u64,
    event_count: u64,
) -> String {
    serde_json::json!({
        "input": input,
        "output": output,
        "index": index,
        "durationMs": duration_ms,
        "eventCount": event_count,
    })
    .to_string()
}

/// Facts of one converted demo, for its standard-output line.
#[doc(hidden)]
#[derive(Debug, Clone, Default)]
pub struct PackLine {
    /// Size of the demo.
    pub input_bytes: u64,
    /// Size of the pack file.
    pub output_bytes: u64,
    /// Duration of the replay, when the file has one.
    pub duration_ms: Option<u64>,
    /// Timeline events of the replay.
    pub events: u64,
    /// True when an earlier file was kept.
    pub skipped: bool,
    /// Reason why the file has no replay.
    pub no_replay: Option<String>,
}

/// JSON result line of one converted demo.
///
/// The launcher parses these lines. The launcher test calls this function, so a
/// field rename here breaks that test.
#[doc(hidden)]
#[must_use]
pub fn pack_json_line(input: &str, output: &str, index: usize, facts: &PackLine) -> String {
    serde_json::json!({
        "input": input,
        "output": output,
        "index": index,
        "durationMs": facts.duration_ms,
        "eventCount": facts.events,
        "inputBytes": facts.input_bytes,
        "outputBytes": facts.output_bytes,
        "skipped": facts.skipped,
        "noReplay": facts.no_replay,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_the_replay_clock() {
        assert_eq!(clock(0), "0:00:00.000");
        assert_eq!(clock(61_234), "0:01:01.234");
        assert_eq!(clock(3_725_000), "1:02:05.000");
    }

    #[test]
    fn rounds_fractions_to_four_decimals() {
        assert_eq!(round4(0.0), 0.0);
        assert_eq!(round4(0.123_456), 0.123_5);
        assert_eq!(round4(1.0), 1.0);
    }

    #[test]
    fn builds_one_json_object_per_event() {
        assert_eq!(
            log_json("ready", None, None),
            r#"{"event":"log","message":"ready"}"#
        );
        assert_eq!(
            progress_json(0.25, Some("a.dem"), Some(2)),
            r#"{"event":"progress","file":"a.dem","fraction":0.25,"index":2}"#
        );
        assert_eq!(
            error_json("broken", Some("a.dem"), Some(0)),
            r#"{"event":"error","file":"a.dem","index":0,"message":"broken"}"#
        );
    }
}
