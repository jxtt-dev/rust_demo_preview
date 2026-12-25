//! Local HTTP server for the replay viewer.
//!
//! Serves the downloaded viewer assets first, then the built viewer files.
//! Requests below `/api/` play demos from memory; see [`api`]. Requests below
//! `/local/` read models of an installed game; see [`local`]. Accepts only a
//! loopback `Host`, `Origin`, and `Sec-Fetch-Site`, and only GET and HEAD for
//! files. Every connection has its own thread, so a slow client
//! cannot hold up another one, and every wait on a client ends at `stop`.

mod api;
mod connections;
mod http;
mod local;

use std::borrow::Cow;
use std::fs::File;
use std::io::{self, Read};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, UNIX_EPOCH};

use demo_parser_assets::LocalSource;

use crate::live::LiveSessions;
use connections::{Connection, Connections};
use http::{Method, Outcome, Received, Request, read_request, write_head, write_status};

/// Wait before an accept retry after a transient socket error.
const ACCEPT_RETRY: Duration = Duration::from_millis(50);

/// Wait for the wake connection that ends the accept loop.
const WAKE_TIMEOUT: Duration = Duration::from_millis(500);

/// Wait for the request threads after `stop`.
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// Longest read of a request body that no one wanted.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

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
    live: Arc<LiveSessions>,
    local: Arc<LocalSource>,
    running: Option<Running>,
}

/// Threads and sockets of a started server.
struct Running {
    connections: Arc<Connections>,
    accept: JoinHandle<()>,
}

/// What every request thread needs.
struct Site {
    roots: ViewerRoots,
    hosts: AllowedHosts,
    log: ViewerLog,
    live: Arc<LiveSessions>,
    local: Arc<LocalSource>,
}

impl ViewerServer {
    /// Build a server. `port` may be zero to bind a free port.
    pub(crate) fn new(
        public_dir: PathBuf,
        dist_dir: PathBuf,
        port: u16,
        log: ViewerLog,
        live: Arc<LiveSessions>,
    ) -> Self {
        Self {
            public_dir,
            dist_dir,
            port,
            log,
            live,
            local: Arc::default(),
            running: None,
        }
    }

    /// Serve the models of this game folder too.
    pub(crate) fn with_local(mut self, local: Arc<LocalSource>) -> Self {
        self.local = local;
        self
    }

    /// Bind the port and start to accept requests.
    pub(crate) fn start(&mut self) -> io::Result<()> {
        if self.running.is_some() {
            return Err(io::Error::other("viewer server is already running"));
        }
        let listener = TcpListener::bind(("127.0.0.1", self.port))?;
        self.port = listener.local_addr()?.port();
        let site = Arc::new(Site {
            roots: ViewerRoots::new(self.public_dir.clone(), self.dist_dir.clone()),
            hosts: AllowedHosts { port: self.port },
            log: self.log.clone(),
            live: Arc::clone(&self.live),
            local: Arc::clone(&self.local),
        });
        // The page asks for this first. It takes a moment to make.
        let local = Arc::clone(&self.local);
        std::thread::spawn(move || local.catalog().map(drop));
        let connections = Arc::new(Connections::default());
        let accepted = Arc::clone(&connections);
        let accept = std::thread::spawn(move || accept_loop(&listener, &site, &accepted));
        self.running = Some(Running {
            connections,
            accept,
        });
        self.log.push(format!("Viewer started at {}", self.url()));
        Ok(())
    }

    /// Stop the server. Safe to call when the server is stopped.
    ///
    /// Neither a silent client nor a paused download can hold the Stop action.
    pub(crate) fn stop(&mut self) {
        let Some(Running {
            connections,
            accept,
        }) = self.running.take()
        else {
            return;
        };
        connections.stop();
        // This connection wakes the `accept` call. A failure only means that
        // the loop already left it.
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let _ = TcpStream::connect_timeout(&addr, WAKE_TIMEOUT);
        // A panic in the accept thread does not stop the shutdown.
        let _ = accept.join();
        connections.wait_until_empty(STOP_TIMEOUT);
        self.live.clear();
        self.local.close();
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

    /// True while the server accepts requests.
    #[must_use]
    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }
}

