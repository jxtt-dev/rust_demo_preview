//! Converted demos of the output folder: listing, conversion, and restore.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use demo_parser_core::replay::{PackFile, is_pack};
use serde_json::{Value, json};

use super::{DemoTask, LauncherState, find_demo, path_text, scan_demos};
use crate::jobs::{ExportRun, PerTaskJob, TaskKind, TaskState};
use crate::rpc::failure;
use crate::wire::PackKind;

/// File name of the input list of a conversion, in the settings folder.
const LIST_FILE: &str = "convert-list.txt";

/// Rows of the rustpack files in `folder`, sorted by name.
///
/// A file that cannot be opened stays in the list with its problem.
fn scan_packs(folder: &Path) -> Vec<Value> {
    let Ok(entries) = fs::read_dir(folder) else {
        // The conversion reports a folder that cannot be used.
        return Vec::new();
    };
    let mut packs: Vec<(String, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| Some((entry.file_name().to_str()?.to_owned(), entry.path())))
        .filter(|(_, path)| is_pack(path) && path.is_file())
        .collect();
    packs.sort_by_key(|(name, _)| (name.to_lowercase(), name.clone()));
    packs
        .iter()
        .map(|(name, path)| pack_row(name, path))
        .collect()
}

fn pack_row(name: &str, path: &Path) -> Value {
    let metadata = fs::metadata(path).ok();
    let mtime = metadata
        .as_ref()
        .and_then(|data| data.modified().ok())
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|time| time.as_secs_f64());
    let mut row = json!({
        "name": name,
        "mtime": mtime,
        "size_bytes": metadata.map_or(0, |data| data.len()),
    });
    match PackFile::open(path) {
        Ok(pack) => {
            let demo = pack.demo();
            row["demo_bytes"] = json!(demo.as_ref().map(|demo| demo.bytes));
            row["demo_name"] = json!(demo.map(|demo| demo.name));
        }
        Err(error) => row["problem"] = json!(error.to_string()),
    }
    row
}

/// Totals of a conversion, or `None` for another kind of run.
pub(super) fn summary(tasks: &[DemoTask]) -> Option<Value> {
    let tasks: Vec<&DemoTask> = tasks
        .iter()
        .filter(|task| task.kind == TaskKind::Replay)
        .collect();
    if tasks.is_empty() {
        return None;
    }
    let done = tasks
        .iter()
        .filter(|task| task.state != TaskState::Running)
        .count();
    let failed = tasks
        .iter()
        .filter(|task| matches!(task.state, TaskState::Failed(_)))
        .count();
    let packs = || tasks.iter().filter_map(|task| task.pack.as_ref());
    Some(json!({
        "done": done,
        "failed": failed,
        "total": tasks.len(),
        "demo_bytes": packs().map(|pack| pack.demo_bytes).sum::<u64>(),
        "pack_bytes": packs().map(|pack| pack.pack_bytes).sum::<u64>(),
    }))
}

impl LauncherState {
    /// Demos and converted demos of the current folders.
    pub(crate) fn list_files(&self) -> Value {
        match scan_demos(&self.demo_dir) {
            Ok(demos) => json!({ "ok": true, "demos": demos, "packs": self.packs_json() }),
            Err(error) => failure(error),
        }
    }

    pub(super) fn packs_json(&self) -> Value {
        json!(scan_packs(&self.output_dir))
    }

    /// Convert demos into rustpack files. There is no limit on their number.
    pub(crate) fn start_export(&mut self, demo_names: &[String], contents: &str) -> Value {
        let Some(contents) = PackKind::from_name(contents) else {
            return failure(format!("Unknown pack contents: {contents}."));
        };
        if let Some(error) = self.busy_error() {
            return error;
        }
        let demos = match self.batch_demos(demo_names, usize::MAX) {
            Ok(demos) => demos,
            Err(error) => return error,
        };
        let tasks: Vec<DemoTask> = demos
            .into_iter()
            .map(|(name, demo)| DemoTask::new(name, demo, TaskKind::Replay))
            .collect();
        if let Some(error) = self.prepare_run(demo_names) {
            return error;
        }
        // A command line cannot hold the paths of a large folder.
        let list = self.data_dir.join(LIST_FILE);
        let paths: Vec<String> = tasks.iter().map(|task| path_text(&task.demo)).collect();
        if let Err(error) =
            fs::create_dir_all(&self.data_dir).and_then(|()| fs::write(&list, paths.join("\n")))
        {
            return failure(format!("Cannot write {}: {error}.", list.display()));
        }
        match ExportRun::export_batch(
            tasks,
            (&list, contents),
            &self.output_dir,
            self.maps.cache_dir(),
            self.maps.folders(),
            self.folders.keeps_maps(),
            &self.project_dir,
        ) {
            Ok(run) => {
                self.run = Some(run);
                self.maps.recheck_after_run();
                json!({ "ok": true })
            }
            Err(error) => failure(error),
        }
    }

    /// Write the recorded demo of a converted file into the demo folder.
    pub(crate) fn restore_pack(&mut self, name: &str) -> Value {
        if let Some(error) = self.busy_error() {
            return error;
        }
        let Some(path) = find_demo(&self.output_dir, name).filter(|path| is_pack(path)) else {
            return failure(format!("File not found: {name}."));
        };
        let job = PerTaskJob::new(
            name.to_owned(),
            path,
            TaskKind::Restore,
            self.demo_dir.clone(),
        );
        let reply = self.start_per_task(vec![job]);
        self.maps.recheck_after_run();
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::PackResult;

    #[test]
    fn a_broken_file_stays_in_the_list_with_its_problem() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("b.rustpack"), b"no pack").expect("write");
        fs::write(dir.path().join("a.dem"), b"no pack").expect("write");
        let rows = scan_packs(dir.path());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["name"], "b.rustpack");
        assert_eq!(rows[0]["size_bytes"], 7);
        assert!(rows[0]["problem"].is_string());
        assert_eq!(
            scan_packs(&dir.path().join("missing")),
            Vec::<serde_json::Value>::new()
        );
    }

    #[test]
    fn the_summary_adds_the_finished_files() {
        let task = |name: &str| DemoTask::new(name.to_owned(), name.into(), TaskKind::Replay);
        let mut tasks = vec![task("a.dem"), task("b.dem"), task("c.dem")];
        tasks[0].state = TaskState::Done;
        tasks[0].pack = Some(PackResult {
            demo_bytes: 100,
            pack_bytes: 40,
            skipped: false,
            no_replay: None,
        });
        tasks[1].state = TaskState::Failed("bad".to_owned());
        let expected = json!({
            "done": 2, "failed": 1, "total": 3, "demo_bytes": 100, "pack_bytes": 40,
        });
        assert_eq!(summary(&tasks), Some(expected));
        assert_eq!(summary(&[]), None);
    }
}
