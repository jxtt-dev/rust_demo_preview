//! Folder settings: one Rust folder supplies the demos, the maps, and the models.
//!
//! The demo folder and the maps folder below it are optional and replace the
//! folder of the client. The client is only read.

use std::path::{Path, PathBuf};

use demo_parser_assets::{ClientAssets, RustFolder, inspect_rust_folder};
use demo_parser_core::fsutil::write_atomic;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::paths::absolute_path;

use super::{path_text, scan_demos};

/// Shown when the client keeps its models in a form that cannot be read.
const BUNDLES_NOTE: &str = "Its models are Unity bundles of the older engine, which this tool \
     cannot read. The viewer uses the downloaded models.";

/// Settings file in the launcher data folder.
const SETTINGS_FILE: &str = "settings.json";
/// Folders for demos and for output below the project folder.
const DEMOS_FOLDER: &str = "demos";
const OUTPUT_FOLDER: &str = "output";

/// Settings that stay between launcher starts.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
struct Settings {
    /// Rust client folder. `None` takes the installed client; empty means none.
    #[serde(rename = "rust_dir")]
    rust: Option<PathBuf>,
    /// Demo folder in place of the client's.
    #[serde(rename = "demo_dir")]
    demos: Option<PathBuf>,
    /// Maps folder that is searched before the client's.
    #[serde(rename = "maps_dir")]
    maps: Option<PathBuf>,
    /// Copy the maps of the game that a demo uses into the map cache.
    keep_maps: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            rust: None,
            demos: None,
            maps: None,
            keep_maps: true,
        }
    }
}

/// Folder part of the launcher state.
pub(super) struct Folders {
    settings: Settings,
    settings_file: PathBuf,
    /// Demo folder of the tool itself.
    own_demos: PathBuf,
    /// Client that Steam has installed, used until a person chooses one.
    detected: Option<RustFolder>,
    /// The client in use, or why the chosen folder is not one.
    rust: Option<Result<RustFolder, String>>,
}

impl Folders {
    /// Read the saved settings. `clients` are the installed clients, best first.
    pub(super) fn new(project_dir: &Path, data_dir: &Path, clients: &[RustFolder]) -> Self {
        let settings_file = data_dir.join(SETTINGS_FILE);
        let settings = std::fs::read(&settings_file)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let mut folders = Self {
            settings,
            settings_file,
            own_demos: project_dir.join(DEMOS_FOLDER),
            detected: clients.first().cloned(),
            rust: None,
        };
        folders.look_again();
        folders
    }

    /// Look at the client in use again, for example after an update of the game.
    pub(super) fn look_again(&mut self) {
        let root = match &self.settings.rust {
            Some(root) if root.as_os_str().is_empty() => None,
            Some(root) => Some(root.as_path()),
            None => self.detected.as_ref().map(|client| client.root.as_path()),
        };
        self.rust = root.map(|root| inspect_rust_folder(root).map_err(|error| format!("{error}.")));
    }

    /// The client in use.
    fn client(&self) -> Option<&RustFolder> {
        self.rust.as_ref()?.as_ref().ok()
    }

    /// Client folder that can supply models.
    pub(super) fn model_source(&self) -> Option<&Path> {
        self.client()
            .filter(|client| client.assets == ClientAssets::Store)
            .map(|client| client.root.as_path())
    }

    /// Folder that holds the demos of the table.
    ///
    /// Without a choice this is the client's folder. A client that was only
    /// detected does not hide demos that already lie in the tool's own folder.
    pub(super) fn demo_dir(&self) -> PathBuf {
        self.settings
            .demos
            .clone()
            .unwrap_or_else(|| self.default_demo_dir())
    }

    fn default_demo_dir(&self) -> PathBuf {
        let client = self.client().and_then(|client| client.demos.clone());
        match client {
            Some(client) if self.settings.rust.is_some() || !self.has_own_demos() => client,
            _ => self.own_demos.clone(),
        }
    }

    fn has_own_demos(&self) -> bool {
        scan_demos(&self.own_demos).is_ok_and(|demos| !demos.is_empty())
    }

