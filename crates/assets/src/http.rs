//! Blocking HTTP client with URL checks, size caps, and retries.
//!
//! One client shape for map and asset downloads. Caps bytes and time, and
//! retries transient failures.

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use demo_parser_core::fsutil::{persist_temporary, temporary_file_in};

use crate::AssetsError;

/// Default `User-Agent` for asset and map downloads.
pub(crate) const USER_AGENT: &str = concat!(
    "RustDemoPreview/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/jxtt-dev/rust_demo_preview)"
);

/// Request timeout for the GitHub tree listing, which is about 1 MiB.
pub(crate) const LISTING_TIMEOUT: Duration = Duration::from_secs(60);
/// Request timeout for one model file, which can be 64 MiB.
pub(crate) const MODEL_TIMEOUT: Duration = Duration::from_secs(300);
/// Request timeout for one metadata snapshot, which can be 4 MiB.
pub(crate) const METADATA_TIMEOUT: Duration = Duration::from_secs(60);

/// Connect timeout shared by every client.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Redirect hops a client follows before the request fails.
pub(crate) const MAX_REDIRECTS: usize = 10;
/// Attempts for one GET, including the first.
pub(crate) const MAX_ATTEMPTS: u32 = 3;
/// Pause before a retry. The pause grows with the attempt number.
pub(crate) const RETRY_DELAY: Duration = Duration::from_secs(2);
/// Longest `Retry-After` hint that this client honors.
pub(crate) const RETRY_AFTER_CAP: Duration = Duration::from_secs(60);
/// HTTP status that GitHub uses for its primary rate limit.
const FORBIDDEN: u16 = 403;
/// HTTP status for a request that the server gave up on.
const REQUEST_TIMEOUT: u16 = 408;
/// HTTP status for a rate limit.
const TOO_MANY_REQUESTS: u16 = 429;

/// Lower-case hex text of raw bytes.
#[must_use]
pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("writing to a String cannot fail");
    }
    out
}

/// SHA-256 hex digest of raw bytes.
#[must_use]
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest as _;
    hex_encode(&sha2::Sha256::digest(data))
}

/// Percent-encode a repo-relative path, keeping `/` separators intact.
pub(crate) fn encode_path(path: &str) -> String {
    const UNRESERVED: &[u8] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.~/";
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if UNRESERVED.contains(&byte) {
            out.push(byte.into());
        } else {
            write!(out, "%{byte:02X}").expect("writing to a String cannot fail");
        }
    }
    out
}

/// True when the URL uses an HTTP or HTTPS scheme, case-insensitive.
#[must_use]
pub(crate) fn has_http_scheme(url: &str) -> bool {
    url.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
}

/// True when a second attempt can succeed.
///
/// A body read failure happens after the server accepted the request, so a
/// retry is safe. A redirect-policy or builder error fails the same way every
/// time, so it is not retried. `403` and `429` are rate-limit responses.
pub(crate) fn is_retryable(error: &AssetsError) -> bool {
    match error {
        AssetsError::Status { status, .. } => is_retryable_status(*status),
        AssetsError::Http { source, .. } => {
            !source.is_redirect()
                && !source.is_builder()
                && source.status().is_none_or(|status| {
                    status.as_u16() == TOO_MANY_REQUESTS || status.is_server_error()
                })
        }
        AssetsError::Io { .. } => true,
        _ => false,
    }
}

/// True for a request timeout, a rate limit, and a server error.
fn is_retryable_status(status: u16) -> bool {
    matches!(status, FORBIDDEN | REQUEST_TIMEOUT | TOO_MANY_REQUESTS)
        || (500..600).contains(&status)
}

/// Pause from a `Retry-After` header, capped at [`RETRY_AFTER_CAP`].
///
/// Only the delta-seconds form is accepted. An HTTP-date value is ignored.
pub(crate) fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let seconds: u64 = headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(Duration::from_secs(seconds).min(RETRY_AFTER_CAP))
}

