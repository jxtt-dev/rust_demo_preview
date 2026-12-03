//! Local HTTP server for the replay viewer.
//!
//! Serves the downloaded viewer assets first, then the built viewer files.
//! Accepts only a loopback `Host`, `Origin`, and `Sec-Fetch-Site` and the GET
//! and HEAD methods. Each socket read and write has a short timeout, so a
//! stalled client delays a worker by at most one write timeout.

use std::borrow::Cow;
use std::fs::File;
use std::io::{self, BufReader, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Number of threads that answer viewer requests.
const WORKER_COUNT: usize = 8;

/// Largest accepted request header block.
const MAX_HEADER_BYTES: usize = 16 * 1024;

/// Read timeout for one header read. Short so `stop` is quick.
const READ_TIMEOUT: Duration = Duration::from_millis(500);

/// Total time that one client has to send its request headers.
const HEADER_TIMEOUT: Duration = Duration::from_secs(5);

/// Write timeout for one response chunk.
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

/// Wait before an accept retry after a transient socket error.
const ACCEPT_RETRY: Duration = Duration::from_millis(50);

/// Wait for the wake connection that ends one worker loop.
const WAKE_TIMEOUT: Duration = Duration::from_millis(500);

/// Size of one file chunk.
const CHUNK_BYTES: usize = 64 * 1024;

/// MIME type for unknown file extensions.
const FALLBACK_MIME: &str = "application/octet-stream";

/// Cache lifetime for a URL whose file name carries a content hash.
const HASHED_CACHE: &str = "public, max-age=31536000, immutable";

/// Cache lifetime for every other file.
const FILE_CACHE: &str = "no-cache";

/// Longest request target that the viewer log keeps.
const MAX_LOG_TARGET: usize = 120;

/// Headers that keep the response a plain local document.
const SAFETY_HEADERS: &[(&str, &str)] = &[
    ("X-Content-Type-Options", "nosniff"),
    ("X-Frame-Options", "DENY"),
    ("Content-Security-Policy", "frame-ancestors 'none'"),
];

/// Headers allowed on one request path.
const ALLOWED_METHODS: &[(&str, &str)] = &[("Allow", "GET, HEAD")];

/// Callback for server log lines.
#[derive(Clone)]
pub(crate) struct ViewerLog {
    line: Arc<dyn Fn(String) + Send + Sync>,
}

impl ViewerLog {
    /// Build a log sink from a callback.
    pub(crate) fn new(line: impl Fn(String) + Send + Sync + 'static) -> Self {
        Self {
            line: Arc::new(line),
        }
    }

    /// Append one line.
    fn push(&self, message: String) {
        (self.line)(message);
    }
}

/// Viewer HTTP server bound to the loopback interface.
pub(crate) struct ViewerServer {
    public_dir: PathBuf,
    dist_dir: PathBuf,
    port: u16,
    log: ViewerLog,
    stopped: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
    running: bool,
}

impl ViewerServer {
    /// Build a server. `port` may be zero to bind a free port.
    pub(crate) fn new(public_dir: PathBuf, dist_dir: PathBuf, port: u16, log: ViewerLog) -> Self {
        Self {
            public_dir,
            dist_dir,
            port,
            log,
            stopped: Arc::new(AtomicBool::new(true)),
            workers: Vec::new(),
            running: false,
        }
    }

    /// Bind the port and start the request threads.
    pub(crate) fn start(&mut self) -> io::Result<()> {
        if self.running {
            return Err(io::Error::other("viewer server is already running"));
        }
        let listener = TcpListener::bind(("127.0.0.1", self.port))?;
        self.port = listener.local_addr()?.port();
        let listener = Arc::new(listener);
        let roots = Arc::new(ViewerRoots::new(
            self.public_dir.clone(),
            self.dist_dir.clone(),
        ));
        let hosts = Arc::new(AllowedHosts { port: self.port });
        let stopped = Arc::new(AtomicBool::new(false));
        for _ in 0..WORKER_COUNT {
            let listener = Arc::clone(&listener);
            let roots = Arc::clone(&roots);
            let hosts = Arc::clone(&hosts);
            let stopped = Arc::clone(&stopped);
            let log = self.log.clone();
            self.workers.push(std::thread::spawn(move || {
                while !stopped.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            // The wake connection that ends `stop` sends no
                            // request, so leave before reading one.
                            if stopped.load(Ordering::Acquire) {
                                break;
                            }
                            serve_connection(&stream, &roots, &hosts, &log, &stopped);
                        }
                        // A reset connection is not a reason to stop the server.
                        Err(_) => std::thread::sleep(ACCEPT_RETRY),
                    }
                }
            }));
        }
        self.stopped = stopped;
        self.running = true;
        self.log.push(format!("Viewer started at {}", self.url()));
        Ok(())
    }

    /// Stop the request threads. Safe to call when the server is stopped.
    ///
    /// One connect per worker wakes the `accept` calls. A worker that reads
    /// checks the stop flag before every short socket timeout, so a silent
    /// client cannot hold the Stop action. A worker that writes can hold it
    /// for at most one write timeout.
    pub(crate) fn stop(&mut self) {
        if !self.running {
            return;
        }
        self.stopped.store(true, Ordering::Release);
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        for _ in 0..self.workers.len() {
            // A failed wake only means that a worker already left `accept`.
            let _ = TcpStream::connect_timeout(&addr, WAKE_TIMEOUT);
        }
        for worker in self.workers.drain(..) {
            // A worker thread panic does not stop the shutdown.
            let _ = worker.join();
        }
        self.running = false;
    }

    /// Base URL of the server.
    #[must_use]
    pub(crate) fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    /// Bound port.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// True while the request threads run.
    #[must_use]
    pub(crate) fn is_running(&self) -> bool {
        self.running
    }
}

