//! Pack files (`.rustpack`): one demo as a fast replay, as the recorded file,
//! or both.
//!
//! The view section holds what a finished [`LiveReplay`] holds, so the viewer
//! plays it without a decode. The original section holds the recorded `.dem`
//! without a loss, so [`PackFile::restore`] gives back the same bytes, name,
//! and modification time. A reader of one section never reads the other.
//! `docs/rustpack-format.md` describes the layout.

mod container;
mod original;
mod streams;

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(crate) use self::container::{Block, Codec, Container};
use self::container::{BlockReader, PackFault};
use self::original::OriginalIndex;
use super::export::{LiveReplay, LiveTerrain, VIEW_VERSION, ViewIndex};
use super::{ArchiveError, PipelineError, ReplayError};
use crate::contract::{Event, PlayerCatalogEntry};
use crate::demo::{DemoScanner, Header, read_demo_bytes};
use crate::fsutil::{persist_new, persist_temporary, same_file, temporary_file_in};

/// What a pack file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackContents {
    /// The replay and the recorded demo.
    Full,
    /// The replay only. The demo cannot be restored.
    Replay,
    /// The recorded demo only. The viewer cannot play the file.
    Original,
}

/// Result of [`pack_demo`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackSummary {
    /// Size of the demo.
    pub demo_bytes: u64,
    /// Size of the pack file.
    pub pack_bytes: u64,
    /// Recording duration in milliseconds, when the file has a replay.
    pub duration_ms: Option<u64>,
    /// Timeline events of the replay.
    pub events: u64,
    /// Reason why the file holds the recorded demo only, although a replay was
    /// requested.
    pub no_replay: Option<String>,
}

/// The recorded demo of a pack file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedDemo {
    /// File name without a folder, safe to use in any folder.
    pub name: String,
    /// Modification time of the recorded file.
    pub modified: Option<SystemTime>,
    /// Size of the recorded file.
    pub bytes: u64,
    /// Bytes that it takes in the pack file.
    pub stored_bytes: u64,
    /// SHA-256 as lower-case hexadecimal text.
    pub sha256: String,
}

/// Result of [`PackFile::restore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restored {
    /// The demo was written.
    Written,
    /// The same demo was already there. Nothing was changed.
    Unchanged,
}

/// Facts about the file that was converted, to find it again.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    bytes: u64,
    /// Modification time in nanoseconds since the Unix epoch.
    modified_ns: Option<u64>,
}

/// Index at the end of a pack file.
#[derive(Debug, Serialize, Deserialize)]
struct Index {
    source: Source,
    view: Option<ViewIndex>,
    original: Option<OriginalIndex>,
}

/// Modification time of a file in nanoseconds since the Unix epoch.
fn modified_ns(path: &Path) -> Option<u64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    u64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_nanos()).ok()
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned())
}

