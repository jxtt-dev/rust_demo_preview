//! Demo tasks: the work requested for one demo and its lifecycle state.

use std::path::PathBuf;
use std::time::Instant;

use crate::wire::{ExtractKind, TrimStyle};

/// Work done by one demo task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskKind {
    /// Replay archive export in one batch child.
    Replay,
    /// Chat or player extraction in its own child.
    Extract(ExtractKind),
    /// Trim in its own child.
    Trim {
        /// Window start in milliseconds. `None` means the recording start.
        start_ms: Option<u64>,
        /// Window end in milliseconds. `None` means the recording end.
        end_ms: Option<u64>,
        /// Baseline style.
        style: TrimStyle,
    },
}

/// Lifecycle state of one demo task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TaskState {
    /// Work in progress.
    Running,
    /// Work finished without error.
    Done,
    /// Work failed with a user-facing message.
    Failed(String),
}

impl TaskState {
    /// Frontend state name.
    fn name(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed(_) => "failed",
        }
    }
}

/// One demo queued for a run.
#[derive(Debug, Clone)]
pub(crate) struct DemoTask {
    pub(crate) name: String,
    pub(crate) demo: PathBuf,
    pub(crate) kind: TaskKind,
    /// Progress fraction in `[0, 1]`, when known.
    pub(crate) fraction: Option<f64>,
    pub(crate) state: TaskState,
    pub(crate) started: Option<Instant>,
    pub(crate) ended: Option<Instant>,
}

impl DemoTask {
    /// Build a task in the running state.
    pub(crate) fn new(name: String, demo: PathBuf, kind: TaskKind) -> Self {
        Self {
            name,
            demo,
            kind,
            fraction: None,
            state: TaskState::Running,
            started: None,
            ended: None,
        }
    }

    /// Text shown next to the progress bar.
    #[must_use]
    pub(crate) fn status_text(&self) -> String {
        match &self.state {
            TaskState::Running => match self.kind {
                TaskKind::Replay => "Exporting".to_owned(),
                TaskKind::Extract(_) => "Extracting".to_owned(),
                TaskKind::Trim { .. } => "Trimming".to_owned(),
            },
            TaskState::Done => "Done".to_owned(),
            TaskState::Failed(message) => format!("Failed: {message}"),
        }
    }

    /// Frontend state name.
    #[must_use]
    pub(crate) fn state_name(&self) -> &'static str {
        self.state.name()
    }
}

/// One demo with work that runs in its own child process.
pub(crate) struct PerTaskJob {
    pub(super) task: DemoTask,
    /// Output file, or output folder for a trim.
    pub(super) output: PathBuf,
}

impl PerTaskJob {
    /// Build one demo row and its output path.
    pub(crate) fn new(name: String, demo: PathBuf, kind: TaskKind, output: PathBuf) -> Self {
        Self {
            task: DemoTask::new(name, demo, kind),
            output,
        }
    }

    /// Display name of this task row.
    pub(crate) fn name(&self) -> &str {
        &self.task.name
    }
}
