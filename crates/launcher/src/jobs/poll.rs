//! Event routing for export batch and per-task runs.

use std::time::Instant;

use serde_json::Value;

use super::run::{BatchState, TaskJob};
use super::{DemoTask, JobEvent, PackResult, TaskState};

/// Route batch events and finish the tasks that the child left open.
///
/// Returns true when the batch child is done.
pub(super) fn poll_export_batch(
    tasks: &mut [DemoTask],
    batch: &mut BatchState,
    logs: &mut Vec<(String, String)>,
) -> bool {
    let done = batch.job.is_done();
    for event in batch.job.drain_events() {
        // The first message about a demo shows that its work has begun.
        if let JobEvent::Progress { index, .. } | JobEvent::Log { index, .. } = &event
            && let Some(task) = index.and_then(|index| tasks.get_mut(index))
        {
            task.started.get_or_insert_with(Instant::now);
        }
        match event {
            JobEvent::Progress {
                fraction,
                index: Some(index),
            } => set_fraction(tasks, index, fraction),
            JobEvent::Progress { index: None, .. } => {}
            JobEvent::Log { message, index } => {
                if let Some(index) = index {
                    push_task_log(tasks, index, &message, logs);
                } else {
                    batch.last_text = Some(message.clone());
                    push_active_logs(tasks, &message, logs);
                }
            }
            JobEvent::Error { message, index } => {
                if let Some(index) = index {
                    fail_task(tasks, index, &message);
                    push_task_log(tasks, index, &message, logs);
                } else {
                    batch.last_error = Some(message.clone());
                    push_active_logs(tasks, &message, logs);
                }
            }
            JobEvent::Output { line } => {
                if let Some(index) = stdout_index(&line)
                    && let Some(task) = tasks.get_mut(index)
                {
                    if matches!(task.state, TaskState::Running) {
                        task.pack = pack_result(&line);
                        task.state = TaskState::Done;
                        task.fraction = Some(1.0);
                        task.ended = Some(Instant::now());
                    }
                    logs.push((task.name.clone(), line));
                    continue;
                }
                push_active_logs(tasks, &line, logs);
            }
            JobEvent::Text { message } => {
                batch.last_text = Some(message.clone());
                push_active_logs(tasks, &message, logs);
            }
        }
    }
    if done {
        let code = batch.job.exit_code();
        // An indexed error names its own task. When one occurred, a later
        // batch-level message may belong to that task, so the remaining tasks
        // report the exit code instead.
        let indexed_failure = tasks
            .iter()
            .any(|task| matches!(task.state, TaskState::Failed(_)));
        let fallback = if indexed_failure {
            exit_fallback(code)
        } else {
            failure_message(
                batch.last_error.as_deref(),
                batch.last_text.as_deref(),
                code,
            )
        };
        for task in tasks
            .iter_mut()
            .filter(|task| matches!(task.state, TaskState::Running))
        {
            task.ended = Some(Instant::now());
            if code == Some(0) {
                task.state = TaskState::Done;
                task.fraction = Some(1.0);
            } else {
                task.state = TaskState::Failed(fallback.clone());
            }
        }
    }
    done
}

/// Drain events and advance every per-task child.
///
/// Returns true when every child is done.
pub(super) fn poll_tasks(
    tasks: &mut [DemoTask],
    jobs: &mut [TaskJob],
    logs: &mut Vec<(String, String)>,
) -> bool {
    let mut all_done = true;
    for record in jobs.iter_mut() {
        let index = record.index;
        let done = record.job.is_done();
        all_done &= done;
        for event in record.job.drain_events() {
            match event {
                JobEvent::Progress { fraction, .. } => set_fraction(tasks, index, fraction),
                JobEvent::Log { message, .. } | JobEvent::Text { message } => {
                    record.last_text = Some(message.clone());
                    if let Some(task) = tasks.get(index) {
                        logs.push((task.name.clone(), message));
                    }
                }
                JobEvent::Error { message, .. } => {
                    record.last_error = Some(message.clone());
                    if let Some(task) = tasks.get(index) {
                        logs.push((task.name.clone(), message));
                    }
                }
                JobEvent::Output { line } => {
                    if let Some(task) = tasks.get(index) {
                        logs.push((task.name.clone(), line));
                    }
                }
            }
        }
        let Some(task) = tasks.get_mut(index) else {
            continue;
        };
        if done && matches!(task.state, TaskState::Running) {
            let code = record.job.exit_code();
            task.ended = Some(Instant::now());
            if code == Some(0) {
                task.state = TaskState::Done;
                task.fraction = Some(1.0);
            } else {
                task.state = TaskState::Failed(failure_message(
                    record.last_error.as_deref(),
                    record.last_text.as_deref(),
                    code,
                ));
            }
        }
    }
    all_done
}

