//! Project automation for Rust Demo Preview. Run with `cargo xtask <task>`.

mod dist;

use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(about = "Project automation for Rust Demo Preview")]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Build the release zip in `target\package\`.
    Dist,
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().task {
        Task::Dist => dist::run(&workspace_root()),
    }
}

/// The workspace root is the parent of this crate's folder.
fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the xtask crate is inside the workspace")
        .to_path_buf()
}
