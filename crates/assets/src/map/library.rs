//! Index over local map folders.
//!
//! A game install easily holds a hundred maps of 60 MiB. Reading the identity
//! of one map takes some milliseconds, and the index keeps the result under
//! the path, size, and modification time of the file, so a later run reads
//! only new files. The index lives in the map cache folder. Map folders are
//! never written to.

use std::collections::{BTreeMap, HashSet};
use std::fs::Metadata;
use std::path::{Path, PathBuf};

use demo_parser_core::demo::Header;
use demo_parser_core::fsutil::write_atomic;
use demo_parser_core::limits::MAX_MAP_BYTES;
use demo_parser_core::terrain::{MapError, MapIdentity, read_map_identity};
use serde::{Deserialize, Serialize};

use super::{MapProof, MapSettings, MapSource, ResolvedMap, mtime_nanos};
use crate::install;

/// Index file in the map cache folder.
const INDEX_FILE: &str = "map-index.json";
/// Format version of the index file. Raise it when the identity rule changes.
const INDEX_VERSION: u32 = 1;
/// Largest index file that is read.
const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;
/// Most map files that one folder adds.
const MAX_FOLDER_FILES: usize = 10_000;

/// What is known about one map file.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    size: u64,
    mtime: u64,
    /// World size, checksum, and object count, or `None` for a file that is
    /// not a readable map.
    identity: Option<(u32, String, usize)>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IndexFile {
    version: u32,
    files: BTreeMap<String, Entry>,
}

/// One map file in a searched folder.
#[derive(Debug, Clone)]
struct Listed {
    path: PathBuf,
    size: u64,
    mtime: u64,
    source: MapSource,
}

/// Map folders of one run with their index.
///
/// The folders are listed once, so one library answers for many demos.
#[derive(Debug)]
pub struct MapLibrary {
    index_path: Option<PathBuf>,
    index: IndexFile,
    changed: bool,
    files: Vec<Listed>,
    folders: usize,
}

/// Size and modification time that an index entry must match.
fn stamp(metadata: &Metadata) -> (u64, u64) {
    let mtime = mtime_nanos(metadata).and_then(|nanos| u64::try_from(nanos).ok());
    (metadata.len(), mtime.unwrap_or(0))
}

pub(super) fn is_map_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("map"))
}

/// Map files of one folder, without its subfolders.
fn list_folder(folder: &Path, source: MapSource) -> Option<Vec<Listed>> {
    let mut files: Vec<Listed> = std::fs::read_dir(folder)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| is_map_file(&entry.path()))
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            let (size, mtime) = stamp(&metadata);
            (metadata.is_file() && size <= MAX_MAP_BYTES).then(|| Listed {
                path: entry.path(),
                size,
                mtime,
                source,
            })
        })
        .take(MAX_FOLDER_FILES)
        .collect();
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Some(files)
}

/// The game appends `_` and a number to the file name of a downloaded map.
fn without_game_suffix(stem: &str) -> &str {
    match stem.rsplit_once('_') {
        Some((name, digits))
            if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            name
        }
        _ => stem,
    }
}

/// How a map file name relates to the map that a demo header names.
enum NameRule {
    /// File stem from the map URL.
    Url(String),
    /// Start of the name that the game gives a generated map, which holds the
    /// world size and seed.
    Generated(String),
}

impl NameRule {
    fn for_header(header: &Header) -> Option<Self> {
        if let Some(url) = header.level_url.as_deref().filter(|url| !url.is_empty()) {
            let path = url.split(['?', '#']).next().unwrap_or(url);
            let stem = Path::new(path.rsplit('/').next()?)
                .file_stem()?
                .to_str()?
                .to_lowercase();
            return (!stem.is_empty()).then_some(Self::Url(stem));
        }
        let level = header.level.as_deref()?.replace(' ', "").to_lowercase();
        let (size, seed) = (header.level_size?, header.level_seed?);
        (!level.is_empty()).then(|| Self::Generated(format!("{level}.{size}.{seed}.")))
    }

    fn matches(&self, path: &Path) -> bool {
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            return false;
        };
        let stem = stem.to_lowercase();
        match self {
            Self::Url(name) => stem == *name || without_game_suffix(&stem) == name,
            Self::Generated(start) => stem.starts_with(start.as_str()),
        }
    }
}

impl MapLibrary {
    /// List the folders of `settings` and load the index.
    ///
    /// A missing folder and a damaged index are not failures: the folder adds
    /// no maps, and the index is built again.
    #[must_use]
    pub fn open(settings: &MapSettings) -> Self {
        let games: &[PathBuf] = if settings.detect_installs {
            install::game_map_folders()
        } else {
            &[]
        };
        // The folder next to a demo can be the one of an install.
        let is_game = |dir: &Path| {
            dir.canonicalize().is_ok_and(|dir| {
                games
                    .iter()
                    .any(|game| game.canonicalize().is_ok_and(|it| it == dir))
            })
        };
        let folders = settings
            .maps_dirs
            .iter()
            .filter(|dir| !is_game(dir))
            .map(|dir| {
                // A client that Steam does not know can be named by its folder.
                let source = if install::is_client_maps(dir) {
                    MapSource::GameInstall
                } else {
                    MapSource::Folder
                };
                (dir.as_path(), source)
            })
            .chain(
                settings
                    .demo_maps_dir
                    .iter()
                    .filter(|dir| !is_game(dir))
                    .map(|dir| (dir.as_path(), MapSource::DemoFolder)),
            )
            .chain(
                games
                    .iter()
                    .map(|dir| (dir.as_path(), MapSource::GameInstall)),
            );
        let index_path = settings.cache_dir.as_ref().map(|dir| dir.join(INDEX_FILE));
        let index = index_path.as_deref().and_then(read_index);
        let mut library = Self {
            index_path,
            index: index.unwrap_or_else(|| IndexFile {
                version: INDEX_VERSION,
                files: BTreeMap::new(),
            }),
            changed: false,
            files: Vec::new(),
            folders: 0,
        };
        let mut seen = HashSet::new();
        for (folder, source) in folders {
            let Some(files) = list_folder(folder, source) else {
                continue;
            };
            library.folders += 1;
            library.forget_removed(folder, &files);
            library.files.extend(
                files
                    .into_iter()
                    .filter(|file| seen.insert(file.path.clone())),
            );
        }
        library
    }

