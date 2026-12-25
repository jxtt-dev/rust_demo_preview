//! Map lookup: explicit path, cache, map folders, game installs, download.
//!
//! [`resolve`] returns the local map file of a demo and how sure the match is,
//! or the reason why there is none. A map from a folder is used in place.
//!
//! Downloaded map bytes are untrusted. The URL comes from the demo header, the
//! server is not authenticated, and the decoder treats the bytes as hostile
//! input. The downloader rejects any host that resolves to a blocked address,
//! follows each redirect through the same check, checks the claimed byte count,
//! and records a SHA-256 sidecar next to the map.

mod ground;
mod keep;
mod library;

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use demo_parser_core::demo::Header;
use demo_parser_core::fsutil::{persist_temporary, temporary_file_in, write_atomic};
use demo_parser_core::limits::MAX_MAP_BYTES;
use demo_parser_core::terrain::{MapError, map_key};
use reqwest::Url;
use reqwest::blocking::Response;
use reqwest::header::LOCATION;
use reqwest::redirect::Policy;
use sha2::{Digest as _, Sha256};

use crate::http::{
    MAX_ATTEMPTS, MAX_REDIRECTS, RETRY_DELAY, USER_AGENT, client_builder, hex_encode,
};

/// Request timeout for a map download. A map can be 256 MiB.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_mins(15);
/// Read buffer for a map download.
const READ_BYTES: usize = 1024 * 1024;
/// Suffix of the sidecar that records the digest, length, and mtime of a cached map.
const SIDECAR_SUFFIX: &str = ".sha256";

pub use ground::{Recording, rebuild_terrain};
pub use keep::{keep_copy, kept_maps, needs_copy};
pub use library::MapLibrary;

/// Where [`resolve`] looks for a map.
#[derive(Debug, Clone, Default)]
pub struct MapSettings {
    /// Map file that the user named. It is used without any lookup.
    pub map_path: Option<PathBuf>,
    /// Folder for downloaded and copied maps and the folder index.
    pub cache_dir: Option<PathBuf>,
    /// Folders with map files. They are read, never written.
    pub maps_dirs: Vec<PathBuf>,
    /// `maps` folder next to the demo folder; [`MapSettings::for_demo`] sets it.
    pub demo_maps_dir: Option<PathBuf>,
    /// Also search the map folders of installed Rust clients.
    pub detect_installs: bool,
    /// Download the map from the URL in the demo header as the last step.
    pub allow_download: bool,
    /// Copy an exact map of the game into the cache; see [`keep_copy`].
    pub keep_copies: bool,
}

impl MapSettings {
    /// Settings for one demo: with install detection on, the `maps` folder
    /// next to the demo folder is also searched.
    #[must_use]
    pub fn for_demo(&self, demo: &Path) -> Self {
        let mut settings = self.clone();
        settings.demo_maps_dir = settings
            .detect_installs
            .then(|| sibling_maps_dir(demo))
            .flatten()
            .filter(|maps| !settings.maps_dirs.contains(maps));
        settings
    }
}

/// Where a map came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MapSource {
    /// The user named the file.
    Explicit,
    /// The map cache holds the file.
    Cache,
    /// A map folder from the settings holds the file.
    Folder,
    /// The `maps` folder next to the demo folder holds the file.
    DemoFolder,
    /// An installed Rust client holds the file.
    GameInstall,
    /// The file was downloaded now.
    Download,
}

impl MapSource {
    /// Stable name for JSON output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Explicit => "explicit",
            Self::Cache => "cache",
            Self::Folder => "folder",
            Self::DemoFolder => "demo-folder",
            Self::GameInstall => "game",
            Self::Download => "download",
        }
    }
}

/// How sure it is that a file is the map of the demo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MapProof {
    /// The object checksum equals the checksum in the demo header.
    Checksum,
    /// The file name and the world size fit.
    Name,
    /// The checksum is missing or differs; the file was named by the user or
    /// came from the URL in the header.
    Unverified,
}

impl MapProof {
    /// Stable name for JSON output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Checksum => "checksum",
            Self::Name => "name",
            Self::Unverified => "unverified",
        }
    }
}

/// A local map file for a demo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedMap {
    /// Map file. It can lie in a game folder, so never write to it.
    pub path: PathBuf,
    /// Where the file came from.
    pub source: MapSource,
    /// How sure the match is.
    pub proof: MapProof,
}

