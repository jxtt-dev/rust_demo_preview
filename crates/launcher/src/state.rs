//! Launcher backend state and operations.
//!
//! `LauncherState` owns the run, the asset fetch job, viewer logs, and
//! the viewer server. Methods that answer the page return the reply object
//! that the frontend consumes; `shutdown` and `browse_start_dir` are native
//! calls. `task_log` returns the buffered lines for the `get_task_log` page
//! request.

mod assets;
mod demos;
mod folders;
mod maps;
mod packs;
mod viewer;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use demo_parser_assets::{LocalSource, RustFolder};
use serde_json::{Value, json};

use crate::args::{TrimWindow, cli_command, fetch_args, validate_trim_timestamps};
use crate::jobs::{DemoTask, ExportRun, JobHandle, OutputFolder, PerTaskJob, TaskKind, spawn_job};
use crate::limits::{DEFAULT_VIEWER_PORT, MAX_DEMOS};
use crate::live::LiveSessions;
use crate::paths::{ViewerPaths, absolute_path, extract_output_path};
use crate::rpc::failure;
use crate::viewer_server::ViewerServer;
use crate::wire::{ExtractKind, FolderKind, TrimStyle};

use self::assets::cache_file;
pub(crate) use self::demos::{find_demo, scan_demos};
use self::folders::{Folders, default_output_dir};
use self::maps::MapPanel;

/// Lines a log keeps before it drops the oldest.
const MAX_LOG_LINES: usize = 4000;

/// Lines that remain after a log drops the oldest.
const LOG_KEEP_LINES: usize = 2000;

/// Largest total text that one log keeps.
const MAX_LOG_BYTES: usize = 1 << 20;

/// Bounded log buffer with an optional read cursor.
pub(crate) struct BoundedLog {
    lines: Vec<String>,
    bytes: usize,
    /// Read position of a log that the page drains.
    cursor: Option<usize>,
}

impl BoundedLog {
    /// Empty log without a read cursor.
    pub(crate) fn new() -> Self {
        Self {
            lines: Vec::new(),
            bytes: 0,
            cursor: None,
        }
    }

    /// Empty log that the page drains from a cursor.
    pub(crate) fn with_cursor() -> Self {
        Self {
            lines: Vec::new(),
            bytes: 0,
            cursor: Some(0),
        }
    }

    /// Append one line and drop the oldest when a limit is reached.
    pub(crate) fn push(&mut self, line: String) {
        if self.lines.len() >= MAX_LOG_LINES {
            self.drop_oldest(self.lines.len() - LOG_KEEP_LINES);
        }
        self.bytes = self.bytes.saturating_add(line.len());
        self.lines.push(line);
        while self.bytes > MAX_LOG_BYTES && self.lines.len() > 1 {
            self.drop_oldest(1);
        }
    }

    /// Lines that arrived since the last call. Empty without a cursor.
    pub(crate) fn take_new(&mut self) -> Vec<String> {
        let Some(cursor) = &mut self.cursor else {
            return Vec::new();
        };
        let new_lines = self
            .lines
            .get(*cursor..)
            .map_or_else(Vec::new, <[String]>::to_vec);
        *cursor = self.lines.len();
        new_lines
    }

    /// All buffered lines.
    pub(crate) fn lines(&self) -> &[String] {
        &self.lines
    }

    /// Drop the oldest `count` lines and move the cursor back.
    fn drop_oldest(&mut self, count: usize) {
        let count = count.min(self.lines.len());
        for line in self.lines.drain(..count) {
            self.bytes = self.bytes.saturating_sub(line.len());
        }
        if let Some(cursor) = &mut self.cursor {
            *cursor = cursor.saturating_sub(count);
        }
    }
}

impl Default for BoundedLog {
    fn default() -> Self {
        Self::new()
    }
}

/// Backend state for one launcher window.
pub(crate) struct LauncherState {
    project_dir: PathBuf,
    /// Folder of the saved settings.
    data_dir: PathBuf,
    demo_dir: PathBuf,
    output_dir: PathBuf,
    /// Rust folder and the folders that replace parts of it.
    folders: Folders,
    /// Models of the Rust folder, for the viewer server.
    local: Arc<LocalSource>,
    /// Map lookup and the map status of each demo.
    maps: MapPanel,
    viewer_paths: ViewerPaths,
    cache_file: PathBuf,
    run: Option<ExportRun>,
    fetch_job: Option<Box<dyn JobHandle>>,
    fetch_active: bool,
    fetch_failed: bool,
    fetch_progress: f64,
    viewer: Option<ViewerServer>,
    /// Demos that the viewer plays without an export.
    live: Arc<LiveSessions>,
    viewer_logs: Arc<Mutex<BoundedLog>>,
    viewer_error: String,
    asset_error: String,
    task_logs: HashMap<String, BoundedLog>,
    assets_ok: Option<bool>,
    assets_status_text: String,
    assets_rx: Option<Receiver<Option<String>>>,
}

