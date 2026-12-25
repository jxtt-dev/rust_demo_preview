//! `rdp-cli` command line library: argument parsing and command execution.
//!
//! `run_from_args` parses one argument list, runs the selected subcommand,
//! and maps the result to a process exit code.

mod args;
mod batch;
mod commands;
mod maps;
mod output;
mod progress;

use clap::Parser;

use crate::commands::execute;

/// Parsed command line. Callers that forward arguments can check them with
/// `Cli::try_parse_from`.
pub use crate::args::Cli;

/// JSON event lines, as `--progress json` writes them.
///
/// The launcher parses these lines, and its test uses these builders.
#[doc(hidden)]
pub use crate::progress::{
    PackLine, error_json_line, export_json_line, log_json_line, pack_json_line, progress_json_line,
};

/// Parse the arguments, run the command, and return the exit code.
///
/// The first item is the program name, as `std::env::args_os` returns it; the
/// rest are the command arguments. Returns `0` on success and `2` on any
/// failure, after the error goes to standard error in the selected progress
/// format. Clap writes its own message and exits the process for `--help`,
/// `--version`, and argument errors.
pub fn run_from_args(args: &[std::ffi::OsString]) -> i32 {
    let cli = Cli::parse_from(args);
    match execute(&cli) {
        Ok(code) => code,
        Err(error) => {
            cli.progress_reporter().error(&format!("{error:#}"));
            2
        }
    }
}