/// Client builder for pinned sources: HTTP(S)-only redirects and time caps.
///
/// Callers that read from fixed HTTPS hosts also enable `https_only`.
pub(crate) fn client_builder(timeout: Duration) -> reqwest::blocking::ClientBuilder {
    reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() > MAX_REDIRECTS {
                attempt.error("too many redirects")
            } else if has_http_scheme(attempt.url().as_str()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(timeout)
}

/// HTTPS-only client for the pinned GitHub and Carbon sources.
pub(crate) fn http_client(timeout: Duration) -> Result<reqwest::blocking::Client, AssetsError> {
    client_builder(timeout)
        .https_only(true)
        .build()
        .map_err(|error| AssetsError::http("the HTTPS client", error))
}

/// One failed GET with the pause that the server requested, if any.
struct GetFailure {
    error: AssetsError,
    retry_after: Option<Duration>,
}

/// One successful GET: the byte count, the digest, and the Git blob id.
pub(crate) struct Downloaded {
    /// Body size in bytes.
    pub(crate) bytes: u64,
    /// SHA-256 of the body.
    pub(crate) sha256: String,
    /// Git blob id of the body.
    pub(crate) git_blob: String,
}

/// Download response bytes with scheme and size caps.
///
/// Retries a transport failure, a `403`, `408`, `429`, or `5xx` status, or a
/// body-read failure a bounded number of times. A `Retry-After` hint sets the
/// pause, capped at [`RETRY_AFTER_CAP`].
pub(crate) fn http_get(
    client: &reqwest::blocking::Client,
    url: &str,
    limit: u64,
) -> Result<Vec<u8>, AssetsError> {
    if !has_http_scheme(url) {
        return Err(AssetsError::BadUrl(url.to_owned()));
    }
    let mut attempt = 1_u32;
    loop {
        match http_get_once(client, url, limit) {
            Ok(raw) => return Ok(raw),
            Err(failure) if attempt < MAX_ATTEMPTS && is_retryable(&failure.error) => {
                let pause = failure.retry_after.unwrap_or_else(|| RETRY_DELAY * attempt);
                std::thread::sleep(pause);
                attempt += 1;
            }
            Err(failure) => return Err(failure.error),
        }
    }
}

fn http_get_once(
    client: &reqwest::blocking::Client,
    url: &str,
    limit: u64,
) -> Result<Vec<u8>, GetFailure> {
    let response = client
        .get(url)
        .header("User-Agent", USER_AGENT)
        .send()
        .map_err(|source| GetFailure {
            error: AssetsError::http(url, source),
            retry_after: None,
        })?;
    let status = response.status();
    if is_retryable_status(status.as_u16()) {
        return Err(GetFailure {
            error: AssetsError::Status {
                url: url.to_owned(),
                status: status.as_u16(),
            },
            retry_after: retry_after(response.headers()),
        });
    }
    let response = response.error_for_status().map_err(|source| GetFailure {
        error: AssetsError::http(url, source),
        retry_after: None,
    })?;
    // Check the claimed length before the body so a large response is not read.
    if response
        .content_length()
        .is_some_and(|claimed| claimed > limit)
    {
        return Err(GetFailure {
            error: AssetsError::TooLarge(url.to_owned()),
            retry_after: None,
        });
    }
    let mut raw = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut raw)
        .map_err(|source| GetFailure {
            error: AssetsError::io(url, source),
            retry_after: None,
        })?;
    if u64::try_from(raw.len()).expect("a usize length fits in u64") > limit {
        return Err(GetFailure {
            error: AssetsError::TooLarge(url.to_owned()),
            retry_after: None,
        });
    }
    Ok(raw)
}