/// Set the fraction of one running task.
fn set_fraction(tasks: &mut [DemoTask], index: usize, fraction: f64) {
    if let Some(task) = tasks.get_mut(index)
        && matches!(task.state, TaskState::Running)
    {
        task.fraction = Some(fraction);
    }
}

/// Fail one running task.
fn fail_task(tasks: &mut [DemoTask], index: usize, message: &str) {
    if let Some(task) = tasks.get_mut(index)
        && matches!(task.state, TaskState::Running)
    {
        task.state = TaskState::Failed(message.to_owned());
        task.ended = Some(Instant::now());
    }
}

/// Append one message to one task log.
fn push_task_log(
    tasks: &[DemoTask],
    index: usize,
    message: &str,
    logs: &mut Vec<(String, String)>,
) {
    if let Some(task) = tasks.get(index) {
        logs.push((task.name.clone(), message.to_owned()));
    }
}

/// Append one message to every running task log.
fn push_active_logs(tasks: &[DemoTask], message: &str, logs: &mut Vec<(String, String)>) {
    for task in tasks {
        if matches!(task.state, TaskState::Running) {
            logs.push((task.name.clone(), message.to_owned()));
        }
    }
}

/// Batch file index from one standard output JSON line.
///
/// A batch result carries the `output` path and the `index` of its input; a
/// line with only an `index` field is not a result.
fn stdout_index(line: &str) -> Option<usize> {
    let value: Value = serde_json::from_str(line).ok()?;
    value.get("output")?;
    let index = value.get("index").and_then(Value::as_u64)?;
    usize::try_from(index).ok()
}

/// Sizes from the result line of one converted demo.
fn pack_result(line: &str) -> Option<PackResult> {
    let value: Value = serde_json::from_str(line).ok()?;
    Some(PackResult {
        demo_bytes: value.get("inputBytes")?.as_u64()?,
        pack_bytes: value.get("outputBytes")?.as_u64()?,
        skipped: value.get("skipped")?.as_bool()?,
        no_replay: value.get("noReplay")?.as_str().map(str::to_owned),
    })
}

/// First non-empty message, or the exit code text.
fn failure_message(error: Option<&str>, text: Option<&str>, code: Option<i32>) -> String {
    error
        .filter(|message| !message.is_empty())
        .or_else(|| text.filter(|message| !message.is_empty()))
        .map_or_else(|| exit_fallback(code), str::to_owned)
}