impl Drop for ViewerServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Accept connections until the server stops, each on its own thread.
fn accept_loop(listener: &TcpListener, site: &Arc<Site>, connections: &Arc<Connections>) {
    while connections.wait_for_slot() {
        match listener.accept() {
            Ok((stream, _)) => {
                let connection = match connections.register(stream) {
                    Ok(Some(connection)) => connection,
                    // This is the wake connection of `stop`.
                    Ok(None) => return,
                    // The client is gone already.
                    Err(_) => continue,
                };
                let site = Arc::clone(site);
                // A refused thread drops the connection, which closes it.
                let _ = std::thread::Builder::new()
                    .name("viewer request".to_owned())
                    .spawn(move || serve_connection(&connection, &site));
            }
            // A reset connection is not a reason to stop the server.
            Err(_) => std::thread::sleep(ACCEPT_RETRY),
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
fn serve_connection(connection: &Connection, site: &Site) {
    let request = match read_request(connection) {
        Received::Request(request) => request,
        // Browsers open spare connections and close them unused.
        Received::Nothing => return,
        Received::Malformed => {
            write_status(connection, 400, &[]);
            site.log.push("malformed request 400".to_owned());
            return;
        }
    };
    let Outcome { status, complete } = respond(connection, &request, site);
    if status != 200 && request.content_length.is_some_and(|length| length > 0) {
        connection.drain(DRAIN_TIMEOUT);
    }
    site.log.push(format!(
        "{} {} {status}{}",
        request.method.as_str(),
        log_target(&request.target),
        if complete { "" } else { " aborted" }
    ));
}

/// Short form of a request target for the log.
fn log_target(target: &str) -> &str {
    match target.char_indices().nth(MAX_LOG_TARGET) {
        Some((index, _)) => &target[..index],
        None => target,
    }
}

/// Answer one parsed request and return the result for the log.
fn respond(connection: &Connection, request: &Request, site: &Site) -> Outcome {
    let Site { roots, hosts, .. } = site;
    if !hosts.allows(request.host.as_deref())
        || !hosts.allows_origin(request.origin.as_deref())
        || !AllowedHosts::allows_fetch_site(request.fetch_site.as_deref())
    {
        return write_status(connection, 403, &[]);
    }
    if request.target.starts_with(api::PREFIX) {
        return api::respond(connection, request, &site.live);
    }
    if !matches!(request.method, Method::Get | Method::Head) {
        return write_status(connection, 405, ALLOWED_METHODS);
    }
    if request.target.starts_with(local::PREFIX) {
        return local::respond(connection, request, &site.local);
    }
    let Some(path) = roots.resolve(&request.target) else {
        return write_status(connection, 404, &[]);
    };
    let Ok(file) = File::open(&path) else {
        return write_status(connection, 404, &[]);
    };
    let Ok(metadata) = file.metadata() else {
        return write_status(connection, 404, &[]);
    };
    let etag = etag(&metadata);
    if request
        .if_none_match
        .as_deref()
        .is_some_and(|value| matches_etag(value, &etag))
    {
        return write_status(connection, 304, &[("ETag", etag.as_str())]);
    }
    write_file(connection, file, metadata.len(), &path, request, &etag)
}

/// Stream one file and return the result for the log.
fn write_file(
    connection: &Connection,
    file: File,
    length: u64,
    path: &Path,
    request: &Request,
    etag: &str,
) -> Outcome {
    let headers = [
        ("Content-Type", mime_type(path)),
        ("Cache-Control", cache_control(&request.target)),
        ("ETag", etag),
    ];
    let sent = write_head(connection, 200, &headers, Some(length)).and_then(|()| {
        if request.method == Method::Head {
            return Ok(());
        }
        // Keep the body within the announced length even if the file grows.
        let mut reader = file.take(length);
        let mut buffer = vec![0_u8; CHUNK_BYTES];
        let mut left = length;
        while left > 0 {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                // The file shrank, so the body is short of its length.
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            connection.write_all(&buffer[..read])?;
            left -= read as u64;
        }
        Ok(())
    });
    Outcome {
        status: 200,
        complete: sent.is_ok(),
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
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::{
        LiveSessions, ViewerLog, ViewerServer, cache_control, is_content_hashed, log_target,
    };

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
        logged_server(ViewerLog::new(|_| {}))
    }

    fn logged_server(log: ViewerLog) -> (tempfile::TempDir, ViewerServer) {
        let root = tempfile::tempdir().expect("root dir");
        let public = root.path().join("public");
        let dist = root.path().join("dist");
        std::fs::create_dir_all(public.join("sub")).expect("sub folder");
        std::fs::create_dir_all(&dist).expect("dist folder");
        std::fs::write(public.join("index.html"), b"<html>page</html>").expect("page");
        std::fs::write(public.join("sub").join("model.glb"), b"model").expect("model");
        std::fs::write(root.path().join("secret.txt"), b"secret").expect("secret file");
        std::fs::create_dir(root.path().join("demos")).expect("demo folder");
        let live = LiveSessions::new(
            root.path().join("demos"),
            demo_parser_assets::map::MapSettings::default(),
        );
        let live = Arc::new(live);
        let mut server = ViewerServer::new(public, dist, 0, log, live);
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
    fn local_models_are_absent_without_a_game_folder() {
        let (_root, mut server) = test_server();
        let port = server.port();
        for target in [
            "/local/catalog.json",
            "/local/model/assets/box?level=1",
            "/local/texture/00s?limit=256",
            "/local/%2e%2e/secret.txt",
        ] {
            let response = http_get(port, target);
            assert!(response.starts_with("HTTP/1.1 404"), "{target}: {response}");
            assert!(
                response.contains("Cache-Control: no-store"),
                "{target}: {response}"
            );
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

    /// Log sink that a test can read, and its lines.
    fn log_lines() -> (ViewerLog, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&lines);
        let log = ViewerLog::new(move |line| sink.lock().expect("log lock").push(line));
        (log, lines)
    }

    /// Open a request and leave its response unread.
    fn paused_download(port: u16, target: &str) -> TcpStream {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        write!(
            stream,
            "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
        )
        .expect("request");
        stream
    }

    /// File that is larger than the socket buffers of both sides.
    fn write_large_file(root: &tempfile::TempDir) -> Vec<u8> {
        let bytes: Vec<u8> = (0..16 * 1024 * 1024_u32)
            .map(|n| n.to_le_bytes()[1])
            .collect();
        std::fs::write(root.path().join("public").join("large.glb"), &bytes).expect("large file");
        bytes
    }

    #[test]
    fn a_download_survives_a_paused_receiver() {
        let (log, lines) = log_lines();
        let (root, mut server) = logged_server(log);
        let bytes = write_large_file(&root);
        let mut stream = paused_download(server.port(), "/large.glb");
        std::thread::sleep(Duration::from_secs(3));
        let mut response = Vec::new();
        stream.read_to_end(&mut response).expect("whole response");
        let body = response.len() - bytes.len();
        assert!(response[body..] == bytes, "the body is complete");
        server.stop();
        let lines = lines.lock().expect("log lock");
        assert_eq!(lines.last().expect("line"), "GET /large.glb 200");
    }

    #[test]
    fn stop_does_not_wait_for_a_paused_download() {
        let (log, lines) = log_lines();
        let (root, mut server) = logged_server(log);
        write_large_file(&root);
        let paused = paused_download(server.port(), "/large.glb");
        std::thread::sleep(Duration::from_millis(300));
        let started = Instant::now();
        server.stop();
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        let lines = lines.lock().expect("log lock");
        assert_eq!(lines.last().expect("line"), "GET /large.glb 200 aborted");
        drop(paused);
    }

    #[test]
    fn silent_connections_block_nothing_and_leave_no_log() {
        let (log, lines) = log_lines();
        let (_root, mut server) = logged_server(log);
        let silent: Vec<TcpStream> = (0..20)
            .map(|_| TcpStream::connect(("127.0.0.1", server.port())).expect("connect"))
            .collect();
        std::thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        assert!(http_get(server.port(), "/").starts_with("HTTP/1.1 200"));
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        let started = Instant::now();
        server.stop();
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        drop(silent);
        let lines = lines.lock().expect("log lock");
        assert_eq!(lines[1..], ["GET / 200"]);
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
}
