//! Installed Rust clients: where they are, and what they hold.
//!
//! One game folder can supply the demos, the maps, and the models. Clients that
//! Steam knows are found through its library list. Everything here only reads.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use demo_parser_gamefiles::{CONTENT_FOLDER, INDEX_FILE};

/// Steam folder names of the public client and the staging branch.
const GAME_FOLDERS: [&str; 2] = ["Rust", "RustStaging"];
/// Program that marks the folder of a client.
const CLIENT_PROGRAM: &str = "RustClient.exe";
/// Folder of the Unity bundles that clients before December 2026 use.
const BUNDLES_FOLDER: &str = "Bundles";
/// Folders between a Steam library and its games.
const LIBRARY_GAMES: &str = "steamapps/common";
/// Largest library list that is read.
const MAX_VDF_BYTES: u64 = 1024 * 1024;

/// What the asset files of a client are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientAssets {
    /// The asset store that this tool reads.
    Store,
    /// Unity bundles of an older client, which this tool cannot read.
    Bundles,
    /// No asset files.
    Missing,
}

/// A folder with a Rust client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustFolder {
    /// The client's own folder.
    pub root: PathBuf,
    /// Folder with recorded demos.
    pub demos: Option<PathBuf>,
    /// Folder with the maps of visited servers.
    pub maps: Option<PathBuf>,
    /// Kind of the asset files.
    pub assets: ClientAssets,
}

/// Why a folder was not accepted as a Rust folder.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RustFolderError {
    /// The folder does not exist or cannot be read.
    #[error("The folder {0} cannot be opened")]
    Unreadable(PathBuf),
    /// No client in the folder, around it, or below it.
    #[error(
        "No Rust client in {0}. Choose the folder that holds {CLIENT_PROGRAM}, for example \
         steamapps\\common\\Rust"
    )]
    NoClient(PathBuf),
    /// More than one client below the folder.
    #[error("There is more than one Rust client in this folder: {}. Choose one of them", list(.0))]
    Several(Vec<PathBuf>),
}

fn list(paths: &[PathBuf]) -> String {
    let texts: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    texts.join(", ")
}

/// Look at a folder that a person chose.
///
/// The folder may also lie inside the client's folder, or be the Steam library
/// or games folder around exactly one client.
pub fn inspect_rust_folder(folder: &Path) -> Result<RustFolder, RustFolderError> {
    if !folder.is_dir() {
        return Err(RustFolderError::Unreadable(folder.to_path_buf()));
    }
    if let Some(root) = folder.ancestors().find(|path| is_client(path)) {
        return Ok(describe(root));
    }
    let mut below: Vec<PathBuf> = Vec::new();
    for parent in [
        folder.to_path_buf(),
        folder.join("common"),
        folder.join(LIBRARY_GAMES),
    ] {
        let children = std::fs::read_dir(parent).into_iter().flatten().flatten();
        below.extend(children.map(|entry| entry.path()).filter(|p| is_client(p)));
    }
    below.sort_unstable();
    match below.as_slice() {
        [] => Err(RustFolderError::NoClient(folder.to_path_buf())),
        [root] => Ok(describe(root)),
        _ => Err(RustFolderError::Several(below)),
    }
}

/// Clients that Steam has installed, those with readable assets first.
///
/// The search runs once per process.
#[must_use]
pub fn installed_clients() -> &'static [RustFolder] {
    static CLIENTS: OnceLock<Vec<RustFolder>> = OnceLock::new();
    CLIENTS.get_or_init(|| {
        let folders = game_folders(&steam_roots());
        let mut clients: Vec<RustFolder> = folders
            .iter()
            .filter(|folder| is_client(folder))
            .map(|folder| describe(folder))
            .collect();
        clients.sort_by_key(|client| client.assets != ClientAssets::Store);
        clients
    })
}

/// Existing map folders of all installed clients.
///
/// The search runs once per process.
pub(crate) fn game_map_folders() -> &'static [PathBuf] {
    static FOLDERS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    FOLDERS.get_or_init(|| map_folders(&steam_roots()))
}

fn has_store(root: &Path) -> bool {
    root.join(CONTENT_FOLDER).join(INDEX_FILE).is_file()
}

