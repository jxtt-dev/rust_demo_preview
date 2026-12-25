//! Filesystem helpers: the input/output guard and atomic file writes.

use std::ffi::OsStr;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

/// Create a temporary file in `dir` whose name holds the ID of this process.
///
/// The file is deleted when the value is dropped. A process that is stopped from
/// outside never drops it, so the name lets the stopping process find the
/// leftover with [`remove_temporary_files`].
///
/// # Errors
///
/// Returns the file-system error when the file cannot be created.
pub fn temporary_file_in(dir: &Path) -> std::io::Result<tempfile::NamedTempFile> {
    tempfile::Builder::new()
        .prefix(&temporary_prefix(std::process::id()))
        .suffix(TEMPORARY_SUFFIX)
        .tempfile_in(extended_path(dir, TEMPORARY_NAME_LEN))
}

/// Move a finished temporary file to `path`, replacing an existing file.
///
/// The file is deleted when the move fails. Use a file from
/// [`temporary_file_in`] and the folder of `path`, so a path beyond the 260
/// characters of the classic Windows API works too.
///
/// # Errors
///
/// Returns the file-system error of the move.
pub fn persist_temporary(file: tempfile::NamedTempFile, path: &Path) -> std::io::Result<()> {
    file.persist(extended_target(path))?;
    Ok(())
}

/// Like [`persist_temporary`], but fail with
/// [`AlreadyExists`](std::io::ErrorKind::AlreadyExists) instead of replacing a
/// file.
///
/// # Errors
///
/// Returns the file-system error of the move.
pub fn persist_new(file: tempfile::NamedTempFile, path: &Path) -> std::io::Result<()> {
    file.persist_noclobber(extended_target(path))?;
    Ok(())
}

/// `path` with its folder in the form that the rename of `tempfile` accepts.
fn extended_target(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => {
            let name_len = name.len().saturating_add(1);
            extended_path(parent, name_len).join(name)
        }
        _ => path.to_path_buf(),
    }
}

/// Room for a temporary file name and its separator.
const TEMPORARY_NAME_LEN: usize = 32;

/// Longest path, without the final NUL, that every Windows call accepts.
const CLASSIC_PATH_LEN: usize = 259;

/// `dir` in the extended `\\?\` form when a name of `name_len` would exceed the
/// classic Windows path limit, else `dir` unchanged.
///
/// The standard library extends long paths itself, but the rename in the
/// `tempfile` crate does not. `canonicalize` returns the extended form.
fn extended_path(dir: &Path, name_len: usize) -> PathBuf {
    let needs_extension = cfg!(windows)
        && std::path::absolute(dir)
            .is_ok_and(|full| full.as_os_str().len().saturating_add(name_len) > CLASSIC_PATH_LEN);
    if needs_extension && let Ok(extended) = dir.canonicalize() {
        return extended;
    }
    dir.to_path_buf()
}

/// Delete the temporary files that the stopped process `pid` left in `dir`.
///
/// `nested` also searches the folders below `dir`. A file that cannot be
/// deleted stays; the caller has no better answer than to go on.
pub fn remove_temporary_files(dir: &Path, pid: u32, nested: bool) {
    let prefix = temporary_prefix(pid);
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if nested {
                    folders.push(entry.path());
                }
                continue;
            }
            let name = entry.file_name();
            let is_leftover = name
                .to_str()
                .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(TEMPORARY_SUFFIX));
            if kind.is_file() && is_leftover {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// End of every temporary file name.
const TEMPORARY_SUFFIX: &str = ".tmp";

/// Start of the temporary file names of process `pid`.
fn temporary_prefix(pid: u32) -> String {
    format!(".rdp-{pid}-")
}

/// Write bytes atomically through a sibling temporary file.
///
/// Creates the parent directory when missing, writes and syncs the temporary
/// file, then renames it over `path`, so a reader never sees a partial file.
/// On Unix the parent directory is synced after the rename, so a crash after
/// the rename keeps the new bytes. On Windows the guarantee depends on the
/// filesystem metadata journal.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| Path::new(".").to_path_buf(), Path::to_path_buf);
    std::fs::create_dir_all(&parent)
        .map_err(|source| named_error(&parent, "create directory", &source))?;
    let mut temporary = temporary_file_in(&parent)
        .map_err(|source| named_error(&parent, "create temporary file in", &source))?;
    temporary
        .write_all(data)
        .map_err(|source| named_error(path, "write", &source))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|source| named_error(path, "sync", &source))?;
    persist_temporary(temporary, path).map_err(|source| named_error(path, "persist", &source))?;
    #[cfg(unix)]
    sync_directory(&parent)?;
    Ok(())
}

/// Add the failing path to an I/O error.
fn named_error(path: &Path, action: &str, source: &std::io::Error) -> std::io::Error {
    std::io::Error::new(
        source.kind(),
        format!("{action} {}: {source}", path.display()),
    )
}

/// Sync the directory entry after a rename, so the new name survives a crash.
#[cfg(unix)]
fn sync_directory(dir: &Path) -> std::io::Result<()> {
    std::fs::File::open(dir)
        .and_then(|dir| dir.sync_all())
        .map_err(|source| named_error(dir, "sync directory", &source))
}