    /// Drop index entries for files that left a listed folder.
    fn forget_removed(&mut self, folder: &Path, files: &[Listed]) {
        let present: HashSet<_> = files.iter().map(|file| index_key(&file.path)).collect();
        let before = self.index.files.len();
        self.index
            .files
            .retain(|path, _| Path::new(path).parent() != Some(folder) || present.contains(path));
        self.changed |= before != self.index.files.len();
    }

    /// Number of folders that were listed.
    pub(super) fn folder_count(&self) -> usize {
        self.folders
    }

    /// Identity from the index, if the file did not change.
    fn known(&self, file: &Listed) -> Option<&Entry> {
        self.index
            .files
            .get(&index_key(&file.path))
            .filter(|entry| (entry.size, entry.mtime) == (file.size, file.mtime))
    }

    /// Identity from the index or, for a new file, from the file.
    fn identify(&mut self, file: &Listed) -> Option<MapIdentity> {
        if self.known(file).is_none() {
            let identity = match read_map_identity(&file.path) {
                Ok(identity) => Some(identity),
                // A locked or unplugged file can be readable next time.
                Err(MapError::Io(_)) => return None,
                Err(_) => None,
            };
            self.index.files.insert(
                index_key(&file.path),
                Entry {
                    size: file.size,
                    mtime: file.mtime,
                    identity: identity
                        .map(|found| (found.world_size, found.checksum, found.placements)),
                },
            );
            self.changed = true;
        }
        let (world_size, checksum, placements) = self.known(file)?.identity.clone()?;
        Some(MapIdentity {
            world_size,
            checksum,
            placements,
        })
    }

    /// Identity of any map file, through the index.
    pub(super) fn identify_path(&mut self, path: &Path) -> Option<MapIdentity> {
        let (size, mtime) = stamp(&std::fs::metadata(path).ok()?);
        self.identify(&Listed {
            path: path.to_path_buf(),
            size,
            mtime,
            source: MapSource::Cache,
        })
    }

    /// Find the map of a demo in the folders.
    ///
    /// A header with a checksum accepts only a file with that checksum. Files
    /// that the index knows are compared first, then files with a fitting
    /// name, then all others. A generated map has no URL, and its header
    /// checksum was never checked against a file, so there the name with the
    /// world size and seed also decides.
    pub(super) fn find(&mut self, header: &Header) -> Option<ResolvedMap> {
        let rule = NameRule::for_header(header);
        let named = |file: &Listed| rule.as_ref().is_some_and(|rule| rule.matches(&file.path));
        let fits = |identity: &MapIdentity| {
            header
                .level_size
                .is_none_or(|size| size == identity.world_size)
        };
        let files = std::mem::take(&mut self.files);
        let mut found = None;
        if let Some(checksum) = header.checksum.as_deref().filter(|text| !text.is_empty()) {
            let (known, new): (Vec<&Listed>, Vec<&Listed>) =
                files.iter().partition(|file| self.known(file).is_some());
            let (likely, rest): (Vec<&Listed>, Vec<&Listed>) =
                new.into_iter().partition(|file| named(file));
            found = known.into_iter().chain(likely).chain(rest).find(|file| {
                self.identify(file)
                    .is_some_and(|identity| fits(&identity) && identity.matches_checksum(checksum))
            });
        }
        let proven = found.is_some();
        if !proven && (header.checksum.is_none() || matches!(rule, Some(NameRule::Generated(_)))) {
            found = files
                .iter()
                .find(|file| named(file) && self.identify(file).is_some_and(|it| fits(&it)));
        }
        let found = found.map(|file| ResolvedMap {
            path: file.path.clone(),
            source: file.source,
            proof: if proven {
                MapProof::Checksum
            } else {
                MapProof::Name
            },
        });
        self.files = files;
        self.save();
        found
    }

    /// Store the index. A failed write only costs time in the next run.
    pub(super) fn save(&mut self) {
        let Some(path) = self.index_path.as_deref().filter(|_| self.changed) else {
            return;
        };
        if let Ok(text) = serde_json::to_vec(&self.index)
            && write_atomic(path, &text).is_ok()
        {
            self.changed = false;
        }
    }
}

fn index_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn read_index(path: &Path) -> Option<IndexFile> {
    if std::fs::metadata(path).ok()?.len() > MAX_INDEX_BYTES {
        return None;
    }
    serde_json::from_slice::<IndexFile>(&std::fs::read(path).ok()?)
        .ok()
        .filter(|index| index.version == INDEX_VERSION)
}