fn is_client(folder: &Path) -> bool {
    folder.join(CLIENT_PROGRAM).is_file() || has_store(folder)
}

/// True for the maps folder of a client, wherever the client is.
pub(crate) fn is_client_maps(folder: &Path) -> bool {
    folder
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("maps"))
        && folder.parent().is_some_and(is_client)
}

fn describe(root: &Path) -> RustFolder {
    // Rebuild from components for uniform separators.
    let root: PathBuf = root.components().collect();
    let root = root.as_path();
    let assets = if has_store(root) {
        ClientAssets::Store
    } else if root.join(BUNDLES_FOLDER).is_dir() {
        ClientAssets::Bundles
    } else {
        ClientAssets::Missing
    };
    RustFolder {
        demos: child_folder(root, "demos"),
        maps: child_folder(root, "maps"),
        assets,
        root: root.to_path_buf(),
    }
}

/// A folder by its name in any spelling: clients write both `Demos` and `demos`.
fn child_folder(root: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(root)
        .ok()?
        .flatten()
        .find(|entry| entry.file_name().eq_ignore_ascii_case(name))
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
}

/// Existing game folders below the given Steam folders.
fn game_folders(steam_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for root in steam_roots {
        let mut libraries = vec![root.clone()];
        libraries.extend(library_folders(root));
        for library in libraries {
            for game in GAME_FOLDERS {
                let folder = library.join(LIBRARY_GAMES).join(game);
                // Canonical paths drop a library that is listed twice.
                let Ok(real) = folder.canonicalize() else {
                    continue;
                };
                if real.is_dir()
                    && !found
                        .iter()
                        .any(|known| known.canonicalize().is_ok_and(|known| known == real))
                {
                    // Rebuild from components for uniform separators.
                    found.push(folder.components().collect());
                }
            }
        }
    }
    found
}

/// Existing game map folders below the given Steam folders.
fn map_folders(steam_roots: &[PathBuf]) -> Vec<PathBuf> {
    game_folders(steam_roots)
        .into_iter()
        .map(|game| game.join("maps"))
        .filter(|maps| maps.is_dir())
        .collect()
}

/// Library paths in the library list of one Steam folder.
fn library_folders(steam_root: &Path) -> Vec<PathBuf> {
    let list = steam_root.join("steamapps/libraryfolders.vdf");
    let small = std::fs::metadata(&list).is_ok_and(|data| data.len() <= MAX_VDF_BYTES);
    if !small {
        return Vec::new();
    }
    std::fs::read(&list)
        .map_or_default(|text| parse_library_folders(&String::from_utf8_lossy(&text)))
}

/// Values of every `"path"` key in a library list.
fn parse_library_folders(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|line| {
            let value = line.trim().strip_prefix("\"path\"")?.trim();
            let value = value.strip_prefix('"')?.strip_suffix('"')?;
            Some(PathBuf::from(value.replace("\\\\", "\\")))
        })
        .collect()
}

/// Steam folder that the registry names.
#[cfg(windows)]
fn registry_root() -> Option<PathBuf> {
    use std::os::windows::process::CommandExt as _;
    /// Keeps a console window from flashing up.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // The full path keeps a `reg.exe` in the working directory from running.
    let system = std::env::var_os("SystemRoot")?;
    let output = std::process::Command::new(PathBuf::from(system).join("System32/reg.exe"))
        .args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"])
        .stdin(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    parse_registry_value(&String::from_utf8_lossy(&output.stdout))
}

/// Text value in `reg query` output.
#[cfg(any(windows, test))]
fn parse_registry_value(text: &str) -> Option<PathBuf> {
    text.lines()
        .find_map(|line| line.split_once("REG_SZ"))
        .map(|(_, value)| PathBuf::from(value.trim()))
}

/// Folders where Steam can be installed.
#[cfg(windows)]
fn steam_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = registry_root().into_iter().collect();
    for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
        roots.extend(std::env::var_os(variable).map(|dir| PathBuf::from(dir).join("Steam")));
    }
    roots
}

