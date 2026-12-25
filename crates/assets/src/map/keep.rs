//! Copies of used maps in the map cache.
//!
//! The game can clean up its map folder, and the download links of old maps
//! stop working. [`keep_copy`] puts the exact map of a demo into the map cache,
//! under the name that a download would get, so the next lookup finds it there.
//! It only reads the source, and it writes a real copy, never a link.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use demo_parser_core::demo::Header;
use demo_parser_core::fsutil::{persist_temporary, same_file, temporary_file_in};
use demo_parser_core::terrain::{MapError, read_map_identity};

use super::{
    MapFetchError, MapProof, MapSettings, MapSource, ResolvedMap, cache_path, cached_map_is_valid,
    copy_map_body, sidecar_path, write_sidecar,
};

/// File in the map cache that is locked during a copy.
const LOCK_FILE: &str = "map-copy.lock";

/// Reader that uses the disk at most half of the time, and stops on request.
struct Paced<'a, R> {
    inner: R,
    stop: &'a AtomicBool,
    /// Start of the work on the block that was read last.
    last: Option<Instant>,
}

impl<R: Read> Read for Paced<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if let Some(last) = self.last {
            std::thread::sleep(last.elapsed());
        }
        if self.stop.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("the copy was stopped"));
        }
        self.last = Some(Instant::now());
        self.inner.read(buffer)
    }
}

/// SHA-256 digest and byte count of a copy from `source` to `target`.
fn copy(
    source: &Path,
    target: &mut impl Write,
    stop: &AtomicBool,
) -> Result<(u64, String), MapFetchError> {
    let file = File::open(source).map_err(MapError::from)?;
    let claimed = file.metadata().map_err(MapError::from)?.len();
    let mut reader = Paced {
        inner: file,
        stop,
        last: None,
    };
    copy_map_body(&mut reader, target, Some(claimed))
}

/// True when the cache holds an intact file with the objects of the demo.
fn is_kept(target: &Path, checksum: &str) -> bool {
    target.is_file()
        && cached_map_is_valid(target).unwrap_or(false)
        && read_map_identity(target).is_ok_and(|identity| identity.matches_checksum(checksum))
}

/// True for a map that can disappear: one of the game, not one that the user
/// keeps in an own folder, and only when it is proven to be the right one.
#[must_use]
pub fn needs_copy(map: &ResolvedMap, settings: &MapSettings) -> bool {
    let folder = map.path.parent();
    // The folder next to the demos can be the map cache itself.
    let elsewhere = |cache: &PathBuf| {
        folder.is_some_and(|folder| !folder.exists() || !same_file(folder, cache))
    };
    settings.keep_copies
        && settings.cache_dir.as_ref().is_some_and(elsewhere)
        && map.proof == MapProof::Checksum
        && matches!(map.source, MapSource::GameInstall | MapSource::DemoFolder)
}

/// Copy the map of a demo into the map cache when it [`needs_copy`].
///
/// This can take a second or more, so run it on its own thread. The copy is
/// checked before it gets its final name. A lock lets one copy run at a time,
/// also across processes. Setting `stop` ends the copy and leaves nothing.
///
/// Returns the new file, or `None` when no copy was needed.
///
/// # Errors
///
/// Returns the reason when the copy failed. The caller can go on without it.
pub fn keep_copy(
    header: &Header,
    map: &ResolvedMap,
    settings: &MapSettings,
    stop: &AtomicBool,
) -> Result<Option<PathBuf>, MapFetchError> {
    if !needs_copy(map, settings) {
        return Ok(None);
    }
    let (Some(target), Some(folder), Some(checksum)) = (
        cache_path(header, settings),
        settings.cache_dir.as_deref(),
        header.checksum.as_deref(),
    ) else {
        return Ok(None);
    };
    std::fs::create_dir_all(folder).map_err(MapError::from)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(LOCK_FILE))
        .map_err(MapError::from)?;
    // The lock ends with the file handle.
    lock.lock().map_err(MapError::from)?;
    if is_kept(&target, checksum) {
        return Ok(None);
    }
    let mut temporary = temporary_file_in(folder).map_err(MapError::from)?;
    let (length, digest) = copy(&map.path, &mut temporary, stop)?;
    temporary.as_file().sync_all().map_err(MapError::from)?;
    let written = copy(temporary.path(), &mut std::io::sink(), stop)?;
    let identity = read_map_identity(temporary.path())?;
    if written != (length, digest.clone()) || !identity.matches_checksum(checksum) {
        return Err(MapError::Source("the copied map differs from the original").into());
    }
    // An old sidecar must never describe the new file.
    let _ = std::fs::remove_file(sidecar_path(&target));
    persist_temporary(temporary, &target).map_err(MapError::from)?;
    write_sidecar(&target, &digest, length)?;
    Ok(Some(target))
}

/// Number and total size of the maps in a map cache folder.
#[must_use]
pub fn kept_maps(folder: &Path) -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return (0, 0);
    };
    entries
        .flatten()
        .filter(|entry| super::library::is_map_file(&entry.path()))
        .filter_map(|entry| entry.metadata().ok())
        .filter(std::fs::Metadata::is_file)
        .fold((0, 0), |(count, bytes), file| {
            (count + 1, bytes + file.len())
        })
}