impl Drop for ViewerServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One request line and the headers that the server uses.
struct Request {
    method: Method,
    target: String,
    host: Option<String>,
    origin: Option<String>,
    fetch_site: Option<String>,
    if_none_match: Option<String>,
}

/// Request methods that the server answers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Method {
    Get,
    Head,
    Other,
}

impl Method {
    /// Method text for the request log.
    fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Other => "?",
        }
    }
}

/// Host names that the server accepts for one port.
struct AllowedHosts {
    port: u16,
}

impl AllowedHosts {
    /// True for a loopback host with this server port.
    ///
    /// A browser always sends `Host`. DNS rebinding pages use another name.
    fn allows(&self, host: Option<&str>) -> bool {
        let Some(host) = host else {
            return false;
        };
        let host = host.trim();
        ["127.0.0.1", "localhost"]
            .iter()
            .any(|name| host.eq_ignore_ascii_case(&format!("{name}:{}", self.port)))
    }

    /// True for a missing `Origin`, or this server's own origin.
    ///
    /// A direct navigation sends no `Origin`. A page on another site sends its
    /// own origin, which must not reach the viewer files.
    fn allows_origin(&self, origin: Option<&str>) -> bool {
        let Some(origin) = origin else {
            return true;
        };
        let origin = origin.trim();
        ["127.0.0.1", "localhost"]
            .iter()
            .any(|name| origin.eq_ignore_ascii_case(&format!("http://{name}:{}", self.port)))
    }

    /// True for a missing `Sec-Fetch-Site`, `same-origin`, or `none`.
    fn allows_fetch_site(site: Option<&str>) -> bool {
        site.is_none_or(|site| {
            let site = site.trim();
            site.eq_ignore_ascii_case("same-origin") || site.eq_ignore_ascii_case("none")
        })
    }
}

/// One folder that serves viewer files.
struct ViewerRoot {
    path: PathBuf,
    canonical: Option<PathBuf>,
}

impl ViewerRoot {
    /// Resolve the folder now when it exists.
    fn new(path: PathBuf) -> Self {
        let canonical = path.canonicalize().ok();
        Self { path, canonical }
    }