impl LauncherState {
    /// Build state for `project_dir` with real child processes.
    ///
    /// `data_dir` receives the asset check cache and the saved settings.
    /// `clients` are the installed Rust clients, the best one first.
    pub(crate) fn new(project_dir: &Path, data_dir: &Path, clients: &[RustFolder]) -> Self {
        let project_dir = absolute_path(project_dir);
        let output_dir = default_output_dir(&project_dir, data_dir, clients);
        // A missing folder only means no demos; each write reports its own error.
        let _ = fs::create_dir_all(project_dir.join("demos"));
        let _ = fs::create_dir_all(&output_dir);
        let folders = Folders::new(&project_dir, data_dir, clients);
        let demo_dir = folders.demo_dir();
        let maps = MapPanel::new(
            &project_dir.join("maps"),
            folders.maps_dirs(),
            folders.keeps_maps(),
        );
        let live = LiveSessions::new(demo_dir.clone(), maps.lookup());
        live.set_pack_dir(&output_dir);
        let local = LocalSource::default();
        local.set_root(folders.model_source().map(Path::to_path_buf));
        let mut state = Self {
            folders,
            local: Arc::new(local),
            maps,
            viewer_paths: ViewerPaths::new(&project_dir),
            cache_file: cache_file(data_dir),
            data_dir: data_dir.to_path_buf(),
            project_dir,
            demo_dir,
            output_dir,
            run: None,
            fetch_job: None,
            fetch_active: false,
            fetch_failed: false,
            fetch_progress: 0.0,
            viewer: None,
            live: Arc::new(live),
            viewer_logs: Arc::new(Mutex::new(BoundedLog::with_cursor())),
            viewer_error: String::new(),
            asset_error: String::new(),
            task_logs: HashMap::new(),
            assets_ok: None,
            assets_status_text: String::new(),
            assets_rx: None,
        };
        state.start_asset_check();
        state
    }

    /// Page startup: folders, limits, and the first poll result.
    ///
    /// A folder that cannot be read shows an empty table; the Refresh button
    /// and the folder actions report the error.
    pub(crate) fn initial_state(&mut self) -> Value {
        let demos = scan_demos(&self.demo_dir).unwrap_or_default();
        self.maps.check(&self.demo_dir, &demos);
        let mut state = self.poll_state();
        state["folders"] = self.folders_json();
        state["port"] = json!(DEFAULT_VIEWER_PORT.to_string());
        state["max_demos"] = json!(MAX_DEMOS);
        state["demos"] = json!(demos);
        state["packs"] = self.packs_json();
        state
    }

    /// Set the folders and return them with the refreshed demo rows.
    ///
    /// An empty demo or maps folder uses the one of the Rust folder, and an empty
    /// Rust folder uses no client.
    pub(crate) fn set_folders(
        &mut self,
        rust_dir: &str,
        demo_dir: &str,
        output_dir: &str,
        maps_dir: &str,
    ) -> Value {
        if output_dir.trim().is_empty() {
            return failure("Enter an output folder.");
        }
        // The folders do not depend on each other, so one that cannot be read
        // must not send the next run to an old one.
        self.output_dir = absolute_path(Path::new(output_dir));
        let set = [
            self.folders.set_rust(rust_dir),
            self.folders.set_demos(demo_dir),
            self.folders.set_maps(maps_dir),
        ];
        let reply = self.use_folders();
        match set.into_iter().find_map(Result::err) {
            Some(error) => failure(error),
            None => reply,
        }
    }

    /// Turn the copies of used maps on or off.
    pub(crate) fn set_keep_maps(&mut self, keep: bool) -> Value {
        if let Err(error) = self.folders.set_keep_maps(keep) {
            return failure(error);
        }
        self.maps.set_keep_maps(keep);
        self.live.set_folders(&self.demo_dir, self.maps.lookup());
        json!({ "ok": true })
    }

