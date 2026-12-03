//! Map subcommand: cached map entry for a demo.
//!
//! `run_map` reads the demo header, optionally downloads the map, and reports
//! the cache state.

use std::path::Path;

use anyhow::Result;
use demo_parser_core::demo::read_header;
use demo_parser_core::terrain::map_key;

use crate::output::print_stdout;
use crate::progress::Progress;

/// Run the map subcommand.
///
/// The JSON field `present` is true when the cached map matches its `.sha256`
/// sidecar, which is the same rule that `resolve_map` uses for a cache hit.
pub(crate) fn run_map(
    input: &Path,
    cache_dir: &Path,
    allow_download: bool,
    progress: &Progress,
) -> Result<()> {
    let header = read_header(input)?;
    let key = map_key(&header);
    if allow_download {
        demo_parser_assets::map::resolve_map(&header, None, Some(cache_dir), true)?;
    }
    let path = cache_dir.join(format!("{key}.map"));
    let present = path.is_file() && demo_parser_assets::map::cached_map_is_valid(&path)?;
    progress.line(&format!(
        "map {key}: {} ({})",
        path.display(),
        if present { "present" } else { "missing" }
    ));
    print_stdout(
        &serde_json::json!({
            "map": key,
            "path": path.to_string_lossy(),
            "present": present,
        })
        .to_string(),
    )
}
