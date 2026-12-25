//! Runs of parser child processes: one export batch, or one child per task.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::poll::{poll_export_batch, poll_tasks};
use super::process::{OutputFolder, spawn_job};
use super::{DemoTask, JobHandle, PerTaskJob, TaskKind, TaskState};
use crate::args::{
    chat_args, cli_command, export_batch_args, players_args, restore_args, trim_args,
};
use crate::wire::{ExtractKind, PackKind};

/// One active export run.
pub(crate) struct ExportRun {
    tasks: Vec<DemoTask>,
    mode: RunMode,
    /// True once every child reported done.
    ///
    /// Task states alone cannot decide this: an indexed error fails one task
    /// while the batch child still runs.
    finished: bool,
}

/// Child process layout for a run.
enum RunMode {
    /// One export child process for every replay task.
    ExportBatch(BatchState),
    /// One child process per task.
    PerTask(Vec<TaskJob>),
}

/// State of the single export batch child.
pub(super) struct BatchState {
    pub(super) job: Box<dyn JobHandle>,
    pub(super) last_error: Option<String>,
    pub(super) last_text: Option<String>,
}

/// State of one per-task child.
pub(super) struct TaskJob {
    pub(super) index: usize,
    pub(super) job: Box<dyn JobHandle>,
    pub(super) last_error: Option<String>,
    pub(super) last_text: Option<String>,
}

impl ExportRun {
    /// Start one export batch child for replay tasks.
    ///
    /// `list` is a file with the demo paths in the order of the tasks.
    pub(crate) fn export_batch(
        tasks: Vec<DemoTask>,
        (list, contents): (&Path, PackKind),
        output_dir: &Path,
        maps_cache: &Path,
        maps_dirs: &[PathBuf],
        keep_maps: bool,
        cwd: &Path,
    ) -> Result<Self, String> {
        let mut args = export_batch_args(&[], output_dir, maps_cache, maps_dirs, keep_maps);
        args.push("--input-list".into());
        args.push(list.into());
        args.push("--contents".into());
        args.push(contents.flag().into());
        // The extra maps folder belongs to the user. The job only reads it, so
        // it is not searched for leftover files.
        let outputs = [output_dir, maps_cache]
            .map(|path| OutputFolder {
                path: path.to_path_buf(),
                nested: false,
            })
            .to_vec();
        let job = spawn_job(&launcher_arguments(&args)?, cwd, outputs);
        Ok(Self {
            tasks,
            mode: RunMode::ExportBatch(BatchState {
                job,
                last_error: None,
                last_text: None,
            }),
            finished: false,
        })
    }

    /// Start one child process for each per-task job.
    pub(crate) fn per_task(jobs: Vec<PerTaskJob>, cwd: &Path) -> Result<Self, String> {
        let mut tasks = Vec::with_capacity(jobs.len());
        let mut records = Vec::with_capacity(jobs.len());
        for (index, job) in jobs.into_iter().enumerate() {
            let mut task = job.task;
            task.started = Some(Instant::now());
            let args = match task.kind {
                TaskKind::Replay => {
                    return Err("a replay task cannot run in its own child process".to_owned());
                }
                TaskKind::Restore => restore_args(&task.demo, &job.output),
                TaskKind::Extract(ExtractKind::Chat) => chat_args(&task.demo, &job.output),
                TaskKind::Extract(ExtractKind::Players) => players_args(&task.demo, &job.output),
                TaskKind::Trim {
                    start_ms,
                    end_ms,
                    style,
                } => trim_args(&task.demo, &job.output, start_ms, end_ms, style),
            };
            let folder = match task.kind {
                TaskKind::Trim { .. } | TaskKind::Restore => Some(job.output.as_path()),
                TaskKind::Replay | TaskKind::Extract(_) => job.output.parent(),
            };
            let outputs = folder
                .map(|path| OutputFolder {
                    path: path.to_path_buf(),
                    nested: false,
                })
                .into_iter()
                .collect();
            records.push(TaskJob {
                index,
                job: spawn_job(&launcher_arguments(&args)?, cwd, outputs),
                last_error: None,
                last_text: None,
            });
            tasks.push(task);
        }
        Ok(Self {
            tasks,
            mode: RunMode::PerTask(records),
            finished: false,
        })
    }

    /// Tasks in display order.
    #[must_use]
    pub(crate) fn tasks(&self) -> &[DemoTask] {
        &self.tasks
    }

