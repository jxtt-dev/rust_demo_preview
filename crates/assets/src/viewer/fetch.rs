//! Pinned GLB download and catalog write.
//!
//! Fetches the pinned tree listing and GLB models, then writes `catalog.json`
//! last. Models are stored below `models/<generation>/`, where the generation
//! is the first 12 hex digits of the pinned commit, so the catalog is the
//! single switch to a complete set of bytes.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use demo_parser_core::fsutil::write_atomic;
use rayon::prelude::*;

use super::catalog::{
    CATALOG_VERSION, Catalog, CatalogSource, Correction, MAX_CATALOG_BYTES, ModelEntry,
    grade_tokens, skin_tokens, validate, visual_prefabs,
};
use super::select::{ModelPaths, Selection, select_models};
use super::{FetchSummary, PrefabFile, embedded_prefabs};
use crate::AssetsError;
use crate::http::{
    LISTING_TIMEOUT, MODEL_TIMEOUT, encode_path, git_blob_id_file, http_client,
    http_download_to_file, http_get, sha256_file,
};
use crate::pins::{ASSET_COMMIT, ASSET_REPO, ASSET_REVISION, MODEL_LIMIT, TREE_LIMIT};

/// Parallel model downloads. More connections do not make a small fetch faster.
const MAX_PARALLEL_DOWNLOADS: usize = 8;

/// Failed models without a success in between that end the fetch.
///
/// Each failure already used every retry, so twice the parallel downloads mean
/// that the connection is lost and not that single files are bad.
const MAX_FAILURES_IN_A_ROW: usize = 2 * MAX_PARALLEL_DOWNLOADS;

/// Model failures that the error text lists by name.
const MAX_LISTED_FAILURES: usize = 5;

/// One downloaded model: repo path, catalog fields, and cache-hit flag.
struct FetchedModel {
    path: String,
    entry: ModelEntry,
    cached: bool,
}

/// Pinned GLB tree listing with lowercase lookup paths.
#[derive(Debug)]
pub(super) struct TreeListing {
    pub(super) blobs: BTreeMap<String, String>,
    pub(super) paths: BTreeMap<String, String>,
}

/// Directory name of the current model generation: the first 12 hex digits of
/// the pinned commit.
pub(super) fn generation() -> &'static str {
    ASSET_COMMIT.get(..12).unwrap_or(ASSET_COMMIT)
}

fn report_progress(counter: &AtomicUsize, reported: &AtomicU64, total: usize) -> Option<f64> {
    let done = counter.fetch_add(1, Ordering::Relaxed) + 1;
    let done = u32::try_from(done).unwrap_or(u32::MAX);
    let total = u32::try_from(total.max(1)).unwrap_or(u32::MAX);
    let fraction = f64::from(done) / f64::from(total);
    // Report only a higher fraction, so parallel workers never move progress back.
    let bits = fraction.to_bits();
    if reported.fetch_max(bits, Ordering::Relaxed) < bits {
        Some(fraction)
    } else {
        None
    }
}

fn fetch_tree_listing(client: &reqwest::blocking::Client) -> Result<TreeListing, AssetsError> {
    let api_url =
        format!("https://api.github.com/repos/{ASSET_REPO}/git/trees/{ASSET_COMMIT}?recursive=1");
    let listing = http_get(client, &api_url, TREE_LIMIT)?;
    parse_tree_listing(&listing, ASSET_COMMIT)
}

/// Parse a GitHub git-tree listing, keeping only GLB blobs.
///
/// Rejects a truncated listing, a listing for another revision, invalid JSON,
/// and paths that differ only by case. Entries that are not blobs, or that
/// lack a path or a `.glb` extension, are ignored.
pub(super) fn parse_tree_listing(listing: &[u8], commit: &str) -> Result<TreeListing, AssetsError> {
    let listing: serde_json::Value = serde_json::from_slice(listing)?;
    let truncated = listing
        .get("truncated")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let sha_ok = listing.get("sha").and_then(serde_json::Value::as_str) == Some(commit);
    let tree = listing.get("tree").and_then(serde_json::Value::as_array);
    let (Some(tree), false, true) = (tree, truncated, sha_ok) else {
        return Err(AssetsError::RevisionMismatch(
            "remote GLB listing is truncated or does not match the pinned revision".to_owned(),
        ));
    };
    let mut blobs: BTreeMap<String, String> = BTreeMap::new();
    for entry in tree {
        let is_blob = entry.get("type").and_then(serde_json::Value::as_str) == Some("blob");
        let path = entry
            .get("path")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let sha = entry
            .get("sha")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let is_glb = Path::new(path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("glb"));
        if is_blob && is_glb {
            blobs.insert(path.to_owned(), sha.to_owned());
        }
    }
    let mut paths: BTreeMap<String, String> = BTreeMap::new();
    for path in blobs.keys() {
        if let Some(previous) = paths.insert(path.to_lowercase(), path.clone()) {
            return Err(AssetsError::RemoteChanged(format!(
                "repo paths differ only by case: {previous} and {path}"
            )));
        }
    }
    Ok(TreeListing { blobs, paths })
}

