//! Launch mode selection from the process arguments.

use std::ffi::OsString;

/// How the launcher process starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LaunchMode {
    /// Start the desktop window.
    Gui,
    /// Forward the arguments after `--cli` to the parser command line.
    Cli(Vec<OsString>),
    /// Run only the viewer server with these arguments.
    Serve(Vec<OsString>),
}

/// Choose the launcher mode from process arguments.
///
/// `--cli` or `--serve` counts only as the first argument after the executable. Any other
/// position starts the desktop window.
#[must_use]
pub(crate) fn detect_launch_mode(args: &[OsString]) -> LaunchMode {
    if args.get(1).is_some_and(|arg| arg == "--cli") {
        let mut forwarded = Vec::with_capacity(args.len().saturating_sub(1));
        forwarded.push(OsString::from("rdp-cli"));
        forwarded.extend(args.iter().skip(2).cloned());
        return LaunchMode::Cli(forwarded);
    }
    if args.get(1).is_some_and(|arg| arg == "--serve") {
        return LaunchMode::Serve(args[2..].to_vec());
    }
    LaunchMode::Gui
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    use super::{LaunchMode, detect_launch_mode};
    use crate::args::cli_command;

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn cli_mode_needs_the_flag_as_the_first_argument() {
        assert_eq!(
            detect_launch_mode(&args(&["launcher.exe"])),
            LaunchMode::Gui
        );
        assert_eq!(
            detect_launch_mode(&args(&["launcher.exe", "export", "--cli"])),
            LaunchMode::Gui
        );
        assert_eq!(
            detect_launch_mode(&args(&["launcher.exe", "--cli"])),
            LaunchMode::Cli(vec![OsString::from("rdp-cli")])
        );
        assert_eq!(
            detect_launch_mode(&args(&["launcher.exe", "--cli", "export", "a.dem"])),
            LaunchMode::Cli(vec![
                OsString::from("rdp-cli"),
                OsString::from("export"),
                OsString::from("a.dem"),
            ])
        );
    }

    #[test]
    fn serve_mode_forwards_its_arguments() {
        assert_eq!(
            detect_launch_mode(&args(&["launcher.exe", "--serve", "a", "b"])),
            LaunchMode::Serve(args(&["a", "b"]))
        );
    }

    #[test]
    fn built_child_command_lines_forward_their_arguments() {
        let forwarded = args(&["export", "demos/a.dem", "-o", "out"]);
        let child = cli_command(Path::new("C:/app/RustDemoPreview.exe"), &forwarded);
        let mut expected = vec![OsString::from("rdp-cli")];
        expected.extend(forwarded);
        assert_eq!(detect_launch_mode(&child), LaunchMode::Cli(expected));
    }
}