    /// Drain job events and advance finished jobs.
    ///
    /// Returns the new log lines as `(demo name, message)` pairs.
    pub(crate) fn poll(&mut self) -> Vec<(String, String)> {
        let mut logs = Vec::new();
        let Self {
            tasks,
            mode,
            finished,
        } = self;
        let done = match mode {
            RunMode::ExportBatch(batch) => poll_export_batch(tasks, batch, &mut logs),
            RunMode::PerTask(jobs) => poll_tasks(tasks, jobs, &mut logs),
        };
        *finished |= done;
        logs
    }

    /// True after every child of the run exited, or after `stop`.
    #[must_use]
    pub(crate) fn is_finished(&self) -> bool {
        self.finished
    }

    /// True while a child runs, also when no poll saw its exit yet.
    ///
    /// Reads the child states only; the next poll still gets every event.
    pub(crate) fn has_running_child(&mut self) -> bool {
        !self.finished
            && match &mut self.mode {
                RunMode::ExportBatch(batch) => !batch.job.is_done(),
                RunMode::PerTask(jobs) => jobs.iter_mut().any(|record| !record.job.is_done()),
            }
    }

    /// Kill active children and fail unfinished tasks.
    pub(crate) fn stop(&mut self) {
        match &mut self.mode {
            RunMode::ExportBatch(batch) => batch.job.kill(),
            RunMode::PerTask(jobs) => {
                for record in jobs.iter_mut() {
                    record.job.kill();
                }
            }
        }
        for task in &mut self.tasks {
            if matches!(task.state, TaskState::Running) {
                task.state = TaskState::Failed("Stopped".to_owned());
                task.ended = Some(Instant::now());
            }
        }
        self.finished = true;
    }
}

impl Drop for ExportRun {
    /// Stop the children when a run is dropped without `stop`.
    fn drop(&mut self) {
        self.stop();
    }
}

/// Build a full launcher command line for parser arguments.
fn launcher_arguments(args: &[OsString]) -> Result<Vec<OsString>, String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("Cannot find the launcher executable: {error}."))?;
    Ok(cli_command(&exe, args))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{BatchState, ExportRun, RunMode};
    use crate::jobs::{DemoTask, JobEvent, JobHandle, TaskKind, TaskState};
    use crate::wire::ExtractKind;

    /// Child stand-in that becomes done after a scripted number of polls.
    struct FakeJob {
        events: Vec<JobEvent>,
        polls: usize,
        done_after: usize,
        code: Option<i32>,
    }

    impl JobHandle for FakeJob {
        fn drain_events(&mut self) -> Vec<JobEvent> {
            std::mem::take(&mut self.events)
        }
        fn is_done(&mut self) -> bool {
            self.polls += 1;
            self.polls >= self.done_after
        }
        fn exit_code(&mut self) -> Option<i32> {
            self.code
        }
        fn kill(&mut self) {}
    }

    fn task(name: &str) -> DemoTask {
        DemoTask::new(
            name.to_owned(),
            PathBuf::from(name),
            TaskKind::Extract(ExtractKind::Chat),
        )
    }

    #[test]
    fn an_indexed_error_keeps_the_run_busy_until_the_child_is_done() {
        let mut run = ExportRun {
            tasks: vec![task("a.dem"), task("b.dem")],
            mode: RunMode::ExportBatch(BatchState {
                job: Box::new(FakeJob {
                    events: vec![JobEvent::Error {
                        message: "bad demo".to_owned(),
                        index: Some(0),
                    }],
                    polls: 0,
                    done_after: 2,
                    code: Some(2),
                }),
                last_error: None,
                last_text: None,
            }),
            finished: false,
        };

        assert!(!run.is_finished());
        run.poll();
        assert_eq!(
            run.tasks()[0].state,
            TaskState::Failed("bad demo".to_owned())
        );
        assert!(
            !run.is_finished(),
            "an indexed error must not finish a running child"
        );

        run.poll();
        assert!(run.is_finished());
        assert_eq!(
            run.tasks()[1].state,
            TaskState::Failed("exit code 2".to_owned())
        );
    }

    #[test]
    fn stop_fails_every_unfinished_task() {
        let mut run = ExportRun {
            tasks: vec![task("a.dem")],
            mode: RunMode::ExportBatch(BatchState {
                job: Box::new(FakeJob {
                    events: Vec::new(),
                    polls: 0,
                    done_after: usize::MAX,
                    code: None,
                }),
                last_error: None,
                last_text: None,
            }),
            finished: false,
        };
        run.stop();
        assert!(run.is_finished());
        assert_eq!(
            run.tasks()[0].state,
            TaskState::Failed("Stopped".to_owned())
        );
    }
}