/// Download one response into `destination` while hashing it.
///
/// The body is streamed into a temporary file in the destination folder, the
/// size cap is enforced on the streamed bytes, and the temporary file is
/// renamed only after the transfer completes. A failed attempt discards its
/// partial file and retries under the [`http_get`] policy.
pub(crate) fn http_download_to_file(
    client: &reqwest::blocking::Client,
    url: &str,
    limit: u64,
    destination: &Path,
) -> Result<Downloaded, AssetsError> {
    if !has_http_scheme(url) {
        return Err(AssetsError::BadUrl(url.to_owned()));
    }
    let mut attempt = 1_u32;
    loop {
        match download_once(client, url, limit, destination) {
            Ok(downloaded) => return Ok(downloaded),
            Err(failure) if attempt < MAX_ATTEMPTS && is_retryable(&failure.error) => {
                let pause = failure.retry_after.unwrap_or_else(|| RETRY_DELAY * attempt);
                std::thread::sleep(pause);
                attempt += 1;
            }
            Err(failure) => return Err(failure.error),
        }
    }
}

fn download_once(
    client: &reqwest::blocking::Client,
    url: &str,
    limit: u64,
    destination: &Path,
) -> Result<Downloaded, GetFailure> {
    let io = |source: std::io::Error| GetFailure {
        error: AssetsError::io(destination.display(), source),
        retry_after: None,
    };
    let response = client
        .get(url)
        .header("User-Agent", USER_AGENT)
        .send()
        .map_err(|source| GetFailure {
            error: AssetsError::http(url, source),
            retry_after: None,
        })?;
    let status = response.status();
    if is_retryable_status(status.as_u16()) {
        return Err(GetFailure {
            error: AssetsError::Status {
                url: url.to_owned(),
                status: status.as_u16(),
            },
            retry_after: retry_after(response.headers()),
        });
    }
    let response = response.error_for_status().map_err(|source| GetFailure {
        error: AssetsError::http(url, source),
        retry_after: None,
    })?;
    if response
        .content_length()
        .is_some_and(|claimed| claimed > limit)
    {
        return Err(GetFailure {
            error: AssetsError::TooLarge(url.to_owned()),
            retry_after: None,
        });
    }
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| Path::new("."), |parent| parent);
    std::fs::create_dir_all(parent).map_err(io)?;
    let mut temporary = temporary_file_in(parent).map_err(io)?;
    let mut hasher = HashingWriter::new(&mut temporary);
    let mut reader = response.take(limit + 1);
    std::io::copy(&mut reader, &mut hasher).map_err(|source| GetFailure {
        error: AssetsError::io(url, source),
        retry_after: None,
    })?;
    let (total, sha256) = hasher.finish();
    if total > limit {
        return Err(GetFailure {
            error: AssetsError::TooLarge(url.to_owned()),
            retry_after: None,
        });
    }
    temporary.as_file().sync_all().map_err(io)?;
    let git_blob = git_blob_id_file(temporary.path(), total).map_err(io)?;
    persist_temporary(temporary, destination).map_err(io)?;
    Ok(Downloaded {
        bytes: total,
        sha256,
        git_blob,
    })
}

/// Git blob SHA-1 of a file of `len` bytes, read in blocks.
///
/// The tree listing names blobs by this id, so a streamed download is checked
/// against the listing without loading the whole file.
pub(crate) fn git_blob_id_file(path: &Path, len: u64) -> std::io::Result<String> {
    use sha1::Digest as _;
    let mut hasher = sha1::Sha1::new();
    hasher.update(format!("blob {len}\0").as_bytes());
    let mut file = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(out, "{byte:02x}").expect("writing to a String cannot fail");
    }
    Ok(out)
}

/// SHA-256 of a file, read in blocks, with its byte count.
pub(crate) fn sha256_file(path: &Path) -> std::io::Result<(u64, String)> {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    let mut file = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut total = 0_u64;
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        total = total.saturating_add(count as u64);
    }
    Ok((total, hex_encode(&hasher.finalize())))
}

/// Write adapter that hashes and counts the bytes it forwards.
struct HashingWriter<W> {
    inner: W,
    sha256: sha2::Sha256,
    total: u64,
}

impl<W: Write> HashingWriter<W> {
    fn new(inner: W) -> Self {
        Self {
            inner,
            sha256: <sha2::Sha256 as sha2::Digest>::new(),
            total: 0,
        }
    }