/// Map download and cache failures.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum MapFetchError {
    /// The map bytes or the local cached file are invalid.
    #[error(transparent)]
    Map(#[from] MapError),
    /// No local file is the map of the demo, and no download was allowed.
    #[error("{0}")]
    NotFound(String),
    /// The HTTP request failed or the server refused it.
    #[error("map download failed: {message}")]
    Http {
        /// Failure detail, including the status when the server sent one.
        message: String,
        /// HTTP status, when the server sent one.
        status: Option<u16>,
        /// Pause that the server requested, when it sent one.
        retry_after: Option<Duration>,
    },
    /// The download or one body read exceeded its deadline.
    #[error("map download timed out")]
    Timeout,
}

impl MapFetchError {
    /// True when a new attempt can succeed.
    fn is_retryable(&self) -> bool {
        match self {
            Self::Map(MapError::Io(_)) | Self::Timeout => true,
            Self::Map(_) | Self::NotFound(_) => false,
            Self::Http { status, .. } => status.is_none_or(|status| {
                status == 403 || status == 408 || status == 429 || (500..600).contains(&status)
            }),
        }
    }

    fn http(message: impl Into<String>) -> Self {
        Self::Http {
            message: message.into(),
            status: None,
            retry_after: None,
        }
    }
}

fn blocked_v4(address: Ipv4Addr) -> bool {
    let octets = address.octets();
    address.is_loopback()
        || address.is_private()
        || address.is_link_local()
        || address.is_unspecified()
        || address.is_multicast()
        || address.is_broadcast()
        // 0.0.0.0/8, "this network".
        || octets[0] == 0
        // 100.64.0.0/10, carrier-grade NAT.
        || (octets[0] == 100 && (64..=127).contains(&octets[1]))
}

/// IPv4 address held in two IPv6 segments.
fn embedded_v4(high: u16, low: u16) -> Ipv4Addr {
    let [high_hi, high_lo] = high.to_be_bytes();
    let [low_hi, low_lo] = low.to_be_bytes();
    Ipv4Addr::new(high_hi, high_lo, low_hi, low_lo)
}

/// True for IPv6 forms that embed an IPv4 address: mapped, NAT64, or 6to4.
fn blocked_v6(address: Ipv6Addr) -> bool {
    let segments = address.segments();
    address.is_loopback()
        || address.is_unspecified()
        || address.is_multicast()
        || address.is_unicast_link_local()
        // fc00::/7, unique local.
        || (segments[0] & 0xfe00) == 0xfc00
        // ::ffff:a.b.c.d, IPv4-mapped.
        || address.to_ipv4_mapped().is_some_and(blocked_v4)
        // ::a.b.c.d, IPv4-compatible. Deprecated, so the whole form is blocked.
        || segments[..6].iter().all(|&segment| segment == 0)
        // 64:ff9b::/96, NAT64.
        || (segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0]
            && blocked_v4(embedded_v4(segments[6], segments[7])))
        // 2002::/16, 6to4.
        || (segments[0] == 0x2002 && blocked_v4(embedded_v4(segments[1], segments[2])))
}

/// True for an address that must not be contacted.
///
/// This covers loopback, private, link-local, carrier-grade NAT, multicast,
/// broadcast, unspecified, and IPv4 tunnel forms that hide another address.
fn blocked_ip(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => blocked_v4(v4),
        IpAddr::V6(v6) => blocked_v6(v6),
    }
}

fn blocked_host_error() -> MapFetchError {
    MapError::Source("map URL names a blocked address").into()
}

/// Resolve a host name, reject it when any address is blocked, and return the
/// first address to pin the connection to.
fn check_resolved_host(host: &str, port: u16) -> Result<SocketAddr, MapFetchError> {
    let addresses: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|error| MapFetchError::http(format!("cannot resolve map host {host}: {error}")))?
        .collect();
    if addresses.iter().any(|address| blocked_ip(address.ip())) {
        return Err(blocked_host_error());
    }
    addresses.first().copied().ok_or_else(blocked_host_error)
}