/// Folder of a file that is about to be written.
fn folder_of(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// Add the path to a read failure.
fn at_path(path: &Path) -> impl Fn(PackFault) -> ReplayError {
    move |fault| match fault {
        PackFault::Rule(rule) => rule.at(path.display().to_string()).into(),
        PackFault::Io(source) => ReplayError::io(path, source),
    }
}

/// A demo that is about to be converted, with the facts that a restore needs.
struct Recorded {
    bytes: Vec<u8>,
    name: String,
    source: Source,
}

impl Recorded {
    /// Read a `.dem` file, or the recorded demo of a pack file.
    fn read(path: &Path) -> Result<Self, ReplayError> {
        if !is_pack(path) {
            let modified_ns = modified_ns(path);
            let bytes = read_demo_bytes(path)?;
            return Ok(Self {
                source: Source {
                    bytes: bytes.len() as u64,
                    modified_ns,
                },
                bytes,
                name: file_name(path),
            });
        }
        let pack = PackFile::open(path)?;
        let bytes = pack.read_demo()?;
        let original = pack.index.original.as_ref();
        Ok(Self {
            bytes,
            name: original.map_or_else(String::new, |demo| demo.name.clone()),
            source: pack.index.source,
        })
    }
}

/// Convert one demo into a pack file.
///
/// `demo` can also be a pack file that holds its recorded demo, and `output` may
/// then be the same file. This gives an old file the replay of this program
/// version.
///
/// Reads the demo once and works on both sections at the same time. The result
/// is written to a temporary file, read back completely, and renamed to
/// `output` only when every part of it is right. The demo is never changed.
///
/// `terrain_loader` finds the map from the header and the demo bytes. A demo without a map still
/// converts. `progress` gets the finished share, between 0 and 1.
///
/// A broken demo gives a file with [`PackContents::Original`] when the original
/// was requested, and an error otherwise.
///
/// # Errors
///
/// Returns [`ReplayError`] when `demo` and `output` name the same file, or when
/// the demo cannot be read or the result cannot be written.
pub fn pack_demo<F>(
    demo: &Path,
    output: &Path,
    contents: PackContents,
    terrain_loader: F,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<PackSummary, ReplayError>
where
    F: FnOnce(&Header, &[u8]) -> LiveTerrain + Send,
{
    if same_file(demo, output) && !is_pack(demo) {
        return Err(ReplayError::io(
            output,
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "demo and output name the same file",
            ),
        ));
    }
    let Recorded {
        bytes,
        name,
        source,
    } = Recorded::read(demo)?;
    let bytes = Arc::new(bytes);
    let demo_bytes = bytes.len() as u64;
    let failed = |source| ReplayError::io(output, source);
    std::fs::create_dir_all(folder_of(output)).map_err(failed)?;
    let temporary = temporary_file_in(folder_of(output)).map_err(failed)?;
    let container =
        Container::new(temporary.as_file().try_clone().map_err(failed)?).map_err(failed)?;

    let steps = Steps::new(contents, demo_bytes, progress);
    let (view, original) = std::thread::scope(|scope| {
        let original = scope.spawn(|| {
            let done = |bytes| steps.original(bytes);
            (contents != PackContents::Replay)
                .then(|| original::write(&bytes, name, &container, &done))
                .transpose()
        });
        let view = match contents {
            PackContents::Original => Ok(Err(String::new())),
            _ => convert_view(&bytes, terrain_loader, &container, &steps),
        };
        let original = original
            .join()
            .map_err(|_| PipelineError::StagePanicked { stage: "original" })?
            .map_err(failed)?;
        Ok::<_, ReplayError>((view?, original))
    })?;
    drop(bytes);
    let (view, reason) = match view {
        Ok(view) => (Some(view), None),
        Err(reason) if original.is_some() => (None, Some(reason)),
        Err(reason) => {
            return Err(ArchiveError::new("demo", "cannot be converted")
                .at(demo.display().to_string())
                .detail(reason)
                .into());
        }
    };
    let index = Index {
        source,
        view,
        original,
    };
    let pack_bytes = container.finish(&index).map_err(failed)?;
    let written = PackFile::from_file(temporary.reopen().map_err(failed)?, output)?;
    written.verify()?;
    drop(written);
    persist_temporary(temporary, output).map_err(failed)?;
    progress(1.0);
    Ok(PackSummary {
        demo_bytes,
        pack_bytes,
        duration_ms: index.view.as_ref().map(|view| view.duration_ms),
        events: index.view.as_ref().map_or(0, |view| view.records),
        no_replay: reason.filter(|_| contents == PackContents::Full),
    })
}

/// Decode the demo and write its view section, or return why it is broken.
fn convert_view<F>(
    bytes: &Arc<Vec<u8>>,
    terrain_loader: F,
    container: &Container,
    steps: &Steps<'_>,
) -> Result<Result<ViewIndex, String>, ReplayError>
where
    F: FnOnce(&Header, &[u8]) -> LiveTerrain + Send,
{
    let header = match DemoScanner::new(bytes) {
        Ok(scanner) => scanner.header().clone(),
        Err(error) => return Ok(Err(error.to_string())),
    };
    // The session threads outlive this call when it fails, so the loader runs
    // here and only sends its result to them.
    let (map_sender, map) = mpsc::sync_channel::<LiveTerrain>(1);
    std::thread::scope(|scope| {
        let header = &header;
        scope.spawn(move || {
            // A session that has stopped needs no map.
            let _ = map_sender.send(terrain_loader(header, bytes));
        });
        let session = LiveReplay::start_shared(Arc::clone(bytes), move |_, _| {
            map.recv()
                .unwrap_or_else(|_| Err("the map loader stopped".to_owned()))
        })?;
        session.write_view(header.duration_ms, container, &|share| steps.view(share))
    })
}

/// Joins the progress of the two sections.
struct Steps<'a> {
    report: &'a (dyn Fn(f64) + Sync),
    /// Share of the work that each section takes.
    weights: [f64; 2],
    demo_bytes: u64,
    /// Finished thousandths of each section.
    done: [AtomicU64; 2],
}

