//! Viewer server without the launcher window, for tests of the viewer.
//!
//! `RustDemoPreview.exe --serve <project folder> <demo folder> <maps folder>
//! <port> [Rust folder]` serves the built viewer until standard input closes, and writes the
//! server log to standard output. It is not a user interface.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;

use demo_parser_assets::LocalSource;
use demo_parser_assets::map::MapSettings;

use crate::live::LiveSessions;
use crate::paths::ViewerPaths;
use crate::viewer_server::{ViewerLog, ViewerServer};

/// Serve until standard input closes, and return the process exit code.
pub(crate) fn run(args: &[OsString]) -> i32 {
    let ([project, demos, maps, port, rest @ ..], true) = (args, args.len() <= 5) else {
        report("usage: --serve <project folder> <demo folder> <maps folder> <port> [Rust folder]");
        return 2;
    };
    let Some(port) = port.to_str().and_then(|port| port.parse().ok()) else {
        report("the port is not a number");
        return 2;
    };
    let paths = ViewerPaths::new(&PathBuf::from(project));
    let maps = MapSettings {
        cache_dir: Some(maps.into()),
        detect_installs: true,
        ..MapSettings::default()
    };
    let live = Arc::new(LiveSessions::new(demos.into(), maps));
    let log = ViewerLog::new(|line| report(&line));
    let local = Arc::new(LocalSource::default());
    local.set_root(rest.first().map(PathBuf::from));
    let mut server = ViewerServer::new(paths.public, paths.dist, port, log, live).with_local(local);
    if let Err(error) = server.start() {
        report(&format!("cannot start the server: {error}"));
        return 1;
    }
    let mut ignored = Vec::new();
    // Any end of the input, also a broken pipe, ends the server.
    let _ = std::io::stdin().read_to_end(&mut ignored);
    server.stop();
    0
}

fn report(line: &str) {
    // Without a reader of the log, the server still works.
    let _ = writeln!(std::io::stdout(), "{line}");
}