    /// Apply a folder chosen in a native dialog.
    pub(crate) fn apply_browsed_folder(
        &mut self,
        kind: FolderKind,
        picked: Option<PathBuf>,
    ) -> Value {
        let Some(path) = picked else {
            return json!({ "ok": false, "cancelled": true });
        };
        let text = path_text(&path);
        let set = match kind {
            FolderKind::Rust => self.folders.set_rust(&text),
            FolderKind::Demo => self.folders.set_demos(&text),
            FolderKind::Maps => self.folders.set_maps(&text),
            FolderKind::Output => {
                self.output_dir = path;
                Ok(())
            }
        };
        match set {
            Ok(()) => self.use_folders(),
            Err(error) => failure(error),
        }
    }

    /// Point every part at the folders in use and read the demos again.
    fn use_folders(&mut self) -> Value {
        self.demo_dir = self.folders.demo_dir();
        self.maps.set_folders(self.folders.maps_dirs());
        self.live.set_folders(&self.demo_dir, self.maps.lookup());
        self.live.set_pack_dir(&self.output_dir);
        self.local
            .set_root(self.folders.model_source().map(Path::to_path_buf));
        let demos = match scan_demos(&self.demo_dir) {
            Ok(demos) => demos,
            Err(error) => return failure(error),
        };
        self.maps.check(&self.demo_dir, &demos);
        json!({
            "ok": true,
            "folders": self.folders_json(),
            "demos": demos,
            "packs": self.packs_json(),
        })
    }

    /// Folder fields of the page.
    fn folders_json(&self) -> Value {
        let mut folders = self.folders.page();
        folders["output_dir"] = json!(path_text(&self.output_dir));
        folders
    }

    /// Look up the map of every demo again.
    fn check_maps(&mut self) {
        let demos = scan_demos(&self.demo_dir).unwrap_or_default();
        self.maps.check(&self.demo_dir, &demos);
    }

    /// Folder where a native dialog starts.
    #[must_use]
    pub(crate) fn browse_start_dir(&self, kind: FolderKind, current_path: &str) -> PathBuf {
        let fallback = match kind {
            FolderKind::Rust => self.folders.browse_rust(),
            FolderKind::Demo => self.demo_dir.clone(),
            FolderKind::Output => self.output_dir.clone(),
            FolderKind::Maps => {
                let maps = self.maps.folders().first();
                maps.map_or_else(|| self.maps.cache_dir().to_path_buf(), PathBuf::clone)
            }
        };
        let current = Path::new(current_path);
        if current.is_dir() {
            current.to_path_buf()
        } else {
            fallback
        }
    }

    /// Start a chat or player extraction run.
    pub(crate) fn start_extract(&mut self, demo_names: &[String], extract_kind: &str) -> Value {
        let Some(kind) = ExtractKind::from_name(extract_kind) else {
            return failure(format!("Unknown extract kind: {extract_kind}."));
        };
        if let Some(error) = self.busy_error() {
            return error;
        }
        let demos = match self.batch_demos(demo_names, MAX_DEMOS) {
            Ok(demos) => demos,
            Err(error) => return error,
        };
        let jobs = demos
            .into_iter()
            .map(|(name, demo)| {
                let output = extract_output_path(&self.output_dir, &demo, kind);
                PerTaskJob::new(name, demo, TaskKind::Extract(kind), output)
            })
            .collect();
        self.start_per_task(jobs)
    }

    /// Start a trim run for one demo.
    pub(crate) fn start_trim(
        &mut self,
        demo_name: &str,
        start_sec: Option<&str>,
        end_sec: Option<&str>,
        style_name: &str,
    ) -> Value {
        let Some(style) = TrimStyle::from_name(style_name) else {
            return failure(format!("Unknown trim style: {style_name}."));
        };
        if let Some(error) = self.busy_error() {
            return error;
        }
        let demo = match self.resolve_demo(demo_name) {
            Ok(demo) => demo,
            Err(error) => return error,
        };
        let TrimWindow { start_ms, end_ms } = match validate_trim_timestamps(start_sec, end_sec) {
            Ok(window) => window,
            Err(error) => return failure(error),
        };
        let job = PerTaskJob::new(
            demo_name.to_owned(),
            demo,
            TaskKind::Trim {
                start_ms,
                end_ms,
                style,
            },
            self.output_dir.clone(),
        );
        self.start_per_task(vec![job])
    }