impl<'a> Steps<'a> {
    /// Share of the work before the result is read back.
    const WRITING: f64 = 0.9;

    fn new(contents: PackContents, demo_bytes: u64, report: &'a (dyn Fn(f64) + Sync)) -> Self {
        Self {
            report,
            weights: match contents {
                PackContents::Full => [0.5, 0.5],
                PackContents::Replay => [1.0, 0.0],
                PackContents::Original => [0.0, 1.0],
            },
            demo_bytes,
            done: Default::default(),
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the share lies between 0 and 1"
    )]
    fn view(&self, share: f64) {
        self.advance(0, (share * 1000.0) as u64);
    }

    fn original(&self, bytes: u64) {
        self.advance(1, bytes.saturating_mul(1000) / self.demo_bytes.max(1));
    }

    #[expect(clippy::cast_precision_loss, reason = "at most one thousand")]
    fn advance(&self, section: usize, thousandths: u64) {
        self.done[section].store(thousandths, Ordering::Relaxed);
        let share: f64 = std::iter::zip(&self.done, self.weights)
            .map(|(done, weight)| done.load(Ordering::Relaxed) as f64 / 1000.0 * weight)
            .sum();
        (self.report)(share * Self::WRITING);
    }
}

/// True when `path` has the extension of a pack file.
#[must_use]
pub fn is_pack(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("rustpack"))
}

/// An open pack file.
pub struct PackFile {
    path: PathBuf,
    blocks: BlockReader,
    index: Index,
    bytes: u64,
}

