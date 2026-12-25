//! Child command line construction and trim window validation.
//!
//! Every command line starts with the parser subcommand. `cli_command` adds
//! the `--cli` flag that makes the launcher forward the line to the CLI.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use demo_parser_core::limits::MAX_DURATION_MS;
use demo_parser_core::time::{format_seconds_label, parse_seconds};

use crate::wire::TrimStyle;

/// Build the child command line for one parser call.
#[must_use]
pub(crate) fn cli_command(exe: &Path, cli_args: &[OsString]) -> Vec<OsString> {
    let mut command = Vec::with_capacity(cli_args.len() + 2);
    command.push(exe.as_os_str().to_os_string());
    command.push(OsString::from("--cli"));
    command.extend(cli_args.iter().cloned());
    command
}

/// Build args for one replay export batch.
#[must_use]
pub(crate) fn export_batch_args(
    demos: &[std::path::PathBuf],
    output_dir: &Path,
    maps_cache: &Path,
    maps_dirs: &[PathBuf],
    keep_maps: bool,
) -> Vec<OsString> {
    let mut args = Vec::with_capacity(demos.len() + 13);
    args.push(OsString::from("export"));
    for demo in demos {
        args.push(demo.as_os_str().to_os_string());
    }
    args.push(OsString::from("-o"));
    args.push(output_dir.as_os_str().to_os_string());
    args.push(OsString::from("--cache-dir"));
    args.push(maps_cache.as_os_str().to_os_string());
    for dir in maps_dirs {
        args.push(OsString::from("--maps-dir"));
        args.push(dir.as_os_str().to_os_string());
    }
    args.push(OsString::from(format!("--keep-maps={keep_maps}")));
    args.push(OsString::from("--allow-download"));
    args.push(OsString::from("-v"));
    args.push(OsString::from("--progress"));
    args.push(OsString::from("json"));
    args
}

/// Build args that restore the demo of one rustpack file.
#[must_use]
pub(crate) fn restore_args(pack: &Path, demo_dir: &Path) -> Vec<OsString> {
    let mut args = vec![OsString::from("restore")];
    args.push(pack.as_os_str().to_os_string());
    args.push(OsString::from("-o"));
    args.push(demo_dir.as_os_str().to_os_string());
    args.push(OsString::from("-v"));
    args.push(OsString::from("--progress"));
    args.push(OsString::from("json"));
    args
}

/// Build args for one player catalog extraction.
#[must_use]
pub(crate) fn players_args(demo: &Path, output: &Path) -> Vec<OsString> {
    let mut args = vec![OsString::from("players")];
    args.push(demo.as_os_str().to_os_string());
    args.push(OsString::from("-o"));
    args.push(output.as_os_str().to_os_string());
    args.push(OsString::from("-v"));
    args.push(OsString::from("--progress"));
    args.push(OsString::from("json"));
    args
}

/// Build args for one chat extraction.
#[must_use]
pub(crate) fn chat_args(demo: &Path, output: &Path) -> Vec<OsString> {
    let mut args = vec![OsString::from("chat")];
    args.push(demo.as_os_str().to_os_string());
    args.push(OsString::from("-o"));
    args.push(output.as_os_str().to_os_string());
    args.push(OsString::from("-v"));
    args.push(OsString::from("--progress"));
    args.push(OsString::from("json"));
    args
}

/// Build args for one trim run.
#[must_use]
pub(crate) fn trim_args(
    demo: &Path,
    output_dir: &Path,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    style: TrimStyle,
) -> Vec<OsString> {
    let mut args = vec![
        OsString::from("trim"),
        demo.as_os_str().to_os_string(),
        OsString::from("-o"),
        output_dir.as_os_str().to_os_string(),
        OsString::from("--style"),
        OsString::from(style.as_str()),
    ];
    if let Some(start) = start_ms.filter(|value| *value > 0) {
        args.push(OsString::from("--start"));
        args.push(OsString::from(format_seconds_label(start)));
    }
    if let Some(end) = end_ms {
        args.push(OsString::from("--end"));
        args.push(OsString::from(format_seconds_label(end)));
    }
    args.push(OsString::from("-v"));
    args.push(OsString::from("--progress"));
    args.push(OsString::from("json"));
    args
}

/// Build args for the viewer asset fetch.
#[must_use]
pub(crate) fn fetch_args(out_dir: &Path) -> Vec<OsString> {
    vec![
        OsString::from("assets"),
        OsString::from("fetch"),
        OsString::from("--out"),
        out_dir.as_os_str().to_os_string(),
        OsString::from("-v"),
        OsString::from("--progress"),
        OsString::from("json"),
    ]
}

/// Validated trim window in exact milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TrimWindow {
    /// Kept window start in milliseconds. `None` means the recording start.
    pub(crate) start_ms: Option<u64>,
    /// Kept window end in milliseconds. `None` means the recording end.
    pub(crate) end_ms: Option<u64>,
}

/// Validate the two trim timestamp texts from the frontend.
///
/// Empty text means "not set". Every other value must be a finite number of
/// seconds in `[0, 2700]` that resolves to whole milliseconds. The returned
/// error text goes to the user unchanged.
pub(crate) fn validate_trim_timestamps(
    start_text: Option<&str>,
    end_text: Option<&str>,
) -> Result<TrimWindow, String> {
    let start_ms = parse_trim_bound(start_text)?;
    let end_ms = parse_trim_bound(end_text)?;
    if end_ms == Some(0) {
        return Err(if start_ms.unwrap_or(0) == 0 {
            "End must be greater than 0.".to_owned()
        } else {
            "End must be after start.".to_owned()
        });
    }
    if let (Some(start), Some(end)) = (start_ms, end_ms)
        && start >= end
    {
        return Err("Start must be before end.".to_owned());
    }
    if start_ms.unwrap_or(0) == 0 && end_ms.is_none() {
        let nothing_given = start_text.is_none_or(|text| text.trim().is_empty())
            && end_text.is_none_or(|text| text.trim().is_empty());
        return Err(if nothing_given {
            "Specify a start or end timestamp.".to_owned()
        } else {
            "The window must cut at least one side.".to_owned()
        });
    }
    Ok(TrimWindow { start_ms, end_ms })
}