    /// Poll all running work and return the frontend state.
    pub(crate) fn poll_state(&mut self) -> Value {
        self.drain_assets();
        let polled = self.run.as_mut().map_or_default(ExportRun::poll);
        let mut task_logs_new: HashMap<String, Vec<String>> = HashMap::new();
        for (name, message) in polled {
            self.task_logs
                .entry(name.clone())
                .or_default()
                .push(message.clone());
            task_logs_new.entry(name).or_default().push(message);
        }
        self.poll_fetch();
        // An export can have downloaded a map.
        if self.run.as_ref().is_none_or(ExportRun::is_finished) && self.maps.take_recheck() {
            self.check_maps();
        }
        let map_status_new = self.maps.drain();
        let now = Instant::now();
        let tasks = self.run.as_ref().map_or_else(Vec::new, |run| {
            run.tasks()
                .iter()
                .map(|task| task_json(task, now))
                .collect()
        });
        let viewer_logs_new = self.take_viewer_logs();
        let busy = self.is_busy();
        json!({
            "ok": true,
            "busy": busy,
            "tasks": tasks,
            "convert_summary": self.run.as_ref().and_then(|run| packs::summary(run.tasks())),
            "task_logs_new": task_logs_new,
            "assets": self.assets_json(),
            "viewer": self.viewer_json(),
            "viewer_logs_new": viewer_logs_new,
            "maps_checking": self.maps.is_checking(),
            "map_status_new": map_status_new,
            "kept_maps": self.maps.kept_json(&self.live.copy_note()),
        })
    }

    /// Buffered log lines for one demo.
    #[must_use]
    pub(crate) fn task_log(&self, demo_name: &str) -> Vec<String> {
        self.task_logs
            .get(demo_name)
            .map_or_else(Vec::new, |log| log.lines().to_vec())
    }

    /// Start the viewer asset fetch child job.
    pub(crate) fn fetch_assets(&mut self) -> Value {
        if self.viewer.as_ref().is_some_and(ViewerServer::is_running) {
            return failure("Stop the viewer before fetching assets.");
        }
        if self.fetch_active {
            return failure("Fetch already running.");
        }
        if self.assets_rx.is_some() {
            return failure("Wait for the asset check to finish.");
        }
        let Ok(exe) = std::env::current_exe() else {
            return failure("Cannot find the launcher executable.");
        };
        let args = cli_command(&exe, &fetch_args(&self.viewer_paths.assets));
        let outputs = vec![OutputFolder {
            path: self.viewer_paths.assets.clone(),
            nested: true,
        }];
        let job = spawn_job(&args, &self.project_dir, outputs);
        self.fetch_job = Some(job);
        self.mark_fetch_started();
        json!({ "ok": true })
    }

    /// Record that an asset fetch started.
    ///
    /// The folder is not known until the fetch ends. The viewer cannot start
    /// and the Fetch button stays disabled.
    fn mark_fetch_started(&mut self) {
        self.fetch_active = true;
        self.fetch_failed = false;
        self.fetch_progress = 0.0;
        self.assets_ok = None;
        self.asset_error.clear();
        self.assets_status_text = String::from("Viewer assets: Fetching...");
    }

    /// Record that a fetch ended without a usable asset set.
    fn mark_fetch_incomplete(&mut self, status_text: &str) {
        self.assets_ok = Some(false);
        status_text.clone_into(&mut self.assets_status_text);
        self.asset_error.clear();
    }

    /// Stop the active run and the asset fetch.
    pub(crate) fn stop_run(&mut self) -> Value {
        if let Some(run) = self.run.as_mut() {
            run.stop();
        }
        if let Some(mut job) = self.fetch_job.take() {
            job.kill();
            self.fetch_active = false;
            self.mark_fetch_incomplete("Viewer assets: Fetch stopped");
        }
        json!({ "ok": true })
    }

    /// True while a run or the asset fetch is active.
    #[must_use]
    pub(crate) fn is_busy(&self) -> bool {
        self.run.as_ref().is_some_and(|run| !run.is_finished()) || self.fetch_active
    }

    /// True while a child process runs, for the close request of the window.
    ///
    /// The page does not poll while it is hidden, so [`Self::is_busy`] can still
    /// report a job that ended since. This asks the children themselves.
    pub(crate) fn has_running_child(&mut self) -> bool {
        self.run.as_mut().is_some_and(ExportRun::has_running_child)
            || self.fetch_job.as_mut().is_some_and(|job| !job.is_done())
    }