    /// Resolved folder. A folder that appears after start resolves here.
    fn resolved(&self) -> Option<Cow<'_, Path>> {
        match &self.canonical {
            Some(root) => Some(Cow::Borrowed(root.as_path())),
            None => self.path.canonicalize().ok().map(Cow::Owned),
        }
    }

    /// Find one file below this folder, rejecting paths that leave it.
    fn file_within(&self, relative: &Path) -> Option<PathBuf> {
        let root = self.resolved()?;
        let candidate = root.join(relative).canonicalize().ok()?;
        if candidate.starts_with(&*root) && candidate.is_file() {
            Some(candidate)
        } else {
            None
        }
    }
}

/// Folders that the viewer serves. A folder that is missing at start is
/// resolved again on each request, because the asset fetch creates it.
struct ViewerRoots {
    public: ViewerRoot,
    dist: ViewerRoot,
}

impl ViewerRoots {
    /// Resolve both viewer folders.
    fn new(public_dir: PathBuf, dist_dir: PathBuf) -> Self {
        Self {
            public: ViewerRoot::new(public_dir),
            dist: ViewerRoot::new(dist_dir),
        }
    }

    /// Find one file in the public folder, then in the dist folder.
    fn resolve(&self, url: &str) -> Option<PathBuf> {
        let path = url.split(['?', '#']).next().unwrap_or(url);
        let path = percent_encoding::percent_decode_str(path)
            .decode_utf8()
            .ok()?;
        if path.contains(['\0', '\\', ':']) || path.split('/').any(|segment| segment == "..") {
            return None;
        }
        let relative = path.trim_start_matches('/');
        let relative = if relative.is_empty() || relative.ends_with('/') {
            format!("{relative}index.html")
        } else {
            relative.to_owned()
        };
        let relative = Path::new(&relative);
        for root in [&self.public, &self.dist] {
            if let Some(file) = root.file_within(relative) {
                return Some(file);
            }
        }
        None
    }
}

/// Answer one connection: read the request, respond, log, and close.
fn serve_connection(
    stream: &TcpStream,
    roots: &ViewerRoots,
    hosts: &AllowedHosts,
    log: &ViewerLog,
    stopped: &AtomicBool,
) {
    // A timeout only bounds a stalled client; a write failure is handled below.
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    // Latency only; the response is correct without it.
    let _ = stream.set_nodelay(true);
    let Some(request) = read_request(stream, stopped) else {
        write_status(stream, 400, &[]);
        log.push("malformed request 400".to_owned());
        return;
    };
    let status = respond(stream, &request, roots, hosts, stopped);
    log.push(format!(
        "{} {} {status}",
        request.method.as_str(),
        log_target(&request.target)
    ));
}

/// Short form of a request target for the log.
fn log_target(target: &str) -> &str {
    match target.char_indices().nth(MAX_LOG_TARGET) {
        Some((index, _)) => &target[..index],
        None => target,
    }
}

/// Answer one parsed request and return its status.
fn respond(
    stream: &TcpStream,
    request: &Request,
    roots: &ViewerRoots,
    hosts: &AllowedHosts,
    stopped: &AtomicBool,
) -> u16 {
    if !hosts.allows(request.host.as_deref())
        || !hosts.allows_origin(request.origin.as_deref())
        || !AllowedHosts::allows_fetch_site(request.fetch_site.as_deref())
    {
        return write_status(stream, 403, &[]);
    }
    if request.method == Method::Other {
        return write_status(stream, 405, ALLOWED_METHODS);
    }
    let Some(path) = roots.resolve(&request.target) else {
        return write_status(stream, 404, &[]);
    };
    let Ok(file) = File::open(&path) else {
        return write_status(stream, 404, &[]);
    };
    let Ok(metadata) = file.metadata() else {
        return write_status(stream, 404, &[]);
    };
    let etag = etag(&metadata);
    if request
        .if_none_match
        .as_deref()
        .is_some_and(|value| matches_etag(value, &etag))
    {
        return write_status(stream, 304, &[("ETag", etag.as_str())]);
    }
    write_file(stream, file, metadata.len(), &path, request, &etag, stopped)
}