/// Check that a map URL uses HTTP(S), has a host, carries no credentials, and
/// names only allowed addresses.
///
/// Names are resolved when `resolve_names` is true, and the first address is
/// returned so the caller can pin the connection to it. Local names are always
/// rejected.
fn check_map_url(url: &Url, resolve_names: bool) -> Result<Option<SocketAddr>, MapFetchError> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(MapError::Source("map download requires an HTTP or HTTPS URL").into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(MapError::Source("map URL must not contain credentials").into());
    }
    let Some(raw_host) = url.host_str() else {
        return Err(MapError::Source("map URL has no host").into());
    };
    let host = raw_host.trim_start_matches('[').trim_end_matches(']');
    match host.parse::<IpAddr>() {
        Ok(address) if blocked_ip(address) => Err(blocked_host_error()),
        Ok(_) => Ok(None),
        Err(_) => {
            let name = host.to_ascii_lowercase();
            if name == "localhost" || name.ends_with(".localhost") {
                return Err(blocked_host_error());
            }
            if resolve_names {
                check_resolved_host(host, url.port_or_known_default().unwrap_or(80)).map(Some)
            } else {
                Ok(None)
            }
        }
    }
}

/// Send one GET with the host check and a pinned address.
///
/// The client follows no redirects and uses no proxy, so every hop runs this
/// check and resolves the name again.
fn send_hop(url: &Url) -> Result<Response, MapFetchError> {
    let pinned = check_map_url(url, true)?;
    let mut builder = client_builder(DOWNLOAD_TIMEOUT)
        .redirect(Policy::none())
        .no_proxy();
    // Pin the resolved address so a second DNS answer cannot point elsewhere.
    if let (Some(address), Some(host)) = (pinned, url.host_str()) {
        builder = builder.resolve(host.trim_start_matches('[').trim_end_matches(']'), address);
    }
    let client = builder
        .build()
        .map_err(|error| MapFetchError::http(error.to_string()))?;
    client
        .get(url.clone())
        .header("User-Agent", USER_AGENT)
        .send()
        .map_err(|error| {
            if error.is_timeout() {
                MapFetchError::Timeout
            } else {
                MapFetchError::http(error.to_string())
            }
        })
}

/// Resolve one `Location` header against the current hop.
fn next_redirect(current: &Url, location: &str) -> Result<Url, MapFetchError> {
    current
        .join(location)
        .map_err(|error| MapFetchError::http(format!("bad map redirect URL: {error}")))
}

fn parent_dir(path: &Path) -> PathBuf {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

fn sidecar_path(map: &Path) -> PathBuf {
    let mut name = map.as_os_str().to_owned();
    name.push(SIDECAR_SUFFIX);
    PathBuf::from(name)
}

fn write_sidecar(map: &Path, digest: &str, length: u64) -> Result<(), MapFetchError> {
    let mtime = std::fs::metadata(map)
        .ok()
        .as_ref()
        .and_then(mtime_nanos)
        .unwrap_or(0);
    let text = format!("{digest} {length} {mtime}\n");
    write_atomic(&sidecar_path(map), text.as_bytes())
        .map_err(MapError::from)
        .map_err(MapFetchError::from)
}

/// Modification time as nanoseconds since the Unix epoch.
fn mtime_nanos(metadata: &std::fs::Metadata) -> Option<u128> {
    metadata
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|since| since.as_nanos())
}

/// Read a sidecar as its digest, byte count, and mtime. A missing or malformed
/// sidecar is `None`.
fn read_sidecar(map: &Path) -> Option<(String, u64, u128)> {
    let text = std::fs::read_to_string(sidecar_path(map)).ok()?;
    let mut parts = text.trim_end().split(' ');
    let digest = parts.next()?.to_owned();
    let length = parts.next()?.parse().ok()?;
    let mtime = parts.next()?.parse().ok()?;
    Some((digest, length, mtime))
}

/// True when the cached map matches its sidecar digest, length, and mtime.
///
/// A matching length and mtime skip the full hash. A cached file whose mtime
/// changed is hashed before it is accepted.
pub fn cached_map_is_valid(map: &Path) -> Result<bool, MapFetchError> {
    let Some((digest, length, recorded_mtime)) = read_sidecar(map) else {
        return Ok(false);
    };
    let metadata = std::fs::metadata(map).map_err(MapError::from)?;
    if metadata.len() != length {
        return Ok(false);
    }
    if mtime_nanos(&metadata).is_some_and(|mtime| mtime == recorded_mtime) {
        return Ok(true);
    }
    Ok(file_digest(map)? == digest)
}

