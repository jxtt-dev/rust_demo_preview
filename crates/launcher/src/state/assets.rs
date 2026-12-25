//! Asset check and fetch polling for the launcher state.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, TryRecvError};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::jobs::JobEvent;

use super::LauncherState;
use super::viewer::push_viewer_log;

/// Cache file that stores the last asset check and the files it covered.
const CACHE_FILE: &str = "assets-check.json";

/// Recorded successful asset check.
///
/// Unknown fields are rejected, so a cache from an older version that stored a
/// failure reason is ignored instead of read as a pass.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CheckCache {
    /// File names, sizes, and modification times that the result covers.
    fingerprint: String,
}

impl LauncherState {
    /// Start the asset check thread.
    ///
    /// The check reads and hashes about 221 MB. A recorded success is used
    /// again while every file keeps its size and modification time.
    pub(super) fn start_asset_check(&mut self) {
        self.assets_ok = None;
        self.asset_error.clear();
        self.assets_status_text = String::from("Viewer assets: Checking...");
        let (sender, receiver) = mpsc::channel();
        self.assets_rx = Some(receiver);
        let assets_dir = self.viewer_paths.assets.clone();
        let cache_file = self.cache_file.clone();
        std::thread::spawn(move || {
            // A panic must not leave the page in the checking state.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                check_assets(&assets_dir, &cache_file)
            }));
            let reason = result.unwrap_or_else(|_| Some("the check stopped".to_owned()));
            // The receiver is gone after shutdown; the result is then unused.
            let _ = sender.send(reason);
        });
    }

    /// Apply a finished asset check, if one is ready.
    pub(super) fn drain_assets(&mut self) {
        let mut received = false;
        let mut reason = None;
        let mut disconnected = false;
        if let Some(receiver) = &self.assets_rx {
            match receiver.try_recv() {
                Ok(value) => {
                    received = true;
                    reason = value;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => disconnected = true,
            }
        }
        if received || disconnected {
            // An error about the old asset state is no longer true.
            self.asset_error.clear();
        }
        if received {
            self.assets_ok = Some(reason.is_none());
            self.assets_status_text = match reason {
                None => "Viewer assets: OK".to_owned(),
                Some(reason) => format!("Viewer assets: Missing ({reason})"),
            };
            self.assets_rx = None;
        } else if disconnected {
            self.assets_rx = None;
            self.assets_ok = Some(false);
            self.assets_status_text = String::from("Viewer assets: Missing (the check stopped)");
        }
    }

    /// Poll the asset fetch child and update viewer status.
    pub(super) fn poll_fetch(&mut self) {
        let mut outcome = None;
        {
            let Some(job) = self.fetch_job.as_mut() else {
                return;
            };
            let done = job.is_done();
            for event in job.drain_events() {
                match event {
                    JobEvent::Progress { fraction, .. } => self.fetch_progress = fraction,
                    JobEvent::Error { message, .. } => {
                        self.fetch_failed = true;
                        push_viewer_log(&self.viewer_logs, message);
                    }
                    JobEvent::Log { message, .. }
                    | JobEvent::Text { message }
                    | JobEvent::Output { line: message } => {
                        push_viewer_log(&self.viewer_logs, message);
                    }
                }
            }
            if done {
                outcome = Some(job.exit_code().unwrap_or(-1));
            }
        }
        let Some(code) = outcome else {
            return;
        };
        self.fetch_job = None;
        self.fetch_active = false;
        if code == 0 {
            self.start_asset_check();
            return;
        }
        self.mark_fetch_incomplete("Viewer assets: Missing (fetch failed)");
        if !self.fetch_failed {
            push_viewer_log(
                &self.viewer_logs,
                format!("Asset fetch failed (exit code {code})"),
            );
        }
    }
}

/// Check the asset folder, or reuse a recorded success for the same files.
///
/// Only a pass is cached. A failure can be transient (a locked file during the
/// first check after a fetch), so the next launch checks again.
fn check_assets(assets_dir: &Path, cache_file: &Path) -> Option<String> {
    let Some(fingerprint) = fingerprint(assets_dir) else {
        return demo_parser_assets::check_assets(assets_dir);
    };
    if let Some(cache) = read_cache(cache_file)
        && cache.fingerprint == fingerprint
    {
        return None;
    }
    let reason = demo_parser_assets::check_assets(assets_dir);
    if reason.is_none() {
        write_cache(cache_file, &CheckCache { fingerprint });
    }
    reason
}

/// Fingerprint of the pinned asset set and every file below `dir`.
///
/// The first line is the build identity, so a new build with new pins never
/// reuses an older "OK". The other lines hold the relative path, size, and
/// mtime of each file. A few metadata reads replace the file hashing. `None`
/// when a folder cannot be read; the full check then runs.
fn fingerprint(dir: &Path) -> Option<String> {
    let mut lines = Vec::new();
    walk(dir, dir, &mut lines)?;
    lines.sort();
    Some(format!(
        "{}\n{}",
        demo_parser_assets::asset_check_key(),
        lines.join("\n")
    ))
}

