//! Launcher binary: command forwarding and desktop window host.
//!
//! A first `--cli` argument forwards every later argument to the parser
//! command line. Without it, the process starts the desktop window.
//!
//! A first `--serve` argument starts only the viewer server; see [`serve`].
//!
//! The `--cli` mode is internal. The launcher starts itself as a child process
//! in this mode to run the parser, so the release needs one executable. It is
//! not a user interface: the release is a GUI-subsystem program, and a console
//! shell does not wait for it. Users run `rdp-cli.exe` instead.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("the launcher is Windows-only");

mod args;
mod jobs;
mod keep;
mod launch;
mod limits;
mod live;
mod paths;
mod rpc;
mod serve;
mod state;
mod viewer_server;
mod window;
mod wire;

use std::ffi::OsString;

#[cfg(windows)]
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};

/// Title of the startup error dialog.
const ERROR_TITLE: &str = "Rust Demo Preview Launcher";

/// Attaches the parent terminal console so CLI output is visible in the GUI subsystem.
#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "AttachConsole is a Win32 call that windows-sys exposes only as unsafe"
)]
fn attach_parent_console() {
    // SAFETY: AttachConsole takes a process ID by value and touches no caller memory.
    // It fails when the parent has no console; the process then runs without output.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().collect();
    match launch::detect_launch_mode(&args) {
        launch::LaunchMode::Cli(cli_args) => {
            #[cfg(windows)]
            attach_parent_console();
            std::process::exit(demo_parser_cli::run_from_args(&cli_args));
        }
        launch::LaunchMode::Serve(options) => {
            #[cfg(windows)]
            attach_parent_console();
            std::process::exit(serve::run(&options));
        }
        launch::LaunchMode::Gui => {
            if let Err(error) = window::run() {
                rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Error)
                    .set_title(ERROR_TITLE)
                    .set_description(error.to_string())
                    .show();
                std::process::exit(1);
            }
        }
    }
}