/// SHA-256 hex digest of a file.
fn file_digest(path: &Path) -> Result<String, MapFetchError> {
    let file = std::fs::File::open(path).map_err(MapError::from)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut std::io::BufReader::new(file), &mut hasher).map_err(MapError::from)?;
    Ok(hex_encode(&hasher.finalize()))
}

/// Copy a map body, enforce the size cap, and return the byte count and the
/// SHA-256 hex digest of the bytes.
///
/// A body that does not match the claimed `Content-Length` is a failed download.
fn copy_map_body(
    reader: &mut impl Read,
    writer: &mut impl Write,
    claimed: Option<u64>,
) -> Result<(u64, String), MapFetchError> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; READ_BYTES];
    let mut total: u64 = 0;
    loop {
        let count = reader.read(&mut buffer).map_err(MapError::from)?;
        if count == 0 {
            break;
        }
        total = total.saturating_add(count as u64);
        if total > MAX_MAP_BYTES {
            return Err(MapError::Limit {
                what: "map download size",
                value: total,
                limit: MAX_MAP_BYTES,
            }
            .into());
        }
        let chunk = buffer
            .get(..count)
            .expect("read returns at most the buffer length");
        hasher.update(chunk);
        writer.write_all(chunk).map_err(MapError::from)?;
    }
    if let Some(claimed) = claimed
        && claimed != total
    {
        let message = if total < claimed {
            format!("map download is truncated: {total} of {claimed} bytes")
        } else {
            format!("map download is longer than claimed: {total} of {claimed} bytes")
        };
        return Err(MapFetchError::http(message));
    }
    Ok((total, hex_encode(&hasher.finalize())))
}

