//! Clap types for the rdp-cli binary.
//!
//! Holds the top-level parser and all subcommand shapes.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use demo_parser_core::time::parse_seconds;

use crate::progress::{Progress, ProgressMode};

/// Parse a worker count of one or more.
fn parse_jobs(text: &str) -> Result<usize, String> {
    match text.parse::<usize>() {
        Ok(jobs) if jobs > 0 => Ok(jobs),
        _ => Err("jobs must be 1 or more".to_owned()),
    }
}

/// Baseline style for the trim start window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum StyleArg {
    /// Recreate the buildings and entities present at the start time, and write
    /// the pre-window convar dumps.
    Synthetic,
    /// Start from an empty world, but keep the pre-window convar dumps.
    Simple,
}

/// File format of an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum FormatArg {
    /// Compact file that can also hold the recorded demo.
    Rustpack,
    /// ZIP archive of JSON files, for other programs.
    Rustreplay,
}

/// What a `.rustpack` file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ContentsArg {
    /// The replay and the recorded demo, which `restore` gives back.
    Full,
    /// The replay only. The demo cannot be restored.
    Replay,
    /// The recorded demo only. The launcher decodes it each time to play it.
    Demo,
}

/// Shared standard-error reporting flags for every subcommand.
#[derive(Debug, Args)]
pub(crate) struct ProgressArgs {
    /// Report progress and log events to standard error.
    #[arg(short, long)]
    pub(crate) verbose: bool,
    /// Standard error event format.
    #[arg(long, value_enum, default_value_t = ProgressMode::Text)]
    pub(crate) progress: ProgressMode,
}

impl ProgressArgs {
    /// Standard-error reporter for this flag set.
    pub(crate) fn reporter(&self) -> Progress {
        Progress::new(self.verbose, self.progress)
    }
}

/// Map lookup flags shared by `export` and `map`.
#[derive(Debug, Args)]
pub(crate) struct MapFolderArgs {
    /// Folder with map files to search; repeat the flag for more folders. The
    /// files are matched by checksum and are never changed.
    #[arg(long = "maps-dir", value_name = "DIR")]
    pub(crate) maps_dirs: Vec<PathBuf>,
    /// Folder of a Rust client. Its maps folder is searched too, and a demo that
    /// is not found under a relative path is read from its demo folder.
    #[arg(long = "rust-dir", value_name = "DIR")]
    pub(crate) rust_dir: Option<PathBuf>,
    /// Do not search the map folders of installed Rust clients and the `maps`
    /// folder next to the demo folder.
    #[arg(long)]
    pub(crate) no_game_maps: bool,
}

/// Top-level command line.
#[derive(Debug, Parser)]
#[command(
    name = "rdp-cli",
    bin_name = "rdp-cli",
    version,
    about = "Export and inspect local Rust demos"
)]
pub struct Cli {
    /// Subcommand to run.
    #[command(subcommand)]
    pub(crate) command: Commands,
}

