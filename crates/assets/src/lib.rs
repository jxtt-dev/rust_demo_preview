//! Map, viewer model, and metadata acquisition.
//!
//! Downloads the map file that a demo names, downloads pinned GLB models from
//! GitHub, verifies the pinned Carbon metadata snapshots, and checks a prepared
//! asset directory. The Draco decoder ships with the built viewer.

mod http;
mod install;
mod local;
pub mod map;
mod metadata;
mod pins;
mod prefab;
mod viewer;

pub use install::{
    ClientAssets, RustFolder, RustFolderError, inspect_rust_folder, installed_clients,
};
pub use local::{LocalError, LocalModels, LocalSource};
pub use metadata::verify_metadata;
pub use viewer::{FetchSummary, check_assets, fetch_assets};

use crate::pins::ASSET_REVISION;

/// Identity of the pinned asset set that [`check_assets`] verifies.
///
/// A cached check result is valid only for the same revisions, so a new build
/// never reuses a stale "OK".
#[must_use]
pub fn asset_check_key() -> String {
    format!(
        "{ASSET_REVISION}|{}",
        demo_parser_core::catalog::CATALOG_REVISION
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_text_leaves_the_source_to_the_chain() {
        let io = AssetsError::Io {
            path: "a.map".to_owned(),
            source: std::io::Error::other("denied"),
        };
        assert_eq!(io.to_string(), "i/o error for a.map");
        assert_eq!(describe(&io), "i/o error for a.map: denied");

        let nested = AssetsError::WithPath {
            path: "a.glb".to_owned(),
            source: Box::new(AssetsError::BadUrl("ftp://a.test/x".to_owned())),
        };
        assert_eq!(nested.to_string(), "a.glb");
        assert_eq!(describe(&nested), "a.glb: bad URL: ftp://a.test/x");
    }

    #[test]
    fn asset_check_key_names_every_pin() {
        let key = super::asset_check_key();
        assert!(key.contains(crate::pins::ASSET_REVISION), "{key}");
        assert!(
            key.contains(demo_parser_core::catalog::CATALOG_REVISION),
            "{key}"
        );
    }
}
/// Errors from asset download, validation, and metadata verification.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AssetsError {
    /// A listing is truncated or not at the pinned revision.
    #[error("remote listing mismatch: {0}")]
    RevisionMismatch(String),
    /// A remote file or record does not match its pin, or has an unexpected shape.
    #[error("remote file changed: {0}")]
    RemoteChanged(String),
    /// A download exceeded its size cap.
    #[error("download exceeds size limit: {0}")]
    TooLarge(String),
    /// A URL uses a denied scheme or is otherwise invalid.
    #[error("bad URL: {0}")]
    BadUrl(String),
    /// A repo path cannot be joined to the local asset directory.
    #[error("unsafe repo path: {0}")]
    UnsafePath(String),
    /// One model was selected with two different renderer corrections.
    #[error("conflicting model corrections: {0}")]
    ConflictingCorrection(String),
    /// One or more files did not download or did not validate.
    #[error("fetch failed: {0}")]
    FetchFailed(String),
    /// A server rejected a request with a retryable or failed status.
    #[error("http status {status} for {url}")]
    Status {
        /// Request URL.
        url: String,
        /// Response status code.
        status: u16,
    },
    /// Underlying HTTP failure, named by the request URL.
    #[error("http error for {url}")]
    Http {
        /// Request URL, or the purpose of the client that failed.
        url: String,
        /// Underlying transport error.
        #[source]
        source: reqwest::Error,
    },
    /// Underlying IO failure, named by the file path.
    #[error("i/o error for {path}")]
    Io {
        /// File path of the failed operation.
        path: String,
        /// Underlying operating-system error.
        #[source]
        source: std::io::Error,
    },
    /// Underlying JSON failure.
    #[error("json error")]
    Json(#[from] serde_json::Error),
    /// A failure that names the file or URL it belongs to.
    #[error("{path}")]
    WithPath {
        /// File path or URL of the failed operation.
        path: String,
        /// Underlying failure.
        #[source]
        source: Box<AssetsError>,
    },
}

impl AssetsError {
    /// An IO failure that names the file path.
    pub(crate) fn io(path: impl std::fmt::Display, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_string(),
            source,
        }
    }

    /// An HTTP transport failure that names the URL or client purpose.
    pub(crate) fn http(url: impl Into<String>, source: reqwest::Error) -> Self {
        Self::Http {
            url: url.into(),
            source,
        }
    }

    /// Attach the file path or URL to a failure that lacks one.
    pub(crate) fn with_path(self, path: &str) -> Self {
        Self::WithPath {
            path: path.to_owned(),
            source: Box::new(self),
        }
    }
}

/// Error text: the Display text, then every source message appended once.
///
/// The `Http`, `Io`, and `WithPath` Display strings omit their source, so this
/// function adds each source exactly once.
pub(crate) fn describe(error: &(dyn std::error::Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}