/// Read one request header block. `None` when the request is unreadable.
///
/// Each socket read has a short timeout, and the loop checks the stop flag,
/// so a client that sends nothing cannot delay `stop`.
fn read_request(stream: &TcpStream, stopped: &AtomicBool) -> Option<Request> {
    // A timeout only bounds a silent client; a failed read ends the request.
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let mut reader = BufReader::new(stream);
    let deadline = Instant::now() + HEADER_TIMEOUT;
    let mut head = Vec::new();
    let mut chunk = [0_u8; 1024];
    while !head.windows(4).any(|window| window == b"\r\n\r\n")
        && !head.windows(2).any(|window| window == b"\n\n")
    {
        if stopped.load(Ordering::Acquire) || Instant::now() >= deadline {
            return None;
        }
        match reader.read(&mut chunk) {
            Ok(0) => return None,
            Ok(read) => {
                if head.len() + read > MAX_HEADER_BYTES {
                    return None;
                }
                head.extend_from_slice(&chunk[..read]);
            }
            // A short read timeout only ends the wait, not the request.
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => return None,
        }
    }
    parse_request(&String::from_utf8(head).ok()?)
}

/// Parse a request line and the headers that matter.
///
/// Only the header block is read; a request body is not part of the request.
/// Two `Host` headers are ambiguous, so they are rejected.
fn parse_request(head: &str) -> Option<Request> {
    let end = [head.find("\r\n\r\n"), head.find("\n\n")]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(head.len());
    let mut lines = head[..end].lines();
    let mut parts = lines.next()?.split_whitespace();
    let method = match parts.next()? {
        "GET" => Method::Get,
        "HEAD" => Method::Head,
        _ => Method::Other,
    };
    let target = parts.next()?.to_owned();
    let mut host = None;
    let mut origin = None;
    let mut fetch_site = None;
    let mut if_none_match = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim().to_owned();
        if name.eq_ignore_ascii_case("host") {
            if host.is_some() {
                return None;
            }
            host = Some(value);
        } else if name.eq_ignore_ascii_case("origin") {
            origin = Some(value);
        } else if name.eq_ignore_ascii_case("sec-fetch-site") {
            fetch_site = Some(value);
        } else if name.eq_ignore_ascii_case("if-none-match") {
            if_none_match = Some(value);
        }
    }
    Some(Request {
        method,
        target,
        host,
        origin,
        fetch_site,
        if_none_match,
    })
}

/// Write a response with no body and return its status.
fn write_status(stream: &TcpStream, status: u16, headers: &[(&str, &str)]) -> u16 {
    let length = if status == 304 { None } else { Some(0) };
    write_head(stream, status, headers, length);
    status
}

/// Write one header block.
fn write_head(stream: &TcpStream, status: u16, headers: &[(&str, &str)], length: Option<u64>) {
    use std::fmt::Write as _;

    let mut text = String::new();
    write!(text, "HTTP/1.1 {status} {}\r\n", reason(status))
        .expect("writing to a String cannot fail");
    if let Some(length) = length {
        write!(text, "Content-Length: {length}\r\n").expect("writing to a String cannot fail");
    }
    for (name, value) in headers.iter().chain(SAFETY_HEADERS) {
        write!(text, "{name}: {value}\r\n").expect("writing to a String cannot fail");
    }
    text.push_str("Connection: close\r\n\r\n");
    let mut writer = stream;
    let _ = writer.write_all(text.as_bytes());
}

/// Stream one file and return the status for the log.
fn write_file(
    stream: &TcpStream,
    file: File,
    length: u64,
    path: &Path,
    request: &Request,
    etag: &str,
    stopped: &AtomicBool,
) -> u16 {
    let headers = [
        ("Content-Type", mime_type(path)),
        ("Cache-Control", cache_control(&request.target)),
        ("ETag", etag),
    ];
    write_head(stream, 200, &headers, Some(length));
    if request.method == Method::Head {
        return 200;
    }
    let mut writer = stream;
    // Keep the body within the announced length even if the file grows.
    let mut reader = file.take(length);
    let mut buffer = vec![0_u8; CHUNK_BYTES];
    loop {
        if stopped.load(Ordering::Acquire) {
            return 200;
        }
        match reader.read(&mut buffer) {
            // A read error or the end of the file ends the response.
            Ok(0) | Err(_) => return 200,
            // A write failure means that the client disconnected.
            Ok(read) => {
                if writer.write_all(&buffer[..read]).is_err() {
                    return 200;
                }
            }
        }
    }
}