/// Available subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum Commands {
    /// Convert one or more demos into files that play without a decode.
    Export {
        /// Demo files to read. Globs are expanded. A `.rustpack` file that holds
        /// its demo is converted again.
        #[arg(required_unless_present = "input_list")]
        input: Vec<PathBuf>,
        /// Text file with one input path per line, for more inputs than a
        /// command line can hold.
        #[arg(long, hide = true, conflicts_with = "input")]
        input_list: Option<PathBuf>,
        /// Output file. With several inputs, or an existing folder, a folder
        /// that receives `<stem>.rustpack` per input, `<stem>-replay.rustpack`
        /// with `--contents replay`, or `<stem>.rustreplay`; with one input, '-'
        /// names the file '-'.
        #[arg(short, long)]
        output: PathBuf,
        /// File format. Without this flag, an output name that ends in
        /// `.rustreplay` or --export-voice selects rustreplay, and any other
        /// name rustpack.
        #[arg(long, value_enum)]
        format: Option<FormatArg>,
        /// What a rustpack file holds.
        #[arg(long, value_enum, default_value_t = ContentsArg::Full)]
        contents: ContentsArg,
        /// Convert again although the rustpack file exists. Without this flag,
        /// a file from the same demo is kept, and any other file is an error.
        #[arg(long)]
        overwrite: bool,
        /// Use this map file and skip the map lookup.
        #[arg(long)]
        map: Option<PathBuf>,
        /// Folder that holds cached map files and the map folder index.
        #[arg(long)]
        cache_dir: Option<PathBuf>,
        /// Download a map that is not found locally into --cache-dir; needs
        /// --cache-dir.
        #[arg(long)]
        allow_download: bool,
        #[command(flatten)]
        folders: MapFolderArgs,
        /// Copy the exact map from a Rust install, or from the `maps` folder
        /// next to the demo folder, into --cache-dir, about 60 MB per map. On
        /// when --cache-dir is given; `--keep-maps false` turns it off.
        #[arg(
            long,
            value_name = "BOOL",
            num_args = 0..=1,
            require_equals = true,
            default_missing_value = "true",
            requires = "cache_dir"
        )]
        keep_maps: Option<bool>,
        /// Fail when no map is found, instead of using approximate terrain
        /// from the recording.
        #[arg(long)]
        require_map: bool,
        /// Write decoded voice data into this folder; in batch mode each input
        /// writes to `<folder>/<stem>/`.
        #[arg(long = "export-voice")]
        export_voice: Option<PathBuf>,
        /// Worker threads for several inputs; 1 or more.
        #[arg(short, long, value_parser = parse_jobs)]
        jobs: Option<usize>,
        #[command(flatten)]
        reporting: ProgressArgs,
    },
    /// Write the recorded demos of rustpack files as `.dem` files.
    ///
    /// The files get their recorded bytes, names, and modification times. An
    /// existing different file is never replaced.
    Restore {
        /// Rustpack files to read. Globs are expanded.
        #[arg(required = true)]
        input: Vec<PathBuf>,
        /// Output file or folder; omitted writes next to the input. With several
        /// inputs it names a folder.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Files in work at the same time; 1 or more.
        #[arg(short, long, value_parser = parse_jobs)]
        jobs: Option<usize>,
        #[command(flatten)]
        reporting: ProgressArgs,
    },
    /// Read rustpack files completely and check every part.
    Verify {
        /// Rustpack files to read. Globs are expanded.
        #[arg(required = true)]
        input: Vec<PathBuf>,
        #[command(flatten)]
        reporting: ProgressArgs,
    },
    /// List the players seen in a demo or replay.
    Players {
        /// Demo or replay files to read. Globs are expanded.
        #[arg(required = true)]
        input: Vec<PathBuf>,
        /// Output file or folder. With one input, '-' is standard output, an
        /// existing folder receives `<stem>-players.json`, and an omitted value
        /// writes to standard output. With several inputs, -o is required and
        /// names a folder.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Use the player catalog as observed up to this time; one replay
        /// archive only.
        #[arg(long = "at", value_parser = parse_seconds)]
        at: Option<u64>,
        /// Worker threads for several inputs; 1 or more.
        #[arg(short, long, value_parser = parse_jobs)]
        jobs: Option<usize>,
        #[command(flatten)]
        reporting: ProgressArgs,
    },
    /// Export the chat messages from a demo or replay.
    Chat {
        /// Demo or replay files to read. Globs are expanded.
        #[arg(required = true)]
        input: Vec<PathBuf>,
        /// Output file or folder. With one input, '-' is standard output, an
        /// existing folder receives `<stem>-chat.jsonl`, and an omitted value
        /// writes to standard output. With several inputs, -o is required and
        /// names a folder.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Range start in decimal seconds.
        #[arg(long = "from", value_parser = parse_seconds, default_value_t = 0)]
        from: u64,
        /// Range end in decimal seconds. An omitted --to ends at the recording
        /// end and includes it. The value is exclusive unless --include-end is
        /// given at the recording duration.
        #[arg(long = "to", value_parser = parse_seconds)]
        to: Option<u64>,
        /// Include a record exactly at --to. The flag needs --to omitted or
        /// equal to the recording duration; any other --to fails with exit
        /// code 2.
        #[arg(long = "include-end")]
        include_end: bool,
        /// Worker threads for several inputs; 1 or more.
        #[arg(short, long, value_parser = parse_jobs)]
        jobs: Option<usize>,
        #[command(flatten)]
        reporting: ProgressArgs,
    },
    /// Write the replay state at one time.
    Snapshot {
        /// `.rustreplay` archive to read.
        input: PathBuf,
        /// Target time in decimal seconds.
        #[arg(long = "at", value_parser = parse_seconds)]
        at: u64,
        /// Output file; omitted or '-' writes to standard output.
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[command(flatten)]
        reporting: ProgressArgs,
    },
    /// Check a replay file and describe its contents.
    Inspect {
        /// `.rustreplay` or `.rustpack` file to read.
        input: PathBuf,
        /// Output file; omitted or '-' writes to standard output.
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[command(flatten)]
        reporting: ProgressArgs,
    },
    /// Find the map of a demo, or download it.
    Map {
        /// Demo to read.
        input: PathBuf,
        /// Folder that holds cached map files and the map folder index.
        #[arg(long = "cache-dir")]
        cache_dir: PathBuf,
        /// Download a map that is not found locally into --cache-dir.
        #[arg(long)]
        allow_download: bool,
        #[command(flatten)]
        folders: MapFolderArgs,
        #[command(flatten)]
        reporting: ProgressArgs,
    },
    /// Trim a demo to a time window.
    Trim {
        /// Demo to read.
        input: PathBuf,
        /// Output file or folder; omitted writes
        /// `<stem>-trim-<start>s-<end>s-<style>.dem` next to the input, where
        /// the stem is the input file name without its extension. '-o -' names
        /// the file '-'.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Window start in decimal seconds; the value is inclusive.
        #[arg(long = "start", value_parser = parse_seconds, default_value_t = 0)]
        start: u64,
        /// Window end in decimal seconds; the value is inclusive.
        #[arg(long = "end", value_parser = parse_seconds)]
        end: Option<u64>,
        /// World state used at the window start.
        #[arg(long, value_enum, default_value_t = StyleArg::Synthetic)]
        style: StyleArg,
        #[command(flatten)]
        reporting: ProgressArgs,
    },
    /// Viewer asset and metadata commands.
    Assets {
        /// Assets subcommand.
        #[command(subcommand)]
        command: AssetsCommands,
    },
}

