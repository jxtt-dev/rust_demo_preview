//! Map subcommand: the map file of a demo.
//!
//! `run_map` reads the demo header, looks for the map, optionally downloads
//! it, and reports the file.

use std::path::Path;

use anyhow::Result;
use demo_parser_assets::map::{MapLibrary, MapSettings, locate, resolve};
use demo_parser_core::demo::read_header;
use demo_parser_core::terrain::map_key;

use crate::output::print_stdout;
use crate::progress::Progress;

/// Run the map subcommand.
///
/// The JSON field `present` is true when a map was found. `path` is then the
/// map file, and `source` and `match` say where it is and how sure the match
/// is. Without a map, `path` is the place where a download would go.
pub(crate) fn run_map(
    input: &Path,
    cache_dir: &Path,
    settings: &MapSettings,
    progress: &Progress,
) -> Result<()> {
    let header = read_header(input)?;
    let key = map_key(&header);
    let settings = settings.for_demo(input);
    let found = if settings.allow_download {
        Some(resolve(&header, &settings)?)
    } else {
        locate(&header, &settings, &mut MapLibrary::open(&settings))?
    };
    let path = found.as_ref().map_or_else(
        || cache_dir.join(format!("{key}.map")),
        |map| map.path.clone(),
    );
    progress.line(&format!(
        "map {key}: {} ({})",
        path.display(),
        found.as_ref().map_or("missing", |map| map.source.as_str())
    ));
    print_stdout(
        &serde_json::json!({
            "map": key,
            "path": path.to_string_lossy(),
            "present": found.is_some(),
            "source": found.as_ref().map(|map| map.source.as_str()),
            "match": found.as_ref().map(|map| map.proof.as_str()),
        })
        .to_string(),
    )
}