impl std::fmt::Debug for PackFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PackFile")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl PackFile {
    /// Open a pack file and read its index.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] when the file cannot be read, is incomplete, or
    /// needs a newer version of this program.
    pub fn open(path: &Path) -> Result<Self, ReplayError> {
        let file = File::open(path).map_err(|source| ReplayError::io(path, source))?;
        Self::from_file(file, path)
    }

    fn from_file(file: File, path: &Path) -> Result<Self, ReplayError> {
        let bytes = file
            .metadata()
            .map_err(|source| ReplayError::io(path, source))?
            .len();
        let (blocks, index) = BlockReader::open::<Index>(file).map_err(at_path(path))?;
        Ok(Self {
            path: path.to_path_buf(),
            blocks,
            index,
            bytes,
        })
    }

    /// Size of the pack file.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Duration of the replay in milliseconds, when the file has one.
    #[must_use]
    pub fn duration_ms(&self) -> Option<u64> {
        self.index.view.as_ref().map(|view| view.duration_ms)
    }

    /// True when the file has a replay that this program version can play.
    #[must_use]
    pub fn is_playable(&self) -> bool {
        self.index
            .view
            .as_ref()
            .is_some_and(|view| view.version == VIEW_VERSION)
    }

    /// Timeline events of the replay.
    #[must_use]
    pub fn events(&self) -> u64 {
        self.index.view.as_ref().map_or(0, |view| view.records)
    }

    /// The recorded demo, when the file has it.
    #[must_use]
    pub fn demo(&self) -> Option<PackedDemo> {
        let demo = self.index.original.as_ref()?;
        Some(PackedDemo {
            name: safe_name(&demo.name, &self.path),
            modified: self
                .index
                .source
                .modified_ns
                .and_then(|ns| UNIX_EPOCH.checked_add(Duration::from_nanos(ns))),
            bytes: demo.bytes,
            stored_bytes: demo.stored_bytes(),
            sha256: demo.sha256.clone(),
        })
    }

    /// True when the file was made from `demo`, judged by size and modification
    /// time.
    #[must_use]
    pub fn is_from(&self, demo: &Path) -> bool {
        let Source { bytes, modified_ns } = self.index.source;
        let size = std::fs::metadata(demo).map(|metadata| metadata.len());
        size.is_ok_and(|size| size == bytes)
            && modified_ns.is_some()
            && modified_ns == self::modified_ns(demo)
    }

    /// Read every block and check it, and compare the demo with its checksum.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] for the first damaged part.
    pub fn verify(&self) -> Result<(), ReplayError> {
        if let Some(view) = &self.index.view {
            let parts: Vec<Block> = [view.updates, view.versions]
                .into_iter()
                .chain(view.states.iter().copied())
                .chain(view.events.iter().copied())
                .chain(view.terrain.into_iter().flatten())
                .collect();
            parts
                .into_par_iter()
                .try_for_each(|part| self.blocks.block(Codec::Gzip, part).map(drop))
                .map_err(at_path(&self.path))?;
        }
        if let Some(original) = &self.index.original {
            original
                .read(&self.blocks, |_| Ok(()))
                .map_err(at_path(&self.path))?;
        }
        Ok(())
    }

    /// Decode the recorded demo into memory and check it.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] when the pack has no demo or is damaged.
    pub fn read_demo(&self) -> Result<Vec<u8>, ReplayError> {
        let original = self.original()?;
        // The size comes from the file, so the memory grows with the real data.
        let mut bytes = Vec::new();
        original
            .read(&self.blocks, |part| {
                bytes.extend_from_slice(part);
                Ok(())
            })
            .map_err(at_path(&self.path))?;
        Ok(bytes)
    }

    fn original(&self) -> Result<&OriginalIndex, ReplayError> {
        self.index
            .original
            .as_ref()
            .ok_or_else(|| self.fault("holds no recorded demo, so there is nothing to restore"))
    }

    /// Write the recorded demo to `target`, with its modification time.
    ///
    /// The file gets its name only after its checksum matched. An existing file
    /// is never replaced.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] when the pack has no demo or is damaged, when
    /// `target` cannot be written, or when it is a different file.
    pub fn restore(&self, target: &Path) -> Result<Restored, ReplayError> {
        let failed = |source| ReplayError::io(target, source);
        let original = self.original()?;
        let occupied = || {
            ReplayError::from(
                ArchiveError::new("demo", "a different file with this name already exists")
                    .at(target.display().to_string()),
            )
        };
        if target.try_exists().map_err(failed)? {
            return if holds(target, original).map_err(failed)? {
                Ok(Restored::Unchanged)
            } else {
                Err(occupied())
            };
        }
        std::fs::create_dir_all(folder_of(target)).map_err(failed)?;
        let mut temporary = temporary_file_in(folder_of(target)).map_err(failed)?;
        original
            .read(&self.blocks, |part| temporary.write_all(part))
            .map_err(at_path(&self.path))?;
        let file = temporary.as_file();
        if let Some(modified) = self.demo().and_then(|demo| demo.modified) {
            file.set_modified(modified).map_err(failed)?;
        }
        file.sync_all().map_err(failed)?;
        // Another program can have made a file with this name since.
        persist_new(temporary, target).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                occupied()
            } else {
                failed(error)
            }
        })?;
        Ok(Restored::Written)
    }

    /// Chat events of the replay, in order.
    pub(crate) fn chat(&self) -> Result<Vec<Event>, ReplayError> {
        #[derive(Deserialize)]
        struct ChatLine {
            chat: Vec<Event>,
        }
        let lines: Vec<ChatLine> = self.updates("events")?;
        Ok(lines.into_iter().flat_map(|line| line.chat).collect())
    }

    /// Players of the replay.
    pub(crate) fn players(&self) -> Result<Vec<PlayerCatalogEntry>, ReplayError> {
        #[derive(Deserialize)]
        struct PlayersLine {
            players: Vec<PlayerCatalogEntry>,
        }
        let mut lines: Vec<PlayersLine> = self.updates("players")?;
        Ok(lines.pop().map_or_else(Vec::new, |line| line.players))
    }

    /// Manifest of the replay as JSON, with the final coverage.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] when the file has no replay or is damaged.
    pub fn manifest(&self) -> Result<serde_json::Value, ReplayError> {
        let mut open: Vec<serde_json::Value> = self.updates("open")?;
        let mut done: Vec<serde_json::Value> = self.updates("done")?;
        let (Some(mut open), Some(mut done)) = (open.pop(), done.pop()) else {
            return Err(self.fault("has no complete replay"));
        };
        let mut manifest = open["manifest"].take();
        manifest["coverage"] = done["coverage"].take();
        Ok(manifest)
    }

    /// Update lines of one type.
    fn updates<T: serde::de::DeserializeOwned>(&self, kind: &str) -> Result<Vec<T>, ReplayError> {
        let Some(view) = &self.index.view else {
            return Err(self.fault("holds the recorded demo only; restore the demo to read it"));
        };
        if view.version != VIEW_VERSION {
            return Err(self.fault("needs a newer Rust Demo Preview"));
        }
        let bytes = self
            .blocks
            .block(Codec::Gzip, view.updates)
            .map_err(at_path(&self.path))?;
        let start = format!(r#"{{"type":"{kind}""#);
        bytes
            .split(|byte| *byte == b'\n')
            .filter(|line| line.starts_with(start.as_bytes()))
            .map(|line| {
                serde_json::from_slice(line).map_err(|error| {
                    ArchiveError::new("pack file", "the replay is malformed")
                        .at(self.path.display().to_string())
                        .detail(error)
                        .into()
                })
            })
            .collect()
    }

    fn fault(&self, rule: &'static str) -> ReplayError {
        ArchiveError::new("pack file", rule)
            .at(self.path.display().to_string())
            .into()
    }
}

