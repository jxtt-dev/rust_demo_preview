//! Assets subcommand: viewer fetch, client folders, and metadata verification.
//!
//! `run_assets_fetch` downloads models. `run_verify_metadata` checks the pinned
//! Carbon snapshots and writes them into the output folder.

use std::path::Path;

use anyhow::Result;
use demo_parser_assets::{
    ClientAssets, LocalModels, RustFolder, fetch_assets, inspect_rust_folder, installed_clients,
    verify_metadata,
};

use crate::output::print_stdout;
use crate::progress::Progress;

/// Run the assets fetch subcommand.
pub(crate) fn run_assets_fetch(out: &Path, progress: &Progress) -> Result<()> {
    let summary = fetch_assets(
        out,
        &|fraction| {
            progress.export_progress(fraction, &|| format!("assets {:.0}%", fraction * 100.0));
        },
        &|message| progress.line(message),
    )?;
    print_stdout(
        &serde_json::json!({
            "models": summary.models,
            "downloaded": summary.downloaded,
            "skipped": summary.skipped,
            "bytes": summary.bytes,
        })
        .to_string(),
    )
}

/// Print one line for the client in `folder`, or for each installed client.
pub(crate) fn run_client(folder: Option<&Path>) -> Result<()> {
    let chosen = folder.map(inspect_rust_folder).transpose()?;
    let clients = chosen.as_slice();
    let clients = if folder.is_some() {
        clients
    } else {
        installed_clients()
    };
    for client in clients {
        print_stdout(&client_json(client)?.to_string())?;
    }
    Ok(())
}

fn client_json(client: &RustFolder) -> Result<serde_json::Value> {
    let (kind, models) = match client.assets {
        ClientAssets::Store => ("store", LocalModels::open(&client.root)?.prefab_count()),
        ClientAssets::Bundles => ("unityBundles", 0),
        ClientAssets::Missing => ("missing", 0),
    };
    Ok(serde_json::json!({
        "root": client.root,
        "demos": client.demos,
        "maps": client.maps,
        "assets": kind,
        "models": models,
    }))
}

/// Verify the pinned metadata snapshots and write them into `out`.
pub(crate) fn run_verify_metadata(out: &Path, progress: &Progress) -> Result<()> {
    verify_metadata(out, &|message| progress.line(message))?;
    print_stdout(
        &serde_json::json!({
            "out": out.to_string_lossy(),
        })
        .to_string(),
    )
}