/// Folders where Steam can be installed.
#[cfg(not(windows))]
fn steam_roots() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    [
        ".steam/steam",
        ".local/share/Steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
        "Library/Application Support/Steam",
    ]
    .map(|dir| home.join(dir))
    .to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_list_paths_are_unescaped() {
        let text = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"F:\\\\Programs\\\\Steam\"\n\t\t\"label\"\t\t\"\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\SteamLibrary\"\n\t}\n}\n";
        assert_eq!(
            parse_library_folders(text),
            [
                PathBuf::from(r"F:\Programs\Steam"),
                PathBuf::from(r"C:\SteamLibrary")
            ]
        );
        assert_eq!(
            parse_library_folders("\"path\" broken"),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn registry_output_gives_the_folder() {
        let text = "\r\nHKEY_CURRENT_USER\\Software\\Valve\\Steam\r\n    SteamPath    REG_SZ    f:/programs/steam\r\n\r\n";
        assert_eq!(
            parse_registry_value(text),
            Some(PathBuf::from("f:/programs/steam"))
        );
        assert_eq!(parse_registry_value("ERROR"), None);
    }

    #[test]
    fn both_clients_are_found_in_every_library_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let steam = dir.path().join("steam");
        let library = dir.path().join("library");
        for maps in [
            steam.join("steamapps/common/Rust/maps"),
            library.join("steamapps/common/RustStaging/maps"),
        ] {
            std::fs::create_dir_all(maps).expect("folder");
        }
        let escape = |path: &Path| path.to_string_lossy().replace('\\', "\\\\");
        std::fs::write(
            steam.join("steamapps/libraryfolders.vdf"),
            format!(
                "\"path\" \"{}\"\n\"path\" \"{}\"\n",
                escape(&steam),
                escape(&library)
            ),
        )
        .expect("list");
        let found = map_folders(&[steam.clone(), steam.clone(), dir.path().join("absent")]);
        assert_eq!(
            found,
            [
                steam.join("steamapps/common/Rust/maps"),
                library.join("steamapps/common/RustStaging/maps")
            ]
            .map(|path| path.components().collect::<PathBuf>())
        );
    }

    /// A folder with the files that mark a client.
    fn client(root: &Path, files: &[&str]) {
        for file in files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(path, b"x").expect("file");
        }
    }

    #[test]
    fn a_client_is_found_from_inside_and_from_above() {
        let dir = tempfile::tempdir().expect("tempdir");
        let library = dir.path().join("library");
        let root = library.join("steamapps/common/Rust");
        client(
            &root,
            &[
                "RustClient.exe",
                "data/content/client.fpack",
                "Demos/a.dem",
                "maps/a.map",
            ],
        );
        for chosen in [
            root.clone(),
            root.join("Demos"),
            root.join("data/content"),
            root.parent().expect("common").to_path_buf(),
            library.join("steamapps"),
            library,
        ] {
            let found = inspect_rust_folder(&chosen).expect("client");
            assert_eq!(found.root, root.components().collect::<PathBuf>());
            assert_eq!(found.demos, Some(root.join("Demos")));
            assert_eq!(found.maps, Some(root.join("maps")));
            assert_eq!(found.assets, ClientAssets::Store);
        }
        assert!(is_client_maps(&root.join("maps")));
        assert!(!is_client_maps(&root.join("Demos")));
        assert!(!is_client_maps(&dir.path().join("maps")));
    }

    #[test]
    fn an_unclear_folder_is_refused_with_a_reason() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(matches!(
            inspect_rust_folder(&dir.path().join("absent")),
            Err(RustFolderError::Unreadable(_))
        ));
        assert!(matches!(
            inspect_rust_folder(dir.path()),
            Err(RustFolderError::NoClient(_))
        ));
        client(&dir.path().join("Rust"), &["RustClient.exe"]);
        client(
            &dir.path().join("RustStaging"),
            &["RustClient.exe", "Bundles/a.bundle"],
        );
        let error = inspect_rust_folder(dir.path()).expect_err("two clients");
        let text = error.to_string();
        assert!(text.contains("RustStaging"), "{text}");
        let staging = inspect_rust_folder(&dir.path().join("RustStaging")).expect("client");
        assert_eq!(staging.assets, ClientAssets::Bundles);
        assert_eq!((staging.demos, staging.maps), (None, None));
    }
}