    /// Stop the run, the fetch job, and the viewer server.
    pub(crate) fn shutdown(&mut self) {
        if let Some(run) = self.run.as_mut() {
            run.stop();
        }
        self.run = None;
        if let Some(mut job) = self.fetch_job.take() {
            job.kill();
        }
        self.fetch_active = false;
        if let Some(mut server) = self.viewer.take() {
            server.stop();
        }
        self.live.stop_copies();
    }

    /// JSON block for the asset panel.
    fn assets_json(&self) -> Value {
        let status = if self.folders.model_source().is_some() && !self.fetch_active {
            match self.assets_ok {
                Some(true) => "Viewer models: Rust folder, downloaded set as reserve".to_owned(),
                _ => "Viewer models: Rust folder".to_owned(),
            }
        } else {
            self.assets_status_text.clone()
        };
        json!({
            "ok": self.assets_ok,
            "local": self.folders.model_source().is_some(),
            "checking": self.assets_rx.is_some(),
            "status_text": status,
            "fetch_active": self.fetch_active,
            "fetch_progress": self.fetch_progress,
        })
    }

    /// Error when a run is still active.
    fn busy_error(&self) -> Option<Value> {
        self.run
            .as_ref()
            .filter(|run| !run.is_finished())
            .map(|_| failure("A job is already running."))
    }

    /// Resolve one demo name to a file in the demo folder.
    fn resolve_demo(&self, name: &str) -> Result<PathBuf, Value> {
        if !is_bare_file_name(name) {
            return Err(failure(format!("Invalid demo name: {name}.")));
        }
        let path = self.demo_dir.join(name);
        if !path.is_file() {
            return Err(failure(format!("Demo not found: {name}.")));
        }
        Ok(path)
    }

    /// Check the demo count and resolve every demo path.
    fn batch_demos(
        &self,
        demo_names: &[String],
        limit: usize,
    ) -> Result<Vec<(String, PathBuf)>, Value> {
        if demo_names.is_empty() {
            return Err(failure("Select a demo."));
        }
        if demo_names.len() > limit {
            return Err(failure(format!("Select 1 to {limit} demos.")));
        }
        let mut seen = HashSet::with_capacity(demo_names.len());
        let mut demos = Vec::with_capacity(demo_names.len());
        for name in demo_names {
            if !seen.insert(name.as_str()) {
                return Err(failure(format!("Duplicate demo name: {name}.")));
            }
            demos.push((name.clone(), self.resolve_demo(name)?));
        }
        Ok(demos)
    }

    /// Start one child process for each per-task job.
    fn start_per_task(&mut self, jobs: Vec<PerTaskJob>) -> Value {
        let names: Vec<String> = jobs.iter().map(|job| job.name().to_owned()).collect();
        if let Some(error) = self.prepare_run(&names) {
            return error;
        }
        match ExportRun::per_task(jobs, &self.project_dir) {
            Ok(run) => {
                self.run = Some(run);
                json!({ "ok": true })
            }
            Err(error) => failure(error),
        }
    }

    /// Create the output folder and reset the task logs.
    fn prepare_run(&mut self, names: &[String]) -> Option<Value> {
        if let Err(error) = fs::create_dir_all(&self.output_dir) {
            return Some(failure(format!("Cannot create output folder: {error}.")));
        }
        self.task_logs = names
            .iter()
            .map(|name| (name.clone(), BoundedLog::new()))
            .collect();
        None
    }
}