/// Status text for the response line.
fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        304 => "Not Modified",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Error",
    }
}

/// Validator from the file size and modification time.
fn etag(metadata: &std::fs::Metadata) -> String {
    let mtime = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |duration| duration.as_millis());
    format!("\"{:x}-{:x}\"", metadata.len(), mtime)
}

/// True when one `If-None-Match` list contains `etag` or `*`.
fn matches_etag(value: &str, etag: &str) -> bool {
    let value = value.trim();
    value == "*"
        || value
            .split(',')
            .any(|item| item.trim().trim_start_matches("W/") == etag)
}

/// Cache policy for one request path.
///
/// A file name that carries a content hash changes whenever its contents
/// change, so the browser can keep it for one year. Every other file can
/// change at any time and is revalidated with its `ETag`.
fn cache_control(url_path: &str) -> &'static str {
    if is_content_hashed(url_path) {
        HASHED_CACHE
    } else {
        FILE_CACHE
    }
}

/// Bytes in a Vite content hash.
const VITE_HASH_BYTES: usize = 8;

/// True when the URL file name ends in a Vite content hash, such as
/// `index-C353Utdd.js`.
///
/// Vite writes an eight-character base64url hash after a `-`. The hash itself
/// can contain `-`, as in `draco_decoder-Z1_iN-Ht.wasm`, so the split is by
/// length and not at the last `-`.
fn is_content_hashed(url_path: &str) -> bool {
    let path = url_path.split(['?', '#']).next().unwrap_or(url_path);
    let file = path.rsplit('/').next().unwrap_or_default();
    let Some((stem, extension)) = file.rsplit_once('.') else {
        return false;
    };
    let Some(split) = stem.len().checked_sub(VITE_HASH_BYTES) else {
        return false;
    };
    // A multi-byte name can make `split` fall inside a character.
    let (Some(head), Some(hash)) = (stem.get(..split), stem.get(split..)) else {
        return false;
    };
    !extension.is_empty()
        && head.ends_with('-')
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        // A date suffix such as `player-20240101.glb` is not a content hash.
        && hash.bytes().any(|byte| byte.is_ascii_alphabetic())
}

