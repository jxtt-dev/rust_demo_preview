//! Errors of the game file reader.

use std::path::{Path, PathBuf};

/// Why a game file could not be used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum GameFilesError {
    /// The folder does not hold the asset store of a current Rust client.
    #[error("{0} holds no asset store")]
    NoStore(PathBuf),
    /// The file has a format version this build does not know.
    #[error("the game uses {what} version {version}, which this version cannot read")]
    Unsupported {
        /// Kind of file.
        what: &'static str,
        /// Version found in the file.
        version: u16,
    },
    /// The data breaks a rule of its own format.
    #[error("damaged game file: {0}")]
    Damaged(&'static str),
    /// The data is larger than any known game file of its kind.
    #[error("{0} exceeds its size limit")]
    TooLarge(&'static str),
    /// The game has no prefab or texture with this name.
    #[error("not in the game files")]
    Missing,
    /// The prefab exists but draws nothing.
    #[error("the prefab has no visible mesh")]
    Empty,
    /// The operating system could not read a file.
    #[error("cannot read {path}")]
    Io {
        /// Path of the file.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
}

impl GameFilesError {
    /// An IO failure that names the file.
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

/// Result of a game file operation.
pub(crate) type Result<T> = std::result::Result<T, GameFilesError>;