    /// Folders with map files, the chosen one first.
    pub(super) fn maps_dirs(&self) -> Vec<PathBuf> {
        let client = self.client().and_then(|client| client.maps.clone());
        self.settings.maps.iter().cloned().chain(client).collect()
    }

    /// Set the client folder. Empty text uses none.
    ///
    /// The folder may lie in the client or around it; the client's own folder is
    /// what is kept.
    pub(super) fn set_rust(&mut self, text: &str) -> Result<(), String> {
        if text.trim() == self.rust_text() {
            self.look_again();
            return Ok(());
        }
        let root = match text.trim() {
            "" => PathBuf::new(),
            text => {
                let client = inspect_rust_folder(&absolute_path(Path::new(text)));
                client.map_err(|error| format!("{error}."))?.root
            }
        };
        self.change(|settings| settings.rust = Some(root))?;
        self.look_again();
        Ok(())
    }

    /// Set the demo folder. Empty text goes back to the client's.
    pub(super) fn set_demos(&mut self, text: &str) -> Result<(), String> {
        let folder = chosen(text);
        // The page sends every field with every change. A saved folder that is
        // gone, such as a removed drive, must not block the others.
        if folder == self.settings.demos {
            return Ok(());
        }
        if let Some(path) = &folder {
            scan_demos(path)?;
        }
        self.change(|settings| settings.demos = folder)
    }

    /// Set the maps folder. Empty text goes back to the client's.
    pub(super) fn set_maps(&mut self, text: &str) -> Result<(), String> {
        let folder = chosen(text);
        if folder == self.settings.maps {
            return Ok(());
        }
        if let Some(path) = &folder {
            std::fs::read_dir(path).map_err(|error| {
                format!("Cannot read the maps folder {}: {error}.", path.display())
            })?;
        }
        self.change(|settings| settings.maps = folder)
    }

    pub(super) fn keeps_maps(&self) -> bool {
        self.settings.keep_maps
    }

    /// Set if used maps are copied.
    pub(super) fn set_keep_maps(&mut self, keep: bool) -> Result<(), String> {
        self.change(|settings| settings.keep_maps = keep)
    }

    /// Change the settings and save them.
    fn change(&mut self, edit: impl FnOnce(&mut Settings)) -> Result<(), String> {
        edit(&mut self.settings);
        let text = serde_json::to_vec_pretty(&self.settings)
            .map_err(|error| format!("Cannot save the settings: {error}."))?;
        write_atomic(&self.settings_file, &text)
            .map_err(|error| format!("Cannot save the settings: {error}."))
    }

    /// Client folder as page text; empty without one.
    fn rust_text(&self) -> String {
        match (&self.settings.rust, &self.detected) {
            (Some(root), _) => path_text(root),
            (None, Some(client)) => path_text(&client.root),
            (None, None) => String::new(),
        }
    }

    /// What the page shows: the three fields, what stands in for an empty one,
    /// and what the client folder holds.
    pub(super) fn page(&self) -> Value {
        let text = |path: &Option<PathBuf>| path.as_deref().map_or_default(path_text);
        let (status, found) = match &self.rust {
            None => (
                "Not set. Choose the folder of the game to use its demos, maps, and models."
                    .to_owned(),
                None,
            ),
            Some(Err(error)) => (error.clone(), Some(false)),
            Some(Ok(client)) => (contents(client), Some(true)),
        };
        let maps = self.client().and_then(|client| client.maps.clone());
        json!({
            "rust_dir": self.rust_text(),
            "rust_status": status,
            "rust_found": found,
            "demo_dir": text(&self.settings.demos),
            "demo_hint": path_text(&self.default_demo_dir()),
            "maps_dir": text(&self.settings.maps),
            "maps_hint": text(&maps),
        })
    }

    /// Folder where the browse dialog for the client starts.
    pub(super) fn browse_rust(&self) -> PathBuf {
        PathBuf::from(self.rust_text())
    }
}

fn chosen(text: &str) -> Option<PathBuf> {
    let text = text.trim();
    (!text.is_empty()).then(|| absolute_path(Path::new(text)))
}

/// Output folder of a new launcher: next to the tool, but never in a game folder.
pub(super) fn default_output_dir(
    project_dir: &Path,
    data_dir: &Path,
    clients: &[RustFolder],
) -> PathBuf {
    let in_game = clients
        .iter()
        .any(|client| project_dir.starts_with(&client.root));
    let base = if in_game { data_dir } else { project_dir };
    base.join(OUTPUT_FOLDER)
}