/// MIME type for one file extension.
fn mime_type(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map_or_default(str::to_ascii_lowercase);
    match extension.as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "wasm" => "application/wasm",
        "glb" => "model/gltf-binary",
        "ico" => "image/x-icon",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        _ => FALLBACK_MIME,
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    use super::{ViewerLog, ViewerServer, cache_control, is_content_hashed, log_target};

    /// Send one raw HTTP request and return the response text.
    fn http_request(port: u16, method: &str, target: &str, headers: &[(&str, &str)]) -> String {
        use std::fmt::Write as _;

        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let mut request = format!("{method} {target} HTTP/1.1\r\n");
        if !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("host"))
        {
            write!(request, "Host: 127.0.0.1:{port}\r\n").expect("writing to a String cannot fail");
        }
        for (name, value) in headers {
            write!(request, "{name}: {value}\r\n").expect("writing to a String cannot fail");
        }
        request.push_str("Connection: close\r\n\r\n");
        write!(stream, "{request}").expect("write request");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("read response");
        response
    }

    fn http_get(port: u16, target: &str) -> String {
        http_request(port, "GET", target, &[])
    }

    /// Server over a folder with a page, a nested file, and a secret outside.
    fn test_server() -> (tempfile::TempDir, ViewerServer) {
        let root = tempfile::tempdir().expect("root dir");
        let public = root.path().join("public");
        let dist = root.path().join("dist");
        std::fs::create_dir_all(public.join("sub")).expect("sub folder");
        std::fs::create_dir_all(&dist).expect("dist folder");
        std::fs::write(public.join("index.html"), b"<html>page</html>").expect("page");
        std::fs::write(public.join("sub").join("model.glb"), b"model").expect("model");
        std::fs::write(root.path().join("secret.txt"), b"secret").expect("secret file");
        let mut server = ViewerServer::new(public, dist, 0, ViewerLog::new(|_| {}));
        server.start().expect("start viewer");
        (root, server)
    }

    #[test]
    fn viewer_serves_files_and_blocks_traversal() {
        let (_root, mut server) = test_server();
        let port = server.port();
        // Positive control: the same server must answer a known file.
        let page = http_get(port, "/");
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        assert!(page.ends_with("<html>page</html>"), "{page}");
        assert!(http_get(port, "/sub/model.glb").starts_with("HTTP/1.1 200"));
        for target in [
            "/../secret.txt",
            "/..\\secret.txt",
            "/sub/",
            "/sub/../secret.txt",
            "/sub/../../secret.txt",
            "/%2e%2e/secret.txt",
            "/%2E%2E%2Fsecret.txt",
            "/sub/%2e%2e/%2e%2e/secret.txt",
            "/..%5Csecret.txt",
            "/index.html%00",
            "/C:/Windows/win.ini",
            "/%43%3A/Windows/win.ini",
            "//..%2fsecret.txt",
        ] {
            let response = http_get(port, target);
            assert!(response.starts_with("HTTP/1.1 404"), "{target}: {response}");
        }
        server.stop();
    }

    #[test]
    fn viewer_rejects_a_foreign_host_header() {
        let (_root, mut server) = test_server();
        let port = server.port();
        let response = http_request(port, "GET", "/", &[("Host", "rebind.example")]);
        assert!(response.starts_with("HTTP/1.1 403"), "{response}");
        server.stop();
    }

    #[test]
    fn viewer_rejects_a_cross_site_request() {
        let (_root, mut server) = test_server();
        let port = server.port();
        let origin = format!("http://127.0.0.1:{port}");
        for (name, value) in [
            ("Sec-Fetch-Site", "cross-site"),
            ("Sec-Fetch-Site", "same-site"),
            ("Origin", "http://evil.example"),
        ] {
            let response = http_request(port, "GET", "/", &[(name, value)]);
            assert!(response.starts_with("HTTP/1.1 403"), "{name}: {response}");
        }
        let allowed = http_request(
            port,
            "GET",
            "/",
            &[("Origin", &origin), ("Sec-Fetch-Site", "same-origin")],
        );
        assert!(allowed.starts_with("HTTP/1.1 200"), "{allowed}");
        let direct = http_request(port, "GET", "/", &[("Sec-Fetch-Site", "none")]);
        assert!(direct.starts_with("HTTP/1.1 200"), "{direct}");
        server.stop();
    }

    #[test]
    fn viewer_rejects_a_duplicate_host_header() {
        let (_root, mut server) = test_server();
        let port = server.port();
        let response = http_request(
            port,
            "GET",
            "/",
            &[("Host", "127.0.0.1:1"), ("Host", "rebind.example")],
        );
        assert!(response.starts_with("HTTP/1.1 400"), "{response}");
        server.stop();
    }

    #[test]
    fn viewer_accepts_only_get_and_head() {
        let (_root, mut server) = test_server();
        let port = server.port();
        let head = http_request(port, "HEAD", "/index.html", &[]);
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        assert!(!head.contains("<html>"), "{head}");
        let rejected = http_request(port, "POST", "/index.html", &[]);
        assert!(rejected.starts_with("HTTP/1.1 405"), "{rejected}");
        assert!(rejected.contains("Allow: GET, HEAD"), "{rejected}");
        server.stop();
    }

    #[test]
    fn viewer_sends_safety_headers_and_a_validator() {
        let (_root, mut server) = test_server();
        let port = server.port();
        let response = http_get(port, "/index.html");
        assert!(
            response.contains("X-Content-Type-Options: nosniff"),
            "{response}"
        );
        assert!(response.contains("X-Frame-Options: DENY"), "{response}");
        assert!(
            response.contains("Content-Security-Policy: frame-ancestors 'none'"),
            "{response}"
        );
        let etag = response
            .lines()
            .find_map(|line| line.strip_prefix("ETag: "))
            .expect("etag");
        let not_modified = http_request(port, "GET", "/index.html", &[("If-None-Match", etag)]);
        assert!(not_modified.starts_with("HTTP/1.1 304"), "{not_modified}");
        server.stop();
    }

    #[test]
    #[expect(clippy::print_stderr, reason = "a skipped test must say so")]
    fn viewer_does_not_follow_a_symlink_that_leaves_the_root() {
        let (root, mut server) = test_server();
        // The traversal rule holds on every platform, without a symlink.
        let traversal = http_get(server.port(), "/../secret.txt");
        assert!(traversal.starts_with("HTTP/1.1 404"), "{traversal}");
        let link = root.path().join("public").join("leak.txt");
        if std::os::windows::fs::symlink_file(root.path().join("secret.txt"), &link).is_err() {
            eprintln!("skipped: cannot create a symlink without developer mode");
            server.stop();
            return;
        }
        let response = http_get(server.port(), "/leak.txt");
        assert!(response.starts_with("HTTP/1.1 404"), "{response}");
        server.stop();
    }

    #[test]
    fn stop_does_not_wait_for_a_silent_client() {
        let (_root, mut server) = test_server();
        let port = server.port();
        // A client that sends no request holds one worker in the read.
        let silent = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        std::thread::sleep(std::time::Duration::from_millis(50));
        let started = std::time::Instant::now();
        server.stop();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        drop(silent);
    }

    #[test]
    fn only_hashed_names_cache_immutably() {
        // Synthetic Vite-style names; the hash is the last eight characters.
        for hashed in [
            "/assets/index-C353Utdd.js",
            "/assets/index-DUUCn21n.css",
            "/assets/replay.worker-nQ0KqU1D.js",
            "/assets/draco_wasm_wrapper-fZCQGLGb.js",
            "/assets/draco_decoder-Z1_iN-Ht.wasm",
        ] {
            assert!(is_content_hashed(hashed), "{hashed} carries a hash");
            assert_eq!(cache_control(hashed), "public, max-age=31536000, immutable");
        }
        for plain in [
            "/",
            "/index.html",
            "/favicon.ico",
            "/app.js",
            "/assets/models/player.glb",
            "/assets/models/player-20240101.glb",
            "/assets/draco/decoder-B3nQ9.js?query=1",
            "/assets/site.webmanifest",
        ] {
            assert!(!is_content_hashed(plain), "{plain} has no hash");
            assert_eq!(cache_control(plain), "no-cache");
        }
    }

    #[test]
    fn multibyte_names_are_not_hashed() {
        for plain in ["/éabcdefg.js", "/ééé.css", "/日本.js"] {
            assert!(!is_content_hashed(plain), "{plain}");
        }
    }

    #[test]
    fn log_target_keeps_a_bounded_prefix() {
        let long = "a".repeat(300);
        assert_eq!(log_target(&long).len(), 120);
        assert_eq!(log_target("/index.html"), "/index.html");
        let multibyte = "é".repeat(200);
        assert_eq!(log_target(&multibyte).chars().count(), 120);
    }

    #[test]
    fn parse_request_stops_at_the_end_of_the_headers() {
        let request = super::parse_request(
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:1\r\n\r\nIf-None-Match: \"body\"\r\nHost: rebind.example\r\n",
        )
        .expect("parse request");
        assert_eq!(request.host.as_deref(), Some("127.0.0.1:1"));
        assert!(request.if_none_match.is_none(), "the body is not a header");
    }

    #[test]
    fn parse_request_rejects_duplicate_host_headers() {
        assert!(
            super::parse_request("GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n").is_none(),
            "two Host headers are ambiguous"
        );
        assert!(super::parse_request("GET / HTTP/1.1\r\nHost: a\r\n\r\n").is_some());
    }
}