fn walk(root: &Path, dir: &Path, lines: &mut Vec<String>) -> Option<()> {
    for entry in std::fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        let metadata = entry.metadata().ok()?;
        let path = entry.path();
        let relative = path.strip_prefix(root).ok()?;
        let mtime = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |duration| duration.as_millis());
        lines.push(format!("{}|{}|{mtime}", relative.display(), metadata.len()));
        if metadata.is_dir() {
            walk(root, &path, lines)?;
        }
    }
    Some(())
}

/// Recorded check result, when the file is readable and valid.
fn read_cache(path: &Path) -> Option<CheckCache> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Write the cache entry. A failure only costs a full check the next time.
fn write_cache(path: &Path, cache: &CheckCache) {
    let Ok(text) = serde_json::to_string(cache) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, text);
}

/// Cache file path below one data folder.
pub(super) fn cache_file(data_dir: &Path) -> PathBuf {
    data_dir.join(CACHE_FILE)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::{CheckCache, check_assets, fingerprint};

    /// A cache with the current file list but another build identity.
    fn stale_cache(assets: &std::path::Path) -> CheckCache {
        let current = fingerprint(assets).expect("fingerprint");
        let (_, files) = current.split_once('\n').expect("build identity line");
        CheckCache {
            fingerprint: format!("older-build\n{files}"),
        }
    }

    #[test]
    fn a_new_build_pin_does_not_reuse_a_cached_result() {
        let dir = tempfile::tempdir().expect("temp dir");
        let assets = dir.path().join("assets");
        std::fs::create_dir_all(&assets).expect("assets folder");
        let cache = dir.path().join("assets-check.json");

        let stale = stale_cache(&assets);
        std::fs::write(&cache, serde_json::to_string(&stale).expect("encode cache"))
            .expect("write cache");
        assert!(
            check_assets(&assets, &cache).is_some(),
            "a cached result from another build is not reused"
        );

        let fresh = CheckCache {
            fingerprint: fingerprint(&assets).expect("fingerprint"),
        };
        std::fs::write(&cache, serde_json::to_string(&fresh).expect("encode cache"))
            .expect("write cache");
        assert!(
            check_assets(&assets, &cache).is_none(),
            "a result for this build is reused"
        );
    }

    #[test]
    fn an_old_cache_that_stored_a_failure_is_ignored() {
        let dir = tempfile::tempdir().expect("temp dir");
        let assets = dir.path().join("assets");
        std::fs::create_dir_all(&assets).expect("assets folder");
        let cache = dir.path().join("assets-check.json");
        let text = serde_json::json!({
            "fingerprint": fingerprint(&assets).expect("fingerprint"),
            "reason": "old failure",
        })
        .to_string();
        std::fs::write(&cache, text).expect("write cache");
        assert!(
            check_assets(&assets, &cache).is_some(),
            "a stored failure is not read as a pass"
        );
    }

    #[test]
    fn the_fingerprint_starts_with_the_build_check_key() {
        let dir = tempfile::tempdir().expect("temp dir");
        let fingerprint = fingerprint(dir.path()).expect("fingerprint");
        assert!(
            fingerprint.starts_with(&demo_parser_assets::asset_check_key()),
            "{fingerprint}"
        );
    }

    #[test]
    fn an_asset_result_keeps_the_viewer_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut state = crate::state::LauncherState::new(dir.path(), &dir.path().join("data"), &[]);
        state.viewer_error = String::from("Port 45000 is in use.");
        let (sender, receiver) = mpsc::channel();
        state.assets_rx = Some(receiver);
        sender.send(None).expect("send result");
        state.drain_assets();
        assert_eq!(state.viewer_error, "Port 45000 is in use.");
        assert_eq!(state.asset_error, "");
        assert_eq!(state.viewer_json()["status_text"], "Port 45000 is in use.");
    }

    #[test]
    fn an_asset_result_clears_the_asset_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut state = crate::state::LauncherState::new(dir.path(), &dir.path().join("data"), &[]);
        state.asset_error = String::from("Get the viewer assets first.");
        let (sender, receiver) = mpsc::channel();
        state.assets_rx = Some(receiver);
        sender
            .send(Some("model files are missing".to_owned()))
            .expect("send result");
        state.drain_assets();
        assert_eq!(state.asset_error, "");
        assert_eq!(state.assets_ok, Some(false));
        assert_eq!(
            state.assets_status_text,
            "Viewer assets: Missing (model files are missing)"
        );
    }
}