/// Local catalog path for a repo GLB path, rejecting traversal and absolute paths.
pub(super) fn model_relative_path(path: &str) -> Result<String, AssetsError> {
    let relative = path.strip_prefix("assets/").unwrap_or(path);
    let unsafe_path = relative.is_empty()
        || Path::new(relative).is_absolute()
        || relative.contains('\\')
        || relative
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    if unsafe_path {
        return Err(AssetsError::UnsafePath(path.to_owned()));
    }
    Ok(format!("models/{}/{relative}", generation()))
}

/// Read a cached model and compute its catalog fields, or return `None` when the
/// file is absent or changed.
///
/// The file is hashed from a buffered reader, so a 64 MiB cache hit does not
/// load the whole model into memory.
pub(super) fn cached_model(
    dest: &Path,
    path: &str,
    blobs: &BTreeMap<String, String>,
    relative: &str,
    correction: Correction,
) -> Result<Option<ModelEntry>, AssetsError> {
    let Ok(metadata) = fs::metadata(dest) else {
        return Ok(None);
    };
    if metadata.len() > MODEL_LIMIT {
        return Ok(None);
    }
    let Some(expected) = blobs.get(path) else {
        return Ok(None);
    };
    let (length, sha256) =
        sha256_file(dest).map_err(|error| AssetsError::io(dest.display(), error))?;
    let git_blob =
        git_blob_id_file(dest, length).map_err(|error| AssetsError::io(dest.display(), error))?;
    if git_blob != *expected {
        return Ok(None);
    }
    Ok(Some(ModelEntry {
        url: relative.to_owned(),
        bytes: length,
        sha256,
        correction,
    }))
}

fn download_one_model(
    client: &reqwest::blocking::Client,
    assets_dir: &Path,
    path: &str,
    blobs: &BTreeMap<String, String>,
    correction: Correction,
) -> Result<FetchedModel, AssetsError> {
    download_model_file(client, assets_dir, path, blobs, correction)
        .map_err(|error| error.with_path(path))
}

fn download_model_file(
    client: &reqwest::blocking::Client,
    assets_dir: &Path,
    path: &str,
    blobs: &BTreeMap<String, String>,
    correction: Correction,
) -> Result<FetchedModel, AssetsError> {
    let relative = model_relative_path(path)?;
    let dest = assets_dir.join(&relative);
    if let Some(entry) = cached_model(&dest, path, blobs, &relative, correction)? {
        return Ok(FetchedModel {
            path: path.to_owned(),
            entry,
            cached: true,
        });
    }
    let url = format!(
        "https://raw.githubusercontent.com/{ASSET_REPO}/{ASSET_COMMIT}/{encoded}",
        encoded = encode_path(path)
    );
    let downloaded = http_download_to_file(client, &url, MODEL_LIMIT, &dest)?;
    if blobs
        .get(path)
        .is_none_or(|sha| downloaded.git_blob != *sha)
    {
        // The bytes are not the pinned blob, so the downloaded file must not
        // stay in the generation folder.
        let _ = fs::remove_file(&dest);
        return Err(AssetsError::RemoteChanged("remote GLB changed".to_owned()));
    }
    Ok(FetchedModel {
        path: path.to_owned(),
        entry: ModelEntry {
            url: relative,
            bytes: downloaded.bytes,
            sha256: downloaded.sha256,
            correction,
        },
        cached: false,
    })
}

