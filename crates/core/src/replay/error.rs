//! Replay and export failures.
//!
//! [`ReplayError`] covers every failure of this module: query rules, archive
//! content, export pipeline stages, and the demo, decode, map, contract, and
//! ZIP errors that those stages wrap. [`ArchiveError`] holds one archive rule
//! with the entry path, value, and limit that show why the rule failed.

use std::fmt;
use std::path::PathBuf;

use crate::contract::ContractError;
use crate::demo::DemoError;
use crate::terrain::MapError;

/// Replay archive, query, or export failure.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReplayError {
    /// Query arguments are malformed or fall outside the recording.
    #[error(transparent)]
    Query(#[from] QueryError),
    /// Archive bytes or derived parts break a format rule.
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    /// Export pipeline stage failed.
    #[error(transparent)]
    Pipeline(#[from] PipelineError),
    /// Replay violates the version-1 contract.
    #[error(transparent)]
    Contract(#[from] ContractError),
    /// Demo container cannot be read.
    #[error(transparent)]
    Demo(#[from] DemoError),
    /// Packet decoding failed.
    #[error(transparent)]
    Decode(#[from] crate::decode::DecodeError),
    /// Map or terrain handling failed.
    #[error(transparent)]
    Map(#[from] MapError),
    /// The map download failed.
    #[error("map download failed: {0}")]
    MapDownload(String),
    /// Archive ZIP handling failed.
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
    /// Underlying IO failure for a named path.
    #[error("i/o error for {}", path.display())]
    Io {
        /// Path of the file that failed.
        path: PathBuf,
        /// Underlying failure.
        #[source]
        source: std::io::Error,
    },
}

impl ReplayError {
    /// Build an IO failure that names the file.
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

/// One archive rule that a replay breaks.
///
/// The message names the entry path when the failure belongs to one entry, or
/// the archive part otherwise. It also names the value and the limit when the
/// rule is a bound.
#[derive(Debug)]
pub struct ArchiveError {
    context: &'static str,
    path: Option<String>,
    rule: &'static str,
    value: Option<String>,
    max: Option<u64>,
    detail: Option<String>,
}

impl ArchiveError {
    /// Build a failure for an archive part and the rule it breaks.
    pub(crate) fn new(context: &'static str, rule: &'static str) -> Self {
        Self {
            context,
            path: None,
            rule,
            value: None,
            max: None,
            detail: None,
        }
    }

    /// A malformed ZIP central directory or end record.
    pub(crate) fn zip_directory() -> Self {
        Self::new(
            "ZIP archive",
            "the directory is malformed or uses an unsupported layout",
        )
    }

    /// Attach the archive entry path.
    pub(crate) fn at(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    /// Attach the value that broke the rule.
    pub(crate) fn value(mut self, value: impl std::fmt::Display) -> Self {
        self.value = Some(value.to_string());
        self
    }

    /// Attach the limit that the value exceeded.
    pub(crate) fn max(mut self, max: u64) -> Self {
        self.max = Some(max);
        self
    }

    /// Attach extra detail, such as a parser message.
    pub(crate) fn detail(mut self, detail: impl std::fmt::Display) -> Self {
        self.detail = Some(detail.to_string());
        self
    }
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let head = self.path.as_deref().unwrap_or(self.context);
        write!(f, "{head}: {}", self.rule)?;
        if let Some(value) = &self.value {
            write!(f, " ({value})")?;
        }
        if let Some(max) = self.max {
            write!(f, " (limit {max})")?;
        }
        if let Some(detail) = &self.detail {
            write!(f, ": {detail}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ArchiveError {}

/// Query arguments the archive cannot answer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum QueryError {
    /// Event cursor is neither -1 nor a safe non-negative integer.
    #[error("event cursor {cursor} must be -1 or a safe integer")]
    Cursor {
        /// Rejected cursor value.
        cursor: i64,
    },
    /// Query time is outside the recording.
    #[error("query time {t_ms} ms is outside the recording")]
    Time {
        /// Rejected time in milliseconds.
        t_ms: u64,
    },
    /// Chat range is reversed or extends past the recording.
    #[error("range {from_ms}..{to_ms} ms must lie within the recording with from <= to")]
    Range {
        /// Range start in milliseconds.
        from_ms: u64,
        /// Range end in milliseconds.
        to_ms: u64,
    },
    /// Inclusive endpoint was requested before the recording end.
    #[error("inclusive endpoint is allowed only at the recording duration")]
    InclusiveEndpoint,
    /// A time filter was requested for a demo, which has no catalog times.
    #[error("a time filter needs a replay archive")]
    TimeNeedsArchive,
}

/// Export pipeline faults that are not caused by the input content.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PipelineError {
    /// A pipeline stage ended early, usually because a later stage failed.
    #[error("{stage} stage stopped before the export finished")]
    StageStopped {
        /// Name of the stage that stopped.
        stage: &'static str,
    },
    /// A pipeline thread panicked.
    #[error("{stage} thread panicked")]
    StagePanicked {
        /// Name of the thread that panicked.
        stage: &'static str,
    },
    /// The archive thread stopped without receiving a finish request.
    #[error("export pipeline ended without a finish request")]
    Unfinished,
    /// Serializing an export record failed.
    #[error("failed to encode {what}")]
    Encode {
        /// Record label for the message.
        what: &'static str,
        /// Underlying serialization error.
        #[source]
        source: serde_json::Error,
    },
}