    fn finish(self) -> (u64, String) {
        use sha2::Digest as _;
        (self.total, hex_encode(&self.sha256.finalize()))
    }
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use sha2::Digest as _;
        let written = self.inner.write(buf)?;
        self.sha256.update(&buf[..written]);
        self.total = self.total.saturating_add(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_path_keeps_separators() {
        assert_eq!(
            encode_path("assets/prefabs/a b/c+d.glb"),
            "assets/prefabs/a%20b/c%2Bd.glb"
        );
    }

    #[test]
    fn has_http_scheme_accepts_http_only() {
        for url in ["http://a.test/x", "HTTPS://a.test/x", "HtTpS://a.test"] {
            assert!(has_http_scheme(url), "{url}");
        }
        for url in ["ftp://a.test/x", "file:///x", "http:no-slashes", ""] {
            assert!(!has_http_scheme(url), "{url}");
        }
    }

    #[test]
    fn retries_body_reads_but_not_permanent_errors() {
        assert!(is_retryable(&AssetsError::io(
            "cached.glb",
            std::io::Error::other("connection reset")
        )));
        assert!(!is_retryable(&AssetsError::BadUrl(
            "ftp://a.test/x".to_owned()
        )));
        assert!(!is_retryable(&AssetsError::TooLarge(
            "https://a.test/x".to_owned()
        )));
        assert!(!is_retryable(&AssetsError::UnsafePath("../x".to_owned())));
    }

    #[test]
    fn rate_limit_statuses_are_retryable() {
        for status in [403_u16, 408, 429, 500, 503] {
            assert!(
                is_retryable(&AssetsError::Status {
                    url: "https://a.test/x".to_owned(),
                    status,
                }),
                "{status}"
            );
        }
        for status in [400_u16, 404, 416, 451] {
            assert!(
                !is_retryable(&AssetsError::Status {
                    url: "https://a.test/x".to_owned(),
                    status,
                }),
                "{status}"
            );
        }
    }

    #[test]
    fn retry_after_reads_seconds_and_caps_the_pause() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(reqwest::header::RETRY_AFTER, "30".parse().expect("value"));
        assert_eq!(retry_after(&headers), Some(Duration::from_secs(30)));
        headers.insert(reqwest::header::RETRY_AFTER, "3600".parse().expect("value"));
        assert_eq!(retry_after(&headers), Some(RETRY_AFTER_CAP));
        headers.insert(
            reqwest::header::RETRY_AFTER,
            "Wed, 21 Oct 2015 07:28:00 GMT".parse().expect("value"),
        );
        assert_eq!(retry_after(&headers), None);
    }

    /// Local server that answers each connection with the next canned reply.
    fn scripted_server(replies: Vec<&'static str>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address");
        std::thread::spawn(move || {
            for reply in replies {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut request = [0_u8; 1024];
                let _ = stream.read(&mut request).expect("request");
                stream.write_all(reply.as_bytes()).expect("reply");
            }
        });
        format!("http://{address}/file")
    }

    #[test]
    fn a_request_timeout_status_is_retried() {
        const TIMEOUT: &str = "HTTP/1.1 408 Request Timeout\r\nRetry-After: 0\r\n\
             Content-Length: 0\r\nConnection: close\r\n\r\n";
        const BODY: &str = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
        let client = client_builder(Duration::from_secs(10))
            .build()
            .expect("client");
        let url = scripted_server(vec![TIMEOUT, BODY]);
        assert_eq!(http_get(&client, &url, 100).expect("retried"), b"hello");

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("model.glb");
        let url = scripted_server(vec![TIMEOUT, BODY]);
        let downloaded = http_download_to_file(&client, &url, 100, &path).expect("retried");
        assert_eq!(downloaded.bytes, 5);
        assert_eq!(std::fs::read(&path).expect("read"), b"hello");
    }

    #[test]
    fn git_blob_id_matches_git() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("blob");
        std::fs::write(&path, b"hello\n").expect("write");
        assert_eq!(
            git_blob_id_file(&path, 6).expect("hash"),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
    }
}