fn download_model_files(
    client: &reqwest::blocking::Client,
    assets_dir: &Path,
    selection: &Selection,
    blobs: &BTreeMap<String, String>,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<Vec<FetchedModel>, AssetsError> {
    let mut ordered: Vec<&String> = selection.selected.keys().collect();
    ordered.sort();
    fetch_all(&ordered, progress, |path| {
        let correction = selection
            .selected
            .get(path)
            .copied()
            .expect("every downloaded model comes from the selection");
        download_one_model(client, assets_dir, path, blobs, correction)
    })
}

/// Run `fetch_one` for every path in parallel and collect the models.
///
/// A failed model does not stop the others. When [`MAX_FAILURES_IN_A_ROW`]
/// models fail without a success in between, the connection is gone, and the
/// models that have not started are left out instead of retried one by one.
fn fetch_all(
    ordered: &[&String],
    progress: &(dyn Fn(f64) + Sync),
    fetch_one: impl Fn(&str) -> Result<FetchedModel, AssetsError> + Sync,
) -> Result<Vec<FetchedModel>, AssetsError> {
    let total = ordered.len();
    let counter = AtomicUsize::new(0);
    let reported = AtomicU64::new(0);
    let failures_in_a_row = AtomicUsize::new(0);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(total.clamp(1, MAX_PARALLEL_DOWNLOADS))
        .build()
        .map_err(|error| AssetsError::io("model download pool", std::io::Error::other(error)))?;
    // `None` marks a model that was left out.
    let results: Vec<Option<Result<FetchedModel, AssetsError>>> = pool.install(|| {
        ordered
            .par_iter()
            .map(|path| {
                if failures_in_a_row.load(Ordering::Relaxed) >= MAX_FAILURES_IN_A_ROW {
                    return None;
                }
                let fetched = fetch_one(path.as_str());
                if let Ok(model) = &fetched {
                    // A cached file says nothing about the connection.
                    if !model.cached {
                        failures_in_a_row.store(0, Ordering::Relaxed);
                    }
                    if let Some(fraction) = report_progress(&counter, &reported, total) {
                        progress(fraction);
                    }
                } else {
                    failures_in_a_row.fetch_add(1, Ordering::Relaxed);
                }
                Some(fetched)
            })
            .collect()
    });
    let mut models = Vec::with_capacity(results.len());
    let mut failures = Vec::new();
    let mut left_out = 0_usize;
    for result in results {
        match result {
            Some(Ok(model)) => models.push(model),
            Some(Err(error)) => failures.push(crate::describe(&error)),
            None => left_out += 1,
        }
    }
    if failures.is_empty() {
        return Ok(models);
    }
    let mut message = format!("{} model(s) failed: ", failures.len());
    let listed = failures.len().min(MAX_LISTED_FAILURES);
    message.push_str(&failures[..listed].join("; "));
    if listed < failures.len() {
        write!(message, "; and {} more", failures.len() - listed)
            .expect("writing to a String cannot fail");
    }
    if left_out > 0 {
        write!(
            message,
            "; stopped after repeated failures with {left_out} model(s) left. \
             Fetch again to continue"
        )
        .expect("writing to a String cannot fail");
    }
    Err(AssetsError::FetchFailed(message))
}

/// Built model entries with download and cache-hit counts.
struct BuiltModels {
    models: BTreeMap<String, ModelEntry>,
    downloaded: usize,
    skipped: usize,
    guesses: usize,
}

fn build_model_entries(selection: &Selection, fetched: Vec<FetchedModel>) -> BuiltModels {
    let mut models = BTreeMap::new();
    let mut downloaded = 0_usize;
    let mut skipped = 0_usize;
    for item in fetched {
        if item.cached {
            skipped += 1;
        } else {
            downloaded += 1;
        }
        models.insert(item.path, item.entry);
    }
    let guesses = selection
        .bindings
        .values()
        .filter(|binding| binding.match_kind.is_guess())
        .count();
    BuiltModels {
        models,
        downloaded,
        skipped,
        guesses,
    }
}

fn build_catalog(
    metadata: &PrefabFile,
    selection: &Selection,
    models: BTreeMap<String, ModelEntry>,
) -> Catalog {
    Catalog {
        version: CATALOG_VERSION,
        revision: ASSET_REVISION.to_owned(),
        prefab_revision: demo_parser_core::catalog::CATALOG_REVISION.to_owned(),
        source: CatalogSource {
            url: format!("https://github.com/{ASSET_REPO}"),
            revision: ASSET_COMMIT.to_owned(),
        },
        grade_tokens: grade_tokens(),
        skin_tokens: skin_tokens(),
        models,
        bindings: selection.bindings.clone(),
        prefabs: visual_prefabs(metadata),
    }
}

/// Remove model generations other than the current one.
///
/// The catalog never names them, so they only cost disk space.
fn remove_old_generations(assets_dir: &Path) {
    let Ok(entries) = fs::read_dir(assets_dir.join("models")) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name() != generation() && entry.path().is_dir() {
            // A locked file stays until the next run.
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Inputs for writing the downloaded model catalog file.
struct CatalogWriteInput<'a> {
    assets_dir: &'a Path,
    metadata: &'a PrefabFile,
    selection: &'a Selection,
    fetched: Vec<FetchedModel>,
    log: &'a dyn Fn(&str),
}

fn write_model_catalog(input: CatalogWriteInput<'_>) -> Result<FetchSummary, AssetsError> {
    let CatalogWriteInput {
        assets_dir,
        metadata,
        selection,
        fetched,
        log,
    } = input;
    let built = build_model_entries(selection, fetched);
    let total_bytes: u64 = built.models.values().map(|entry| entry.bytes).sum();
    let summary = FetchSummary {
        models: built.models.len(),
        downloaded: built.downloaded,
        skipped: built.skipped,
        bytes: total_bytes,
    };
    let catalog = build_catalog(metadata, selection, built.models);
    let mut catalog_bytes = serde_json::to_vec(&catalog)?;
    catalog_bytes.push(b'\n');
    // Check the size and the viewer rules before the catalog becomes the switch
    // to the new generation.
    if u64::try_from(catalog_bytes.len()).expect("a usize length fits in u64") > MAX_CATALOG_BYTES {
        return Err(AssetsError::TooLarge(format!(
            "catalog.json is {} bytes; the limit is {MAX_CATALOG_BYTES}",
            catalog_bytes.len()
        )));
    }
    validate(&catalog).map_err(AssetsError::FetchFailed)?;
    let catalog_path = assets_dir.join("catalog.json");
    write_atomic(&catalog_path, &catalog_bytes)
        .map_err(|error| AssetsError::io(catalog_path.display(), error))?;
    remove_old_generations(assets_dir);
    log(&format!(
        "prepared {} models, {total_bytes} bytes, {} name-only matches",
        summary.models, built.guesses
    ));
    Ok(summary)
}

/// Download pinned GLB assets, then write `catalog.json` last.
///
/// A failed model does not stop the other downloads; the run then fails and
/// writes no catalog. A later run reuses every file that already matches its
/// pinned Git object id.
pub fn fetch_assets(
    assets_dir: &Path,
    progress: &(dyn Fn(f64) + Sync),
    log: &dyn Fn(&str),
) -> Result<FetchSummary, AssetsError> {
    log("listing GitHub tree");
    let listing_client = http_client(LISTING_TIMEOUT)?;
    let listing = fetch_tree_listing(&listing_client)?;
    let metadata = embedded_prefabs()?;
    let selection = select_models(&metadata, &ModelPaths::new(&listing.paths))?;
    if selection.selected.is_empty() {
        return Err(AssetsError::FetchFailed(
            "no model matched the pinned prefab snapshot".to_owned(),
        ));
    }
    let model_client = http_client(MODEL_TIMEOUT)?;
    let fetched = download_model_files(
        &model_client,
        assets_dir,
        &selection,
        &listing.blobs,
        progress,
    )?;
    write_model_catalog(CatalogWriteInput {
        assets_dir,
        metadata: &metadata,
        selection: &selection,
        fetched,
        log,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(path: &str) -> FetchedModel {
        FetchedModel {
            path: path.to_owned(),
            entry: ModelEntry {
                url: path.to_owned(),
                bytes: 1,
                sha256: String::new(),
                correction: Correction::None,
            },
            cached: false,
        }
    }

    fn failure(path: &str) -> AssetsError {
        AssetsError::io(path, std::io::Error::other("connection reset"))
    }

    #[test]
    fn a_lost_connection_ends_the_fetch_early() {
        let paths: Vec<String> = (0..1000).map(|index| format!("{index:04}.glb")).collect();
        let ordered: Vec<&String> = paths.iter().collect();
        let attempts = AtomicUsize::new(0);
        let error = fetch_all(&ordered, &|_| {}, |path| {
            attempts.fetch_add(1, Ordering::Relaxed);
            Err(failure(path))
        })
        .err()
        .expect("every model fails");
        let attempts = attempts.load(Ordering::Relaxed);
        assert!(
            attempts <= 3 * MAX_PARALLEL_DOWNLOADS,
            "{attempts} attempts"
        );
        let message = error.to_string();
        assert!(message.len() < 1000, "{message}");
        assert!(message.contains("model(s) left"), "{message}");
    }

    #[test]
    fn single_failures_do_not_stop_the_other_models() {
        let paths: Vec<String> = (0..200).map(|index| format!("{index:04}.glb")).collect();
        let ordered: Vec<&String> = paths.iter().collect();
        let attempts = AtomicUsize::new(0);
        let error = fetch_all(&ordered, &|_| {}, |path| {
            attempts.fetch_add(1, Ordering::Relaxed);
            if path.ends_with("50.glb") {
                Err(failure(path))
            } else {
                Ok(model(path))
            }
        })
        .err()
        .expect("two models fail");
        assert_eq!(attempts.load(Ordering::Relaxed), 200);
        let message = error.to_string();
        assert!(message.contains("2 model(s) failed"), "{message}");
        assert!(!message.contains("left"), "{message}");
    }
}