/// Download a map with byte, scheme, and host checks, then publish it with its
/// sidecar.
///
/// Every redirect hop runs the full check and pins its own resolved address.
/// A transient status or connection failure restarts the download under the
/// same bounded retry policy as the asset download.
fn download_map(url: &str, destination: &Path) -> Result<(), MapFetchError> {
    let url =
        Url::parse(url).map_err(|error| MapFetchError::http(format!("bad map URL: {error}")))?;
    let parent = parent_dir(destination);
    std::fs::create_dir_all(&parent).map_err(MapError::from)?;
    let mut attempt = 1_u32;
    loop {
        match download_attempt(&url, destination, &parent) {
            Ok(()) => return Ok(()),
            Err(error) if attempt < MAX_ATTEMPTS && error.is_retryable() => {
                let pause = match &error {
                    MapFetchError::Http {
                        retry_after: Some(pause),
                        ..
                    } => *pause,
                    _ => RETRY_DELAY * attempt,
                };
                std::thread::sleep(pause);
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Message for a refused status that names the URL that failed.
fn status_message(url: &Url, status: reqwest::StatusCode) -> String {
    format!("HTTP {status} for {url}")
}

fn download_attempt(url: &Url, destination: &Path, parent: &Path) -> Result<(), MapFetchError> {
    let mut url = url.clone();
    let mut redirects = 0_usize;
    let mut response = loop {
        let response = send_hop(&url)?;
        if !response.status().is_redirection() {
            break response;
        }
        if redirects >= MAX_REDIRECTS {
            return Err(MapFetchError::http("too many map redirects"));
        }
        let location = response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| MapFetchError::http("map redirect has no Location header"))?;
        url = next_redirect(&url, location)?;
        redirects += 1;
    };
    let status = response.status();
    if !status.is_success() {
        return Err(MapFetchError::Http {
            message: status_message(&url, status),
            status: Some(status.as_u16()),
            retry_after: crate::http::retry_after(response.headers()),
        });
    }
    let claimed = response.content_length();
    if let Some(length) = claimed.filter(|length| *length > MAX_MAP_BYTES) {
        return Err(MapError::Limit {
            what: "map response size",
            value: length,
            limit: MAX_MAP_BYTES,
        }
        .into());
    }
    let mut temporary = temporary_file_in(parent).map_err(MapError::from)?;
    let (total, digest) = copy_map_body(&mut response, &mut temporary, claimed)?;
    temporary.flush().map_err(MapError::from)?;
    temporary.as_file().sync_all().map_err(MapError::from)?;
    persist_temporary(temporary, destination).map_err(|inner| {
        let kind = inner.kind();
        MapError::from(std::io::Error::new(
            kind,
            format!(
                "failed to persist temporary file for {}: {inner}",
                destination.display()
            ),
        ))
    })?;
    write_sidecar(destination, &digest, total)
}

/// True when the object checksum of a file equals the header checksum.
fn has_header_checksum(library: &mut MapLibrary, header: &Header, map: &Path) -> bool {
    header.checksum.as_deref().is_some_and(|checksum| {
        library
            .identify_path(map)
            .is_some_and(|identity| identity.matches_checksum(checksum))
    })
}

fn proof(library: &mut MapLibrary, header: &Header, map: &Path) -> MapProof {
    if has_header_checksum(library, header, map) {
        MapProof::Checksum
    } else {
        MapProof::Unverified
    }
}

/// File that the cache uses for the map of a demo.
fn cache_path(header: &Header, settings: &MapSettings) -> Option<PathBuf> {
    let dir = settings.cache_dir.as_ref()?;
    Some(dir.join(format!("{}.map", map_key(header))))
}

/// Check the cached file.
///
/// A file without a sidecar was copied there by hand. It counts when its
/// object checksum is the one in the header, and it gets a sidecar.
fn cached_map(
    header: &Header,
    path: &Path,
    library: &mut MapLibrary,
) -> Result<Option<ResolvedMap>, MapFetchError> {
    if !path.is_file() {
        return Ok(None);
    }
    if !cached_map_is_valid(path)? {
        if read_sidecar(path).is_some() || !has_header_checksum(library, header, path) {
            return Ok(None);
        }
        let length = std::fs::metadata(path).map_err(MapError::from)?.len();
        write_sidecar(path, &file_digest(path)?, length)?;
    }
    Ok(Some(ResolvedMap {
        path: path.to_path_buf(),
        source: MapSource::Cache,
        proof: proof(library, header, path),
    }))
}

/// Find the local map of a demo without a download.
///
/// The order is the explicit path, the cache, the map folders, and the game
/// installs. A cached file whose checksum differs from the header gives way to
/// a proven file from a folder.
///
/// Use one [`MapLibrary`] for many demos; it lists the folders once.
pub fn locate(
    header: &Header,
    settings: &MapSettings,
    library: &mut MapLibrary,
) -> Result<Option<ResolvedMap>, MapFetchError> {
    if let Some(path) = &settings.map_path {
        return Ok(Some(ResolvedMap {
            path: path.clone(),
            source: MapSource::Explicit,
            proof: proof(library, header, path),
        }));
    }
    let cached = match cache_path(header, settings) {
        Some(path) => cached_map(header, &path, library)?,
        None => None,
    };
    let result = match cached {
        Some(map) if map.proof == MapProof::Checksum => Some(map),
        cached => library
            .find(header)
            .filter(|map| cached.is_none() || map.proof == MapProof::Checksum)
            .or(cached),
    };
    library.save();
    Ok(result)
}

/// Resolve the map of a demo: a local file, or an opt-in download.
///
/// # Errors
///
/// Returns the reason when no file was found, the download failed, or a file
/// could not be read. A caller can still show the demo without this map.
pub fn resolve(header: &Header, settings: &MapSettings) -> Result<ResolvedMap, MapFetchError> {
    let mut library = MapLibrary::open(settings);
    if let Some(map) = locate(header, settings, &mut library)? {
        return Ok(map);
    }
    let cached = cache_path(header, settings);
    if !settings.allow_download {
        return Err(MapFetchError::NotFound(
            if cached.as_ref().is_some_and(|path| path.is_file()) {
                "the cached map does not match its .sha256 sidecar or the demo; delete the file or allow the download"
                    .to_owned()
            } else {
                format!(
                    "no local file is the map of this demo ({} map folder(s) searched); add a map folder or allow the download",
                    library.folder_count()
                )
            },
        ));
    }
    let Some(target) = cached else {
        return Err(MapError::Source("map download needs an explicit cache directory").into());
    };
    let Some(url) = header.level_url.as_deref().filter(|url| !url.is_empty()) else {
        return Err(MapError::Source("the demo header has no map URL").into());
    };
    download_map(url, &target)?;
    let proof = proof(&mut library, header, &target);
    library.save();
    Ok(ResolvedMap {
        path: target,
        source: MapSource::Download,
        proof,
    })
}

/// `maps` folder next to the folder of a demo.
///
/// The game records to `<Rust>/demos` and keeps its maps in `<Rust>/maps`, so
/// this also finds a copied or moved game folder.
fn sibling_maps_dir(demo: &Path) -> Option<PathBuf> {
    let demo = std::path::absolute(demo).ok()?;
    let maps = demo.parent()?.parent()?.join("maps");
    maps.is_dir().then_some(maps)
}

/// Resolve an explicit path, a cached map, or an opt-in download, without any
/// map folder. [`resolve`] also searches folders and says how sure it is.
pub fn resolve_map(
    header: &Header,
    map_path: Option<&Path>,
    cache_dir: Option<&Path>,
    allow_download: bool,
) -> Result<PathBuf, MapFetchError> {
    let settings = MapSettings {
        map_path: map_path.map(Path::to_path_buf),
        cache_dir: cache_dir.map(Path::to_path_buf),
        allow_download,
        ..MapSettings::default()
    };
    resolve(header, &settings).map(|map| map.path)
}

#[cfg(test)]
mod lookup_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::sha256_hex;

    fn test_header(level_url: &str) -> Header {
        Header {
            version: 3,
            duration_ms: 10,
            level: None,
            level_seed: None,
            level_size: Some(1000),
            checksum: None,
            local_client_id: None,
            level_url: Some(level_url.to_owned()),
            recorded_time: None,
        }
    }

    fn parse(url: &str) -> Url {
        Url::parse(url).expect("test URL")
    }

    #[test]
    fn explicit_path_returns_as_is() {
        let header = test_header("https://example.test/map.map");
        let path =
            resolve_map(&header, Some(Path::new("local.map")), None, false).expect("explicit");
        assert_eq!(path, PathBuf::from("local.map"));
    }

    #[test]
    fn cached_hit_returns_without_download() {
        let dir = tempfile::tempdir().expect("tempdir");
        let header = test_header("https://example.test/map.map");
        let cached = dir.path().join(format!("{}.map", map_key(&header)));
        let data = b"map";
        std::fs::write(&cached, data).expect("write");
        write_sidecar(&cached, &sha256_hex(data), 3).expect("sidecar");
        let path = resolve_map(&header, None, Some(dir.path()), false).expect("cached");
        assert_eq!(path, cached);
    }

    #[test]
    fn unproven_cached_map_without_sidecar_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let header = test_header("https://example.test/map.map");
        let cached = dir.path().join(format!("{}.map", map_key(&header)));
        std::fs::write(&cached, b"map").expect("write");
        let error = resolve_map(&header, None, Some(dir.path()), false).expect_err("no sidecar");
        assert!(error.to_string().contains("sidecar"), "{error}");
    }

    #[test]
    fn cached_map_with_changed_bytes_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let header = test_header("https://example.test/map.map");
        let cached = dir.path().join(format!("{}.map", map_key(&header)));
        std::fs::write(&cached, b"map").expect("write");
        write_sidecar(&cached, &sha256_hex(b"map"), 3).expect("sidecar");
        std::fs::write(&cached, b"tap").expect("overwrite");
        assert!(!cached_map_is_valid(&cached).expect("check"));
    }

    #[test]
    fn miss_without_download_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let header = test_header("https://example.test/map.map");
        let error = resolve_map(&header, None, Some(dir.path()), false).expect_err("miss");
        assert!(error.to_string().contains("add a map folder"), "{error}");
    }

    #[test]
    fn missing_url_names_the_header() {
        let dir = tempfile::tempdir().expect("tempdir");
        let header = test_header("");
        let error = resolve_map(&header, None, Some(dir.path()), true).expect_err("no url");
        assert!(error.to_string().contains("no map URL"), "{error}");
    }

    #[test]
    fn missing_cache_directory_errors() {
        let header = test_header("https://example.test/map.map");
        let error = resolve_map(&header, None, None, true).expect_err("no cache dir");
        assert!(error.to_string().contains("cache directory"), "{error}");
    }

    #[test]
    fn file_url_is_not_read_or_downloaded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("out.map");
        let error = download_map("file:///must-not-read.map", &target).expect_err("scheme");
        assert!(error.to_string().contains("HTTP"), "{error}");
        assert!(!target.exists(), "failed download publishes nothing");
        assert!(!sidecar_path(&target).exists(), "no sidecar without a map");
    }

    #[test]
    fn private_addresses_are_rejected() {
        for url in [
            "http://127.0.0.1/map.map",
            "http://10.1.2.3/map.map",
            "http://172.16.0.1/map.map",
            "http://192.168.1.1/map.map",
            "http://169.254.169.254/map.map",
            "http://0.0.0.0/map.map",
            "http://[::1]/map.map",
            "http://[fe80::1]/map.map",
            "http://[fd00::1]/map.map",
            "http://localhost/map.map",
            "http://game.localhost/map.map",
        ] {
            assert!(
                check_map_url(&parse(url), false).is_err(),
                "{url} must be blocked"
            );
        }
    }

    #[test]
    fn reserved_and_tunnel_addresses_are_blocked() {
        for address in [
            "100.64.0.1",
            "100.127.255.255",
            "224.0.0.1",
            "239.255.255.255",
            "255.255.255.255",
            "0.1.2.3",
            "64:ff9b::7f00:1",
            "64:ff9b::a00:1",
            "2002:7f00:1::1",
            "2002:a00:1::1",
            "::8.8.8.8",
            "::ffff:127.0.0.1",
            "ff02::1",
            "fc00::1",
            "fdff::1",
        ] {
            let address: IpAddr = address.parse().expect("test address");
            assert!(blocked_ip(address), "{address} must be blocked");
        }
        for address in [
            "8.8.8.8",
            "100.63.255.255",
            "100.128.0.0",
            "64:ff9b::808:808",
            "2002:808:808::1",
            "2606:4700:4700::1111",
        ] {
            let address: IpAddr = address.parse().expect("test address");
            assert!(!blocked_ip(address), "{address} must be accepted");
        }
    }

    #[test]
    fn redirect_targets_run_the_full_host_check() {
        let current = parse("https://example.test/map.map");
        for location in [
            "http://127.0.0.1/map.map",
            "http://[::1]/map.map",
            "http://169.254.169.254/latest/meta-data",
            "http://0.0.0.0/map.map",
            "file:///etc/passwd",
            "http://user:secret@example.test/map.map",
        ] {
            let next = next_redirect(&current, location).expect("join redirect");
            assert!(
                check_map_url(&next, true).is_err(),
                "{location} must be blocked"
            );
        }
        let next = next_redirect(&current, "/other.map").expect("relative redirect");
        assert_eq!(next.as_str(), "https://example.test/other.map");
        assert!(check_map_url(&next, false).is_ok());
    }

    #[test]
    fn allowed_urls_are_accepted() {
        for url in [
            "https://example.test/map.map",
            "http://93.184.216.34/map.map",
            "https://[2606:4700:4700::1111]/map.map",
        ] {
            assert!(
                check_map_url(&parse(url), false).is_ok(),
                "{url} must be accepted"
            );
        }
    }

    #[test]
    fn truncated_body_is_rejected() {
        let mut body = std::io::Cursor::new(vec![0_u8; 3]);
        let mut out = Vec::new();
        let error = copy_map_body(&mut body, &mut out, Some(5)).expect_err("short body");
        assert!(error.to_string().contains("truncated"), "{error}");
    }

    #[test]
    fn complete_body_is_hashed() {
        let data = b"map";
        let mut body = std::io::Cursor::new(data.to_vec());
        let mut out = Vec::new();
        let (total, digest) = copy_map_body(&mut body, &mut out, Some(3)).expect("complete body");
        assert_eq!(total, 3);
        assert_eq!(digest, sha256_hex(data));
        assert_eq!(out, data);
        copy_map_body(
            &mut std::io::Cursor::new(data.to_vec()),
            &mut Vec::new(),
            None,
        )
        .expect("a body without a claimed length is accepted");
    }

    #[test]
    fn body_longer_than_claimed_is_rejected() {
        let mut body = std::io::Cursor::new(b"map".to_vec());
        let mut out = Vec::new();
        let error = copy_map_body(&mut body, &mut out, Some(2)).expect_err("long body");
        assert!(error.to_string().contains("longer than claimed"), "{error}");
    }

    #[test]
    fn refused_status_names_the_url() {
        let url = parse("https://example.test/maps/level.map");
        let message = status_message(&url, reqwest::StatusCode::NOT_FOUND);
        assert!(message.contains("404"), "{message}");
        assert!(message.contains(url.as_str()), "{message}");
    }

    #[test]
    fn credentials_and_bad_schemes_are_rejected() {
        for url in [
            "http://user:secret@example.test/map.map",
            "http://user@example.test/map.map",
            "ftp://example.test/map.map",
        ] {
            assert!(
                check_map_url(&parse(url), false).is_err(),
                "{url} must be blocked"
            );
        }
    }
}