/// Viewer asset subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum AssetsCommands {
    /// Download the files that the viewer needs.
    Fetch {
        /// Folder that receives the assets.
        #[arg(long = "out", default_value = "demo_viewer/public/assets")]
        out: PathBuf,
        #[command(flatten)]
        reporting: ProgressArgs,
    },
    /// Show what a Rust client folder supplies: demos, maps, and models.
    Client {
        /// Folder of the client, inside it, or around it; omitted takes the
        /// clients that Steam has installed.
        folder: Option<PathBuf>,
        #[command(flatten)]
        reporting: ProgressArgs,
    },
    /// Verify or re-download the pinned metadata snapshots. Maintainer command.
    ///
    /// Fails when an upstream snapshot no longer matches its pinned SHA-256.
    #[command(name = "verify-metadata", hide = true)]
    VerifyMetadata {
        /// Folder that receives the metadata files.
        #[arg(long = "out", default_value = "crates/core/data")]
        out: PathBuf,
        #[command(flatten)]
        reporting: ProgressArgs,
    },
}

impl Cli {
    /// Reporting flags of the selected subcommand.
    fn reporting(&self) -> &ProgressArgs {
        match &self.command {
            Commands::Export { reporting, .. }
            | Commands::Restore { reporting, .. }
            | Commands::Verify { reporting, .. }
            | Commands::Players { reporting, .. }
            | Commands::Chat { reporting, .. }
            | Commands::Snapshot { reporting, .. }
            | Commands::Inspect { reporting, .. }
            | Commands::Map { reporting, .. }
            | Commands::Trim { reporting, .. } => reporting,
            Commands::Assets { command } => match command {
                AssetsCommands::Fetch { reporting, .. }
                | AssetsCommands::Client { reporting, .. }
                | AssetsCommands::VerifyMetadata { reporting, .. } => reporting,
            },
        }
    }

    /// Standard-error reporter selected by the command's reporting flags.
    pub(crate) fn progress_reporter(&self) -> Progress {
        self.reporting().reporter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Cli {
        let command_line = std::iter::once("rdp-cli").chain(args.iter().copied());
        Cli::try_parse_from(command_line).expect("arguments parse")
    }

    #[test]
    fn parses_players_inputs_time_and_output() {
        let cli = parse(&["players", "a.dem", "b.dem", "--at", "1.5", "-o", "out"]);
        let Commands::Players {
            input, output, at, ..
        } = cli.command
        else {
            panic!("players subcommand expected");
        };
        assert_eq!(input, vec![PathBuf::from("a.dem"), PathBuf::from("b.dem")]);
        assert_eq!(output, Some(PathBuf::from("out")));
        assert_eq!(at, Some(1_500));
    }

    #[test]
    fn uses_the_core_seconds_rules() {
        let error = Cli::try_parse_from(["rdp-cli", "players", "a.dem", "--at", "1.2.3"])
            .expect_err("bad time is rejected");
        assert!(
            error.to_string().contains("nonnegative decimal seconds"),
            "{error}"
        );
    }

    #[test]
    fn requires_at_least_one_input() {
        let cases: &[&[&str]] = &[
            &["rdp-cli", "export", "-o", "out"],
            &["rdp-cli", "players"],
            &["rdp-cli", "chat"],
        ];
        for args in cases {
            assert!(Cli::try_parse_from(*args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn parses_trim_defaults_and_style() {
        let cli = parse(&["trim", "a.dem", "--style", "simple"]);
        let Commands::Trim {
            start,
            end,
            style,
            output,
            ..
        } = cli.command
        else {
            panic!("trim subcommand expected");
        };
        assert_eq!(
            (start, end, style, output),
            (0, None, StyleArg::Simple, None)
        );
    }

    #[test]
    fn verbose_and_progress_flags_reach_every_subcommand() {
        let reporter = parse(&["players", "a.dem", "-v", "--progress", "json"]).progress_reporter();
        assert!(reporter.enabled);
        assert_eq!(reporter.mode, ProgressMode::Json);
        let reporter = parse(&["assets", "fetch"]).progress_reporter();
        assert!(!reporter.enabled);
        assert_eq!(reporter.mode, ProgressMode::Text);
    }
}