/// True when `path` holds exactly the recorded demo.
fn holds(path: &Path, original: &OriginalIndex) -> std::io::Result<bool> {
    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() != original.bytes {
        return Ok(false);
    }
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(original::hash_text(hash) == original.sha256),
            count => hash.update(&buffer[..count]),
        }
    }
}

/// File name for the recorded demo that stays inside the chosen folder.
///
/// The stored name comes from the file, so it is used only when it is a plain
/// `.dem` name that every system accepts. Otherwise the pack file gives the
/// name.
fn safe_name(stored: &str, pack: &Path) -> String {
    if is_plain_demo_name(stored) {
        return stored.to_owned();
    }
    let stem = pack.file_stem().unwrap_or_default().to_string_lossy();
    let name = format!("{stem}.dem");
    if is_plain_demo_name(&name) {
        name
    } else {
        "restored.dem".to_owned()
    }
}

fn is_plain_demo_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    // Windows opens a device for these names, with any extension.
    let device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
        .iter()
        .any(|device| stem.eq_ignore_ascii_case(device))
        || (stem.chars().count() == 4
            && ["COM", "LPT"].iter().any(|port| {
                stem.get(..3)
                    .is_some_and(|start| start.eq_ignore_ascii_case(port))
            }));
    name.len() <= 240
        && !stem.is_empty()
        && !device
        && !name
            .chars()
            .any(|letter| letter.is_control() || r#"/\:*?"<>|"#.contains(letter))
        && Path::new(name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("dem"))
}

#[cfg(test)]
#[path = "pack/tests.rs"]
mod tests;
