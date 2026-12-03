//! Child process events: progress, log, error, and output lines, parsed from stderr and stdout.

use serde_json::Value;

/// One progress line or message from a child process.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JobEvent {
    /// Fraction complete, with the batch file index when present.
    Progress {
        /// Fraction in `[0, 1]`.
        fraction: f64,
        /// Batch file index.
        index: Option<usize>,
    },
    /// Informational message.
    Log {
        /// Message text.
        message: String,
        /// Batch file index.
        index: Option<usize>,
    },
    /// Error message.
    Error {
        /// Message text.
        message: String,
        /// Batch file index.
        index: Option<usize>,
    },
    /// One standard output line.
    Output {
        /// Line text.
        line: String,
    },
    /// Plain standard error text that is not a JSON event.
    Text {
        /// Message text.
        message: String,
    },
}

/// Parse one standard error line from a child process.
///
/// The CLI writes JSON events with the names `progress`, `log`, and `error`
/// (`crates/cli/src/progress.rs`). Unknown shapes and plain text become
/// `JobEvent::Text`.
#[must_use]
pub(crate) fn parse_stderr_event(line: &str) -> JobEvent {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return JobEvent::Text {
            message: line.to_owned(),
        };
    };
    let Some(object) = value.as_object() else {
        return JobEvent::Text {
            message: line.to_owned(),
        };
    };
    let Some(event) = object.get("event").and_then(Value::as_str) else {
        return JobEvent::Text {
            message: line.to_owned(),
        };
    };
    let index = object
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok());
    let message = || {
        object
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    match event {
        "progress" => JobEvent::Progress {
            fraction: object
                .get("fraction")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            index,
        },
        "log" => JobEvent::Log {
            message: message(),
            index,
        },
        "error" => JobEvent::Error {
            message: message(),
            index,
        },
        _ => JobEvent::Text {
            message: line.to_owned(),
        },
    }
}

/// Control surface for one child job: a running process, or a failed spawn.
pub(crate) trait JobHandle {
    /// Take every event that arrived since the last call.
    fn drain_events(&mut self) -> Vec<JobEvent>;
    /// True after the child exited and both output readers finished.
    fn is_done(&mut self) -> bool;
    /// Exit code, or `None` while the child runs.
    fn exit_code(&mut self) -> Option<i32>;
    /// Stop the child process.
    fn kill(&mut self);
}

#[cfg(test)]
mod tests {
    use super::{JobEvent, parse_stderr_event};

    #[test]
    fn parses_every_event_name_the_cli_emits() {
        assert_eq!(
            parse_stderr_event(r#"{"event":"progress","fraction":0.25}"#),
            JobEvent::Progress {
                fraction: 0.25,
                index: None
            }
        );
        assert_eq!(
            parse_stderr_event(
                r#"{"event":"progress","fraction":0.5,"file":"C:\\demos\\a.dem","index":2}"#
            ),
            JobEvent::Progress {
                fraction: 0.5,
                index: Some(2)
            }
        );
        assert_eq!(
            parse_stderr_event(
                r#"{"event":"log","message":"validated 1,000 events","file":"a.dem","index":2}"#
            ),
            JobEvent::Log {
                message: "validated 1,000 events".to_owned(),
                index: Some(2)
            }
        );
        assert_eq!(
            parse_stderr_event(r#"{"event":"log","message":"reading"}"#),
            JobEvent::Log {
                message: "reading".to_owned(),
                index: None
            }
        );
        assert_eq!(
            parse_stderr_event(r#"{"event":"error","message":"cannot read demo","index":1}"#),
            JobEvent::Error {
                message: "cannot read demo".to_owned(),
                index: Some(1)
            }
        );
        assert_eq!(
            parse_stderr_event(r#"{"event":"error","message":"no input files"}"#),
            JobEvent::Error {
                message: "no input files".to_owned(),
                index: None
            }
        );
    }

    #[test]
    fn the_cli_progress_lines_parse_into_events() {
        use demo_parser_cli::{error_json_line, log_json_line, progress_json_line};

        // The CLI builds these lines; a field rename there breaks this test.
        for (line, want) in [
            (
                log_json_line("validated 1,000 events", Some("a.dem"), Some(2)),
                JobEvent::Log {
                    message: "validated 1,000 events".to_owned(),
                    index: Some(2),
                },
            ),
            (
                progress_json_line(0.25, None, None),
                JobEvent::Progress {
                    fraction: 0.25,
                    index: None,
                },
            ),
            (
                error_json_line("cannot read demo", Some("a.dem"), Some(0)),
                JobEvent::Error {
                    message: "cannot read demo".to_owned(),
                    index: Some(0),
                },
            ),
        ] {
            assert_eq!(parse_stderr_event(&line), want, "{line}");
        }
    }

    #[test]
    fn unknown_lines_become_text() {
        for line in [
            r#"{"a":1}"#,
            r#"{"event":"output","message":"line"}"#,
            r#"{"event":"text","message":"line"}"#,
            "plain",
            "",
        ] {
            assert_eq!(
                parse_stderr_event(line),
                JobEvent::Text {
                    message: line.to_owned()
                },
                "{line}"
            );
        }
    }
}