/// True when `a` and `b` name the same file.
///
/// Existing paths compare by file identity, so hard links, 8.3 short names, and
/// Windows case differences count as the same file. When a path does not exist
/// yet, the canonical nearest existing parent directory and the file name are
/// compared, and on Windows the names compare without case.
#[must_use]
pub fn same_file(a: &Path, b: &Path) -> bool {
    if let Ok(same) = same_file::is_same_file(a, b) {
        return same;
    }
    let (Some((a_dir, a_name)), Some((b_dir, b_name))) = (resolved(a), resolved(b)) else {
        return false;
    };
    a_dir == b_dir && names_equal(a_name, b_name)
}

/// Canonical parent directory plus file name, or `None` without both.
fn resolved(path: &Path) -> Option<(PathBuf, &OsStr)> {
    let name = path.file_name()?;
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    Some((canonical(parent)?, name))
}

/// Canonical form of an existing directory, or of its nearest existing ancestor
/// with the missing tail re-appended. The tail keeps its text, so only the
/// existing part is case-resolved.
fn canonical(dir: &Path) -> Option<PathBuf> {
    let mut missing: Vec<&OsStr> = Vec::new();
    let mut current = dir;
    loop {
        if let Ok(canonical) = current.canonicalize() {
            let mut out = canonical;
            for part in missing.iter().rev() {
                out.push(part);
            }
            return Some(lexical(&out));
        }
        missing.push(current.file_name()?);
        current = current.parent().filter(|p| !p.as_os_str().is_empty())?;
    }
}

/// Drop `.` and resolve `..` in a path that already has canonical parts.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// File-name equality: case-insensitive on Windows, byte equality elsewhere.
fn names_equal(a: &OsStr, b: &OsStr) -> bool {
    if cfg!(windows) {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    } else {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn dir() -> tempfile::TempDir {
        tempfile::TempDir::new().expect("temp dir")
    }

    #[test]
    fn identical_and_distinct_paths() {
        let d = dir();
        let file = d.path().join("clip.dem");
        fs::write(&file, b"x").expect("write");
        assert!(same_file(&file, &file));
        fs::create_dir(d.path().join("sub")).expect("sub directory");
        assert!(same_file(
            &file,
            &d.path().join("sub").join("..").join("clip.dem")
        ));
        let other = d.path().join("other.dem");
        fs::write(&other, b"x").expect("write");
        assert!(!same_file(&file, &other));
    }

    #[test]
    fn hard_link_is_the_same_file() {
        let d = dir();
        let file = d.path().join("clip.dem");
        fs::write(&file, b"x").expect("write");
        let link = d.path().join("link.dem");
        fs::hard_link(&file, &link).expect("hard link");
        assert!(same_file(&file, &link));
    }

    #[cfg(windows)]
    #[test]
    fn windows_case_and_missing_output_are_the_same_file() {
        let d = dir();
        let file = d.path().join("clip.dem");
        fs::write(&file, b"x").expect("write");
        let upper = d.path().join("CLIP.dem");
        assert!(same_file(&file, &upper), "existing path, other case");
        // Remove the file so the output does not exist and identity cannot help.
        fs::remove_file(&file).expect("remove");
        assert!(same_file(&file, &upper), "missing output, other case");
    }

    #[test]
    fn write_atomic_accepts_a_path_beyond_the_classic_windows_limit() {
        let d = dir();
        let mut folder = d.path().to_path_buf();
        for _ in 0..3 {
            folder.push("a".repeat(100));
        }
        for path in [
            folder.join("out.json"),
            d.path().join(format!("{}.json", "b".repeat(240))),
        ] {
            write_atomic(&path, b"first").expect("create");
            write_atomic(&path, b"second").expect("replace");
            assert_eq!(fs::read(&path).expect("read"), b"second");
        }
    }

    #[test]
    fn leftovers_of_one_process_are_removed() {
        let d = dir();
        let nested = d.path().join("models").join("a");
        fs::create_dir_all(&nested).expect("folders");
        let pid = std::process::id();
        let keep = |file: tempfile::NamedTempFile| {
            let (handle, path) = file.keep().expect("keep");
            drop(handle);
            path
        };
        let top = keep(temporary_file_in(d.path()).expect("temporary file"));
        let deep = keep(temporary_file_in(&nested).expect("temporary file"));
        let other = d.path().join(format!(".rdp-{pid}1-abc.tmp"));
        let user = d.path().join("replay.rustreplay");
        for path in [&other, &user] {
            fs::write(path, b"x").expect("write");
        }
        remove_temporary_files(d.path(), pid, false);
        assert!(!top.exists() && deep.exists());
        remove_temporary_files(d.path(), pid, true);
        assert!(!deep.exists() && other.exists() && user.exists());
        remove_temporary_files(&d.path().join("missing"), pid, true);
    }

    #[test]
    fn write_atomic_creates_parents_and_replaces() {
        let d = dir();
        let path = d.path().join("nested").join("out.json");
        write_atomic(&path, b"first").expect("create");
        assert_eq!(fs::read(&path).expect("read"), b"first");
        write_atomic(&path, b"second").expect("replace");
        assert_eq!(fs::read(&path).expect("read"), b"second");
        let leftovers: Vec<_> = fs::read_dir(path.parent().expect("parent"))
            .expect("list")
            .flatten()
            .filter(|entry| entry.file_name() != "out.json")
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn missing_output_in_a_missing_directory_is_not_the_same_file() {
        let d = dir();
        let file = d.path().join("clip.dem");
        fs::write(&file, b"x").expect("write");
        let missing = d.path().join("new").join("clip.dem");
        assert!(!same_file(&file, &missing));
        assert!(!same_file(
            &missing,
            &d.path().join("new").join("other.dem")
        ));
    }
}
