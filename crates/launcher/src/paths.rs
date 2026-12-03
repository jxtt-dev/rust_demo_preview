//! Project root, viewer folder, and output path resolution.
//!
//! The viewer folders live next to the executable in a packaged build.
//! Output names use the demo file stem.

use std::path::{Path, PathBuf};

use crate::wire::ExtractKind;

/// Folder that marks a project root.
const VIEWER_FOLDER: &str = "demo_viewer";

/// Number of parent folders to check for the viewer folder.
const ROOT_SEARCH_DEPTH: usize = 2;

/// Folders of the viewer that the launcher fills and serves.
pub(crate) struct ViewerPaths {
    /// Folder served by the viewer server; holds the page and the assets.
    pub(crate) public: PathBuf,
    /// Built viewer page.
    pub(crate) dist: PathBuf,
    /// Model files and catalog that the asset fetch writes.
    pub(crate) assets: PathBuf,
}

impl ViewerPaths {
    /// Viewer folders below one project root.
    #[must_use]
    pub(crate) fn new(project_dir: &Path) -> Self {
        let viewer = project_dir.join(VIEWER_FOLDER);
        let public = viewer.join("public");
        Self {
            assets: public.join("assets"),
            public,
            dist: viewer.join("dist"),
        }
    }
}

/// Resolve the project root from a launcher executable path.
///
/// Uses the executable folder when it holds the viewer folder. Otherwise
/// checks up to two parent folders, which covers `target/debug` and
/// `target/release` builds. Falls back to the executable folder.
#[must_use]
pub(crate) fn resolve_project_root(exe_path: &Path) -> PathBuf {
    let Some(exe_dir) = exe_path.parent() else {
        return PathBuf::from(".");
    };
    if exe_dir.join(VIEWER_FOLDER).is_dir() {
        return exe_dir.to_path_buf();
    }
    let mut current = exe_dir;
    for _ in 0..ROOT_SEARCH_DEPTH {
        let Some(parent) = current.parent() else {
            break;
        };
        if parent.join(VIEWER_FOLDER).is_dir() {
            return parent.to_path_buf();
        }
        current = parent;
    }
    exe_dir.to_path_buf()
}

/// Project root of the running launcher.
#[must_use]
pub(crate) fn project_root() -> PathBuf {
    std::env::current_exe().map_or_else(|_| PathBuf::from("."), |exe| resolve_project_root(&exe))
}

/// Writable folder for the launcher cache and the `WebView2` user profile.
#[must_use]
pub(crate) fn data_dir() -> PathBuf {
    let fallback = std::env::temp_dir().join("RustDemoPreview");
    std::env::var_os("LOCALAPPDATA").map_or(fallback, |local| {
        PathBuf::from(local).join("RustDemoPreview")
    })
}

/// Writable folder for the `WebView2` user profile.
#[must_use]
pub(crate) fn webview_data_dir() -> PathBuf {
    data_dir().join("WebView2")
}

/// Make a path absolute without requiring that it exists.
#[must_use]
pub(crate) fn absolute_path(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Extract output path for one demo.
#[must_use]
pub(crate) fn extract_output_path(output_dir: &Path, demo: &Path, kind: ExtractKind) -> PathBuf {
    let suffix = match kind {
        ExtractKind::Chat => "-chat.jsonl",
        ExtractKind::Players => "-players.json",
    };
    output_dir.join(format!("{}{suffix}", file_stem(demo)))
}

/// Demo file stem, or `demo` when the path has no stem.
///
/// Demo names reach the backend as UTF-8 text, so the stem is UTF-8 too.
fn file_stem(demo: &Path) -> String {
    demo.file_stem()
        .and_then(std::ffi::OsStr::to_str)
        .map_or_else(|| "demo".to_owned(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_root_uses_exe_folder_with_viewer() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir(dir.path().join(VIEWER_FOLDER)).expect("viewer folder");
        let exe = dir.path().join("RustDemoPreview.exe");
        assert_eq!(resolve_project_root(&exe), dir.path());
    }

    #[test]
    fn project_root_searches_two_parents_for_target_builds() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir(dir.path().join(VIEWER_FOLDER)).expect("viewer folder");
        let exe = dir
            .path()
            .join("target")
            .join("release")
            .join("launcher.exe");
        assert_eq!(resolve_project_root(&exe), dir.path());
    }

    #[test]
    fn project_root_falls_back_to_exe_folder_past_search_depth() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir(dir.path().join(VIEWER_FOLDER)).expect("viewer folder");
        let deep = dir.path().join("a").join("b").join("c");
        let exe = deep.join("launcher.exe");
        assert_eq!(resolve_project_root(&exe), deep);
    }

    #[test]
    fn viewer_paths_sit_below_the_project_viewer_folder() {
        let paths = ViewerPaths::new(Path::new("C:/project"));
        assert_eq!(paths.public, Path::new("C:/project/demo_viewer/public"));
        assert_eq!(paths.dist, Path::new("C:/project/demo_viewer/dist"));
        assert_eq!(
            paths.assets,
            Path::new("C:/project/demo_viewer/public/assets")
        );
    }

    #[test]
    fn output_paths_use_demo_stem() {
        let out = Path::new("out");
        let demo = Path::new("matches").join("Match One.dem");
        assert_eq!(
            extract_output_path(out, &demo, ExtractKind::Chat),
            out.join("Match One-chat.jsonl")
        );
        assert_eq!(
            extract_output_path(out, &demo, ExtractKind::Players),
            out.join("Match One-players.json")
        );
    }

    #[test]
    fn output_paths_fall_back_to_demo_stem_name() {
        let out = Path::new("out");
        assert_eq!(
            extract_output_path(out, Path::new(""), ExtractKind::Chat),
            out.join("demo-chat.jsonl")
        );
    }
}
