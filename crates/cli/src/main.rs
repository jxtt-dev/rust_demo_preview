//! `rdp-cli` binary: passes the process arguments to the library.

use std::ffi::OsString;

fn main() {
    let args: Vec<OsString> = std::env::args_os().collect();
    std::process::exit(demo_parser_cli::run_from_args(&args));
}