/// Parse one trim bound into whole milliseconds.
fn parse_trim_bound(text: Option<&str>) -> Result<Option<u64>, String> {
    let Some(text) = text else {
        return Ok(None);
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let milliseconds =
        parse_seconds(trimmed).map_err(|_| format!("Invalid timestamp: '{text}'."))?;
    if milliseconds > MAX_DURATION_MS {
        return Err(format!(
            "Timestamps must be in [0, {}].",
            MAX_DURATION_MS / 1000
        ));
    }
    Ok(Some(milliseconds))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    use clap::Parser;

    use super::{
        TrimWindow, chat_args, cli_command, export_batch_args, fetch_args, format_seconds_label,
        parse_seconds, players_args, trim_args, validate_trim_timestamps,
    };
    use crate::launch::{LaunchMode, detect_launch_mode};
    use crate::wire::TrimStyle;

    /// One trim input pair and its expected result.
    type Case = (
        Option<&'static str>,
        Option<&'static str>,
        Result<TrimWindow, &'static str>,
    );

    const CASES: &[Case] = &[
        (None, None, Err("Specify a start or end timestamp.")),
        (
            Some(""),
            Some("  "),
            Err("Specify a start or end timestamp."),
        ),
        (
            Some("0"),
            None,
            Err("The window must cut at least one side."),
        ),
        (
            Some("0"),
            Some(""),
            Err("The window must cut at least one side."),
        ),
        (
            Some("30"),
            Some("120"),
            Ok(TrimWindow {
                start_ms: Some(30_000),
                end_ms: Some(120_000),
            }),
        ),
        (
            None,
            Some("10"),
            Ok(TrimWindow {
                start_ms: None,
                end_ms: Some(10_000),
            }),
        ),
        (
            Some("30"),
            None,
            Ok(TrimWindow {
                start_ms: Some(30_000),
                end_ms: None,
            }),
        ),
        (
            Some("2700"),
            None,
            Ok(TrimWindow {
                start_ms: Some(2_700_000),
                end_ms: None,
            }),
        ),
        (
            None,
            Some("1.234"),
            Ok(TrimWindow {
                start_ms: None,
                end_ms: Some(1_234),
            }),
        ),
        (Some("-1"), None, Err("Invalid timestamp: '-1'.")),
        (
            Some("2700.001"),
            None,
            Err("Timestamps must be in [0, 2700]."),
        ),
        (None, Some("9999"), Err("Timestamps must be in [0, 2700].")),
        (Some("1.0005"), None, Err("Invalid timestamp: '1.0005'.")),
        (
            Some("1.234"),
            None,
            Ok(TrimWindow {
                start_ms: Some(1_234),
                end_ms: None,
            }),
        ),
        (None, Some("0"), Err("End must be greater than 0.")),
        (Some("0"), Some("0"), Err("End must be greater than 0.")),
        (Some("120"), Some("30"), Err("Start must be before end.")),
        (Some("30"), Some("30"), Err("Start must be before end.")),
        (Some("abc"), None, Err("Invalid timestamp: 'abc'.")),
        (None, Some("xyz"), Err("Invalid timestamp: 'xyz'.")),
        (Some("inf"), None, Err("Invalid timestamp: 'inf'.")),
    ];

    #[test]
    fn validates_trim_windows() {
        for &(start, end, expected) in CASES {
            assert_eq!(
                validate_trim_timestamps(start, end),
                expected.map_err(str::to_owned),
                "start={start:?}, end={end:?}"
            );
        }
    }

    #[test]
    fn every_child_command_line_parses_as_cli() {
        let demo = Path::new("C:/demos/Match One.dem");
        let output = Path::new("C:/output dir");
        let maps = Path::new("C:/maps");
        let commands: Vec<Vec<OsString>> = vec![
            export_batch_args(
                &[PathBuf::from(demo), PathBuf::from("C:/demos/b.dem")],
                output,
                maps,
                &[PathBuf::from("D:/my maps"), PathBuf::from("C:/Rust/maps")],
                false,
            ),
            players_args(demo, output),
            chat_args(demo, output),
            trim_args(
                demo,
                output,
                Some(30_000),
                Some(120_000),
                TrimStyle::Synthetic,
            ),
            trim_args(demo, output, None, None, TrimStyle::Simple),
            fetch_args(output),
        ];
        for args in commands {
            // Run the same path that the launcher uses: build the child
            // command line, forward it with `--cli`, and parse it as the CLI.
            let child = cli_command(Path::new("C:/app/RustDemoPreview.exe"), &args);
            let LaunchMode::Cli(forwarded) = detect_launch_mode(&child) else {
                panic!("{args:?} must forward to the CLI");
            };
            demo_parser_cli::Cli::try_parse_from(&forwarded)
                .unwrap_or_else(|error| panic!("{args:?} must parse: {error}"));
        }
    }

    #[test]
    fn seconds_labels_round_trip_through_the_cli_parser() {
        for milliseconds in [0, 1, 999, 1_000, 1_234, 2_700_000] {
            assert_eq!(
                parse_seconds(&format_seconds_label(milliseconds)),
                Ok(milliseconds),
                "{milliseconds}"
            );
        }
    }
}