/// What a client folder holds, in words.
fn contents(client: &RustFolder) -> String {
    let count = |folder: &Option<PathBuf>, extension: &str| {
        let entries = folder.as_deref().map(std::fs::read_dir);
        let entries = entries.into_iter().flatten().flatten().flatten();
        entries
            .filter(|entry| {
                let path = entry.path();
                path.extension()
                    .is_some_and(|found| found.eq_ignore_ascii_case(extension))
            })
            .count()
    };
    let (mut found, mut missing) = (Vec::new(), Vec::new());
    for (number, one) in [
        (count(&client.demos, "dem"), "demo"),
        (count(&client.maps, "map"), "map"),
    ] {
        match number {
            0 => missing.push(format!("{one}s")),
            1 => found.push(format!("1 {one}")),
            _ => found.push(format!("{number} {one}s")),
        }
    }
    match client.assets {
        ClientAssets::Store => found.push("the models of the game".to_owned()),
        ClientAssets::Bundles => {}
        ClientAssets::Missing => missing.push("models".to_owned()),
    }
    let mut sentences = Vec::new();
    if !found.is_empty() {
        sentences.push(format!("Found {}.", in_words(&found)));
    }
    if !missing.is_empty() {
        sentences.push(format!("Not found: {}.", missing.join(", ")));
    }
    if client.assets == ClientAssets::Bundles {
        sentences.push(BUNDLES_NOTE.to_owned());
    }
    sentences.join(" ")
}