impl Drop for LauncherState {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// True when the text is a bare file name with no folder parts.
fn is_bare_file_name(name: &str) -> bool {
    if name.contains('\0') || name.ends_with(['/', '\\']) {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none()
}

/// Path text sent to the frontend.
fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Frontend row for one task.
fn task_json(task: &DemoTask, now: Instant) -> Value {
    let elapsed = task.started.map_or_else(String::new, |started| {
        elapsed_text(started, task.ended.unwrap_or(now))
    });
    json!({
        "name": task.name,
        "state": task.state_name(),
        "fraction": task.fraction,
        "elapsed_text": elapsed,
        "status_text": task.status_text(),
    })
}

/// Format a duration as `H:MM:SS`, or `MM:SS` below one hour.
fn elapsed_text(started: Instant, ended: Instant) -> String {
    let seconds = ended.saturating_duration_since(started).as_secs();
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use crate::jobs::{JobEvent, JobHandle};

    use super::{BoundedLog, LauncherState, elapsed_text, is_bare_file_name};

    #[test]
    fn bounded_log_drops_the_oldest_and_keeps_the_cursor() {
        let mut log = BoundedLog::with_cursor();
        log.push("first".to_owned());
        log.push("second".to_owned());
        assert_eq!(
            log.take_new(),
            vec!["first".to_owned(), "second".to_owned()]
        );
        assert_eq!(log.take_new(), Vec::<String>::new());
        for line in ["third", "fourth"] {
            log.push(line.to_owned());
        }
        assert_eq!(
            log.take_new(),
            vec!["third".to_owned(), "fourth".to_owned()]
        );
    }

    #[test]
    fn bounded_log_without_a_cursor_keeps_every_line() {
        let mut log = BoundedLog::new();
        log.push("first".to_owned());
        log.push("second".to_owned());
        assert_eq!(log.take_new(), Vec::<String>::new());
        assert_eq!(log.lines(), ["first", "second"]);
    }

    #[test]
    fn bare_file_names_are_the_rpc_path_boundary() {
        for name in [
            "",
            ".",
            "..",
            "..\\",
            "../",
            "..\\a.dem",
            "/",
            "\\",
            "C:",
            "C:\\",
            "C:/x",
            "C:a.dem",
            "\\\\?\\C:\\x",
            "\\\\server\\share\\a.dem",
            "//server/share/a.dem",
            "matches\\a.dem",
            "matches/a.dem",
            "a.dem/",
            "a.dem\\",
            "a\0.dem",
        ] {
            assert!(!is_bare_file_name(name), "{name:?} must be rejected");
        }
        for name in ["a.dem", "Match One.dem", "a-b_c.123.dem", "...dem"] {
            assert!(is_bare_file_name(name), "{name:?} must be accepted");
        }
    }

    #[test]
    fn elapsed_text_adds_hours() {
        let start = Instant::now();
        assert_eq!(elapsed_text(start, start), "00:00");
        assert_eq!(
            elapsed_text(start, start + Duration::from_secs(65)),
            "01:05"
        );
        assert_eq!(
            elapsed_text(start, start + Duration::from_mins(75)),
            "1:15:00"
        );
    }

    fn state_with_demos() -> (tempfile::TempDir, LauncherState) {
        let dir = tempfile::tempdir().expect("temp dir");
        let state = LauncherState::new(dir.path(), &dir.path().join("data"), &[]);
        std::fs::write(state.demo_dir.join("a.dem"), b"x").expect("demo file");
        std::fs::write(state.demo_dir.join("b.dem"), b"x").expect("demo file");
        (dir, state)
    }

    #[test]
    fn set_folders_keeps_the_output_folder_usable() {
        let (dir, mut state) = state_with_demos();
        let demos = state.demo_dir.to_string_lossy().into_owned();
        let output = state.output_dir.clone();
        for empty in ["", "  "] {
            assert_eq!(state.set_folders("", &demos, empty, "")["ok"], false);
            assert_eq!(state.output_dir, output);
        }
        let missing = dir.path().join("missing").to_string_lossy().into_owned();
        let other = dir.path().join("other");
        let reply = state.set_folders("", &missing, &other.to_string_lossy(), "");
        assert_eq!(reply["ok"], false, "the demo folder cannot be read");
        assert_eq!(state.output_dir, other);
    }

    #[test]
    fn a_saved_maps_folder_that_is_gone_does_not_block_the_others() {
        let (dir, mut state) = state_with_demos();
        let demos = state.demo_dir.to_string_lossy().into_owned();
        let output = dir.path().join("other").to_string_lossy().into_owned();
        let maps = dir.path().join("my-maps");
        let maps_text = maps.to_string_lossy().into_owned();
        std::fs::create_dir(&maps).expect("maps folder");
        assert_eq!(
            state.set_folders("", &demos, &output, &maps_text)["ok"],
            true
        );
        std::fs::remove_dir(&maps).expect("remove the maps folder");
        assert_eq!(
            state.set_folders("", &demos, &output, &maps_text)["ok"],
            true
        );
        let unknown = dir.path().join("unknown").to_string_lossy().into_owned();
        assert_eq!(
            state.set_folders("", &demos, &output, &unknown)["ok"],
            false
        );
    }

    #[test]
    fn duplicate_demo_names_are_rejected() {
        let (_dir, mut state) = state_with_demos();
        let reply = state.start_export(&["a.dem".to_owned(), "a.dem".to_owned()], "full");
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"], "Duplicate demo name: a.dem.");
        assert!(state.run.is_none());
    }

    #[test]
    fn fetching_assets_outranks_a_stale_asset_error() {
        let (_dir, mut state) = state_with_demos();
        state.asset_error = String::from("Get the viewer assets first.");
        state.fetch_active = true;
        assert_eq!(
            state.poll_state()["viewer"]["status_text"],
            "Fetching assets..."
        );
    }

    /// Job handle with a fixed end state and no events.
    struct FinishedJob {
        code: Option<i32>,
    }

    impl JobHandle for FinishedJob {
        fn drain_events(&mut self) -> Vec<JobEvent> {
            Vec::new()
        }

        fn is_done(&mut self) -> bool {
            true
        }

        fn exit_code(&mut self) -> Option<i32> {
            self.code
        }

        fn kill(&mut self) {}
    }

    /// Job handle that is still running until it is killed.
    struct RunningJob;

    impl JobHandle for RunningJob {
        fn drain_events(&mut self) -> Vec<JobEvent> {
            Vec::new()
        }

        fn is_done(&mut self) -> bool {
            false
        }

        fn exit_code(&mut self) -> Option<i32> {
            None
        }

        fn kill(&mut self) {}
    }

    #[test]
    fn starting_a_fetch_clears_the_asset_result() {
        let (_dir, mut state) = state_with_demos();
        state.assets_rx = None;
        state.assets_ok = Some(true);
        state.asset_error = String::from("Get the viewer assets first.");
        state.mark_fetch_started();
        assert_eq!(state.assets_ok, None);
        assert!(state.fetch_active);
        assert_eq!(state.asset_error, "");
        assert_eq!(state.assets_status_text, "Viewer assets: Fetching...");
        assert_eq!(state.assets_json()["checking"], false);
    }

    #[test]
    fn a_failed_fetch_requires_a_new_fetch() {
        let (_dir, mut state) = state_with_demos();
        state.assets_rx = None;
        state.assets_ok = Some(true);
        state.fetch_active = true;
        state.fetch_job = Some(Box::new(FinishedJob { code: Some(1) }));
        state.poll_fetch();
        assert_eq!(state.assets_ok, Some(false));
        assert!(!state.fetch_active);
        assert_eq!(
            state.assets_status_text,
            "Viewer assets: Missing (fetch failed)"
        );
    }

    #[test]
    fn a_stopped_fetch_requires_a_new_fetch() {
        let (_dir, mut state) = state_with_demos();
        state.assets_rx = None;
        state.assets_ok = Some(true);
        state.fetch_active = true;
        state.fetch_job = Some(Box::new(RunningJob));
        state.stop_run();
        assert_eq!(state.assets_ok, Some(false));
        assert!(!state.fetch_active);
        assert_eq!(state.assets_status_text, "Viewer assets: Fetch stopped");
        assert!(state.fetch_job.is_none());
    }

    #[test]
    fn a_job_that_ended_without_a_poll_does_not_block_closing() {
        let (_dir, mut state) = state_with_demos();
        state.mark_fetch_started();
        state.fetch_job = Some(Box::new(RunningJob));
        assert!(state.has_running_child());
        state.fetch_job = Some(Box::new(FinishedJob { code: Some(0) }));
        assert!(state.is_busy(), "no poll has seen the exit");
        assert!(!state.has_running_child());
    }

    #[test]
    fn a_fetch_is_rejected_while_the_asset_check_runs() {
        let (_dir, mut state) = state_with_demos();
        let (_sender, receiver) = mpsc::channel();
        state.assets_rx = Some(receiver);
        let reply = state.fetch_assets();
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"], "Wait for the asset check to finish.");
        assert!(!state.fetch_active);
        assert!(state.fetch_job.is_none());
    }

    #[test]
    fn trim_rejects_names_that_leave_the_demo_folder() {
        let (_dir, mut state) = state_with_demos();
        let reply = state.start_trim("..\\a.dem", None, Some("10"), "synthetic");
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"], "Invalid demo name: ..\\a.dem.");
        let reply = state.start_trim("missing.dem", None, Some("10"), "synthetic");
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["error"], "Demo not found: missing.dem.");
        assert!(state.run.is_none());
    }
}