/// Failure text used when a child printed no earlier message.
fn exit_fallback(code: Option<i32>) -> String {
    match code {
        Some(code) => format!("exit code {code}"),
        None => "exit code unknown".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::jobs::{JobHandle, TaskKind};
    use crate::wire::ExtractKind;

    /// Child stand-in that replays scripted events and reports a fixed exit.
    struct FakeJob {
        events: Vec<JobEvent>,
        done: bool,
        code: Option<i32>,
    }

    impl JobHandle for FakeJob {
        fn drain_events(&mut self) -> Vec<JobEvent> {
            std::mem::take(&mut self.events)
        }
        fn is_done(&mut self) -> bool {
            self.done
        }
        fn exit_code(&mut self) -> Option<i32> {
            self.code
        }
        fn kill(&mut self) {}
    }

    fn fake(events: Vec<JobEvent>, done: bool, code: Option<i32>) -> Box<dyn JobHandle> {
        Box::new(FakeJob { events, done, code })
    }

    fn task(name: &str) -> DemoTask {
        DemoTask::new(
            name.to_owned(),
            PathBuf::from(name),
            TaskKind::Extract(ExtractKind::Chat),
        )
    }

    fn task_job(index: usize, job: Box<dyn JobHandle>) -> TaskJob {
        TaskJob {
            index,
            job,
            last_error: None,
            last_text: None,
        }
    }

    fn error(message: &str, index: Option<usize>) -> JobEvent {
        JobEvent::Error {
            message: message.to_owned(),
            index,
        }
    }

    #[test]
    fn per_task_error_fails_task_and_logs_under_its_name() {
        let mut tasks = vec![task("a.dem")];
        let mut jobs = vec![task_job(0, fake(vec![error("bad", None)], true, Some(1)))];
        let mut logs = Vec::new();
        assert!(poll_tasks(&mut tasks, &mut jobs, &mut logs));
        assert_eq!(tasks[0].state, TaskState::Failed("bad".to_owned()));
        assert_eq!(logs, vec![("a.dem".to_owned(), "bad".to_owned())]);
    }

    #[test]
    fn per_task_clean_exit_marks_done_and_progress_is_kept_while_running() {
        let mut tasks = vec![task("a.dem"), task("b.dem")];
        let mut jobs = vec![
            task_job(
                0,
                fake(
                    vec![JobEvent::Progress {
                        fraction: 0.25,
                        index: None,
                    }],
                    false,
                    None,
                ),
            ),
            task_job(1, fake(Vec::new(), true, Some(0))),
        ];
        let mut logs = Vec::new();
        assert!(!poll_tasks(&mut tasks, &mut jobs, &mut logs));
        assert_eq!(tasks[0].state, TaskState::Running);
        assert_eq!(tasks[0].fraction, Some(0.25));
        assert_eq!(tasks[1].state, TaskState::Done);
        assert_eq!(tasks[1].fraction, Some(1.0));
    }

    #[test]
    fn per_task_last_error_wins_when_exit_arrives_with_it() {
        let mut tasks = vec![task("a.dem")];
        let mut jobs = vec![task_job(
            0,
            fake(
                vec![error("first", None), error("last", None)],
                true,
                Some(2),
            ),
        )];
        let mut logs = Vec::new();
        poll_tasks(&mut tasks, &mut jobs, &mut logs);
        assert_eq!(tasks[0].state, TaskState::Failed("last".to_owned()));
    }

    #[test]
    fn export_batch_routes_indexed_events_to_their_demo() {
        let mut tasks = vec![task("a.dem"), task("b.dem")];
        let mut batch = BatchState {
            job: fake(
                vec![
                    JobEvent::Progress {
                        fraction: 0.5,
                        index: Some(1),
                    },
                    JobEvent::Log {
                        message: "hi".to_owned(),
                        index: Some(1),
                    },
                    JobEvent::Output {
                        line: demo_parser_cli::export_json_line(
                            "a.dem",
                            "out/a.rustreplay",
                            0,
                            1_000,
                            10,
                        ),
                    },
                    error("bad", Some(1)),
                ],
                false,
                None,
            ),
            last_error: None,
            last_text: None,
        };
        let mut logs = Vec::new();
        assert!(!poll_export_batch(&mut tasks, &mut batch, &mut logs));
        assert_eq!(tasks[0].state, TaskState::Done);
        assert_eq!(tasks[1].state, TaskState::Failed("bad".to_owned()));
        assert_eq!(tasks[1].fraction, Some(0.5));
        assert!(logs.contains(&("b.dem".to_owned(), "hi".to_owned())));
        assert!(logs.contains(&("b.dem".to_owned(), "bad".to_owned())));
    }

    #[test]
    fn a_converted_demo_shows_its_sizes() {
        let line = |facts| demo_parser_cli::pack_json_line("a.dem", "out/a.rustpack", 0, &facts);
        let facts = demo_parser_cli::PackLine {
            input_bytes: 114_000_000,
            output_bytes: 56_000_000,
            ..Default::default()
        };
        let skipped = demo_parser_cli::PackLine {
            skipped: true,
            ..facts.clone()
        };
        let larger = demo_parser_cli::PackLine {
            input_bytes: 4_733_759,
            output_bytes: 6_600_000,
            ..facts.clone()
        };
        let broken = demo_parser_cli::PackLine {
            no_replay: Some("cut off".to_owned()),
            ..facts.clone()
        };
        for (facts, text) in [
            (facts, "Done: 53.41 MiB, demo 108.72 MiB"),
            (skipped, "Already converted: 53.41 MiB, demo 108.72 MiB"),
            (
                larger,
                "Done: 6.29 MiB, demo 4.51 MiB, larger than the demo",
            ),
            (broken, "Stored without a replay: cut off"),
        ] {
            let mut tasks = vec![DemoTask::new(
                "a.dem".to_owned(),
                PathBuf::from("a.dem"),
                TaskKind::Replay,
            )];
            assert_eq!(tasks[0].status_text(), "Waiting");
            let log = JobEvent::Log {
                message: "converting".to_owned(),
                index: Some(0),
            };
            let mut batch = BatchState {
                job: fake(vec![log], false, None),
                last_error: None,
                last_text: None,
            };
            poll_export_batch(&mut tasks, &mut batch, &mut Vec::new());
            assert_eq!(tasks[0].status_text(), "Converting");
            batch.job = fake(vec![JobEvent::Output { line: line(facts) }], false, None);
            poll_export_batch(&mut tasks, &mut batch, &mut Vec::new());
            assert_eq!(tasks[0].status_text(), text);
        }
    }

    #[test]
    fn export_batch_ignores_stdout_lines_without_an_output_path() {
        let mut tasks = vec![task("a.dem")];
        let mut batch = BatchState {
            job: fake(
                vec![JobEvent::Output {
                    line: r#"{"index":0}"#.to_owned(),
                }],
                false,
                None,
            ),
            last_error: None,
            last_text: None,
        };
        let mut logs = Vec::new();
        poll_export_batch(&mut tasks, &mut batch, &mut logs);
        assert_eq!(tasks[0].state, TaskState::Running);
    }

    #[test]
    fn export_batch_exit_failure_uses_last_message_or_exit_code() {
        let mut tasks = vec![task("a.dem")];
        let mut batch = BatchState {
            job: fake(Vec::new(), true, Some(3)),
            last_error: None,
            last_text: None,
        };
        poll_export_batch(&mut tasks, &mut batch, &mut Vec::new());
        assert_eq!(tasks[0].state, TaskState::Failed("exit code 3".to_owned()));

        let mut tasks = vec![task("a.dem")];
        let mut batch = BatchState {
            job: fake(
                vec![JobEvent::Text {
                    message: "disk full".to_owned(),
                }],
                true,
                Some(1),
            ),
            last_error: None,
            last_text: None,
        };
        poll_export_batch(&mut tasks, &mut batch, &mut Vec::new());
        assert_eq!(tasks[0].state, TaskState::Failed("disk full".to_owned()));
    }

    #[test]
    fn export_batch_keeps_a_batch_error_off_tasks_that_failed_by_index() {
        let mut tasks = vec![task("a.dem"), task("b.dem")];
        let mut batch = BatchState {
            job: fake(
                vec![error("bad demo", Some(0)), error("disk full", None)],
                true,
                Some(2),
            ),
            last_error: None,
            last_text: None,
        };
        poll_export_batch(&mut tasks, &mut batch, &mut Vec::new());
        assert_eq!(tasks[0].state, TaskState::Failed("bad demo".to_owned()));
        assert_eq!(tasks[1].state, TaskState::Failed("exit code 2".to_owned()));
    }

    #[test]
    fn export_batch_clean_exit_finishes_remaining_tasks() {
        let mut tasks = vec![task("a.dem")];
        let mut batch = BatchState {
            job: fake(Vec::new(), true, Some(0)),
            last_error: None,
            last_text: None,
        };
        poll_export_batch(&mut tasks, &mut batch, &mut Vec::new());
        assert_eq!(tasks[0].state, TaskState::Done);
        assert_eq!(tasks[0].fraction, Some(1.0));
    }
}
