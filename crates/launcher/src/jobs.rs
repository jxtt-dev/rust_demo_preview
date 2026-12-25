//! Child process jobs and run orchestration.
//!
//! `event` parses child output, `task` models one demo's work, and `run`
//! starts children and routes their events. `poll` and `process` hold the
//! routing and process-handling details.

mod event;
mod poll;
mod process;
mod run;
mod task;

pub(crate) use event::{JobEvent, JobHandle};
pub(crate) use process::{OutputFolder, spawn_job};
pub(crate) use run::ExportRun;
pub(crate) use task::{DemoTask, PackResult, PerTaskJob, TaskKind, TaskState};