fn in_words(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [first @ .., last] => format!("{}, and {last}", first.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A client with one demo and two maps, and with the given asset folder.
    fn client(parent: &Path, assets: &str) -> RustFolder {
        let root = parent.join("Rust");
        for folder in ["Demos", "maps", assets] {
            std::fs::create_dir_all(root.join(folder)).expect("client folder");
        }
        for file in [
            "RustClient.exe",
            "Demos/a.dem",
            "maps/a.map",
            "maps/b.map",
            &format!("{assets}/client.fpack"),
        ] {
            std::fs::write(root.join(file), b"x").expect("client file");
        }
        inspect_rust_folder(&root).expect("client")
    }

    struct Place {
        _dir: tempfile::TempDir,
        root: PathBuf,
        project: PathBuf,
        data: PathBuf,
    }

    impl Place {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("temp dir");
            let root = absolute_path(dir.path());
            let (project, data) = (root.join("tool"), root.join("data"));
            std::fs::create_dir_all(project.join(DEMOS_FOLDER)).expect("demo folder");
            Self {
                _dir: dir,
                root,
                project,
                data,
            }
        }

        fn folders(&self, clients: &[RustFolder]) -> Folders {
            Folders::new(&self.project, &self.data, clients)
        }
    }

    #[test]
    fn an_installed_client_supplies_everything() {
        let place = Place::new();
        let game = client(&place.root, "data/content");
        let folders = place.folders(std::slice::from_ref(&game));
        assert_eq!(folders.demo_dir(), game.root.join("Demos"));
        assert_eq!(folders.maps_dirs(), [game.root.join("maps")]);
        assert_eq!(folders.model_source(), Some(game.root.as_path()));
        let page = folders.page();
        assert_eq!(page["rust_dir"], path_text(&game.root));
        assert_eq!(page["rust_found"], true);
        assert_eq!(
            page["rust_status"],
            "Found 1 demo, 2 maps, and the models of the game."
        );
        assert_eq!(page["demo_dir"], "");
        assert_eq!(page["demo_hint"], path_text(&game.root.join("Demos")));
        assert!(!place.data.exists(), "nothing was chosen, nothing is saved");
    }

    #[test]
    fn a_detected_client_does_not_hide_the_own_demos() {
        let place = Place::new();
        let game = client(&place.root, "data/content");
        let own = place.project.join(DEMOS_FOLDER);
        std::fs::write(own.join("mine.dem"), b"x").expect("demo");
        let mut folders = place.folders(std::slice::from_ref(&game));
        assert_eq!(folders.demo_dir(), own);
        folders.set_rust("").expect("no client");
        folders
            .set_rust(&path_text(&game.root.join("maps")))
            .expect("a folder in the client is enough");
        assert_eq!(folders.demo_dir(), game.root.join("Demos"), "now chosen");
        let again = place.folders(&[]);
        assert_eq!(again.model_source(), Some(game.root.as_path()));
    }

    #[test]
    fn separate_folders_replace_those_of_the_client() {
        let place = Place::new();
        let game = client(&place.root, "data/content");
        let mut folders = place.folders(std::slice::from_ref(&game));
        let (demos, maps) = (place.root.join("my demos"), place.root.join("my maps"));
        for folder in [&demos, &maps] {
            std::fs::create_dir(folder).expect("folder");
        }
        folders
            .set_demos(&format!(" {} ", demos.display()))
            .expect("demos");
        folders.set_maps(&path_text(&maps)).expect("maps");
        assert!(folders.set_demos("Z:/no such folder").is_err());
        assert!(folders.set_maps("Z:/no such folder").is_err());
        let mut again = place.folders(&[]);
        assert_eq!(again.demo_dir(), demos);
        assert_eq!(again.maps_dirs(), [maps.as_path()]);
        std::fs::remove_dir(&maps).expect("remove");
        assert!(again.set_maps(&path_text(&maps)).is_ok(), "nothing changed");
        again.set_demos("").expect("back");
        again.set_maps("").expect("back");
        assert_eq!(again.demo_dir(), place.project.join(DEMOS_FOLDER));
        assert_eq!(again.maps_dirs(), Vec::<PathBuf>::new());
    }

    #[test]
    fn settings_of_older_versions_and_damaged_ones_are_read() {
        let place = Place::new();
        let game = client(&place.root, "data/content");
        std::fs::create_dir(&place.data).expect("data folder");
        let file = place.data.join(SETTINGS_FILE);
        std::fs::write(&file, r#"{"maps_dir":"D:/maps"}"#).expect("settings");
        let folders = place.folders(std::slice::from_ref(&game));
        assert_eq!(
            folders.maps_dirs(),
            [PathBuf::from("D:/maps"), game.root.join("maps")]
        );
        assert_eq!(folders.demo_dir(), game.root.join("Demos"));
        assert!(folders.keeps_maps(), "on without a saved setting");
        let mut folders = place.folders(&[]);
        folders.set_keep_maps(false).expect("saved");
        assert!(!place.folders(&[]).keeps_maps());
        std::fs::write(&file, "{broken").expect("settings");
        assert_eq!(place.folders(&[]).maps_dirs(), Vec::<PathBuf>::new());
    }

    #[test]
    fn a_folder_without_a_client_is_refused_and_a_lost_one_is_named() {
        let place = Place::new();
        let game = client(&place.root, "Bundles");
        let mut folders = place.folders(&[]);
        assert_eq!(folders.page()["rust_found"], Value::Null);
        let error = folders.set_rust(&path_text(&place.project));
        assert!(error.is_err_and(|error| error.contains("No Rust client")));
        folders.set_rust(&path_text(&game.root)).expect("client");
        assert_eq!(folders.model_source(), None);
        let status = folders.page()["rust_status"].to_string();
        assert!(status.contains("Found 1 demo and 2 maps."), "{status}");
        assert!(status.contains("downloaded models"), "{status}");
        std::fs::remove_dir_all(&game.root).expect("remove");
        folders
            .set_rust(&path_text(&game.root))
            .expect("an unchanged field does not block the others");
        assert_eq!(folders.page()["rust_found"], false);
        assert_eq!(folders.maps_dirs(), Vec::<PathBuf>::new());
    }

    #[test]
    fn output_never_starts_in_the_game() {
        let place = Place::new();
        let game = client(&place.root, "data/content");
        let clients = std::slice::from_ref(&game);
        let inside = game.root.join("tools");
        assert_eq!(
            default_output_dir(&inside, &place.data, clients),
            place.data.join(OUTPUT_FOLDER)
        );
        assert_eq!(
            default_output_dir(&place.project, &place.data, clients),
            place.project.join(OUTPUT_FOLDER)
        );
    }
}
