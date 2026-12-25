//! HTTP/1.1 requests and responses of the viewer server.
//!
//! One connection carries one request, so every response closes it.

use std::io;
use std::time::{Duration, Instant};

use super::connections::Connection;

/// Largest accepted request header block.
const MAX_HEADER_BYTES: usize = 16 * 1024;

/// Total time that one client has to send its request headers.
const HEADER_TIMEOUT: Duration = Duration::from_secs(5);

/// Longest pause of a client that sends a request body.
const BODY_TIMEOUT: Duration = Duration::from_secs(30);

/// Largest body buffer that is allocated before the bytes arrive.
const BODY_RESERVE: usize = 64 * 1024 * 1024;

/// Size of one body read.
const BODY_CHUNK: usize = 256 * 1024;

/// Headers that keep the response a plain local document.
const SAFETY_HEADERS: &[(&str, &str)] = &[
    ("X-Content-Type-Options", "nosniff"),
    ("X-Frame-Options", "DENY"),
    ("Content-Security-Policy", "frame-ancestors 'none'"),
];

/// One request line and the headers that the server uses.
pub(super) struct Request {
    pub(super) method: Method,
    pub(super) target: String,
    pub(super) host: Option<String>,
    pub(super) origin: Option<String>,
    pub(super) fetch_site: Option<String>,
    pub(super) if_none_match: Option<String>,
    /// Announced body size; `None` when the request has no valid one.
    pub(super) content_length: Option<u64>,
    /// Body bytes that arrived with the headers.
    body_start: Vec<u8>,
}

/// Request methods that the server answers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Method {
    Get,
    Head,
    Post,
    Other,
}

impl Method {
    /// Method text for the request log.
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Other => "?",
        }
    }
}

/// Result of reading one connection.
pub(super) enum Received {
    Request(Request),
    /// The header block is unreadable, too large, or incomplete.
    Malformed,
    /// The client sent no byte.
    Nothing,
}

/// Status of one response, and whether the client got all of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Outcome {
    pub(super) status: u16,
    pub(super) complete: bool,
}

/// Read one request header block.
pub(super) fn read_request(connection: &Connection) -> Received {
    let deadline = Instant::now() + HEADER_TIMEOUT;
    let mut head = Vec::new();
    let mut chunk = [0_u8; 1024];
    while header_end(&head).is_none() {
        match connection.read(&mut chunk, deadline) {
            Ok(read) if read > 0 && head.len() + read <= MAX_HEADER_BYTES => {
                head.extend_from_slice(&chunk[..read]);
            }
            _ if head.is_empty() => return Received::Nothing,
            _ => return Received::Malformed,
        }
    }
    let body_start = head.split_off(header_end(&head).unwrap_or(head.len()));
    let text = std::str::from_utf8(&head).ok();
    match text.and_then(parse_request) {
        Some(request) => Received::Request(Request {
            body_start,
            ..request
        }),
        None => Received::Malformed,
    }
}

/// Length of the header block with its blank line.
fn header_end(head: &[u8]) -> Option<usize> {
    let after = |mark: &[u8]| {
        let start = head.windows(mark.len()).position(|window| window == mark)?;
        Some(start + mark.len())
    };
    [after(b"\r\n\r\n"), after(b"\n\n")]
        .into_iter()
        .flatten()
        .min()
}

/// Reason that a request body was not read.
#[derive(Debug, thiserror::Error)]
pub(super) enum BodyError {
    #[error("the request does not state its size")]
    NoLength,
    #[error("it is larger than {0} bytes")]
    TooLarge(u64),
    #[error("not enough memory")]
    Memory,
    #[error("the transfer stopped")]
    Transfer(#[from] io::Error),
}

/// Read the body of a request, at most `limit` bytes.
pub(super) fn read_body(
    connection: &Connection,
    request: &Request,
    limit: u64,
) -> Result<Vec<u8>, BodyError> {
    let length = request.content_length.ok_or(BodyError::NoLength)?;
    if length > limit {
        return Err(BodyError::TooLarge(limit));
    }
    let length = usize::try_from(length).map_err(|_| BodyError::TooLarge(limit))?;
    let mut body = Vec::new();
    body.try_reserve_exact(length.min(BODY_RESERVE))
        .map_err(|_| BodyError::Memory)?;
    body.extend_from_slice(&request.body_start[..request.body_start.len().min(length)]);
    let mut chunk = vec![0_u8; BODY_CHUNK];
    while body.len() < length {
        let want = chunk.len().min(length - body.len());
        let read = connection.read(&mut chunk[..want], Instant::now() + BODY_TIMEOUT)?;
        if read == 0 {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
        }
        if body.capacity() - body.len() < read {
            // The announced size is only trusted as far as the bytes arrive.
            let more = body.len().clamp(read, length - body.len());
            body.try_reserve_exact(more)
                .map_err(|_| BodyError::Memory)?;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    Ok(body)
}

/// Parse a request line and the headers that matter.
///
/// Two `Host` headers, or two body sizes, are ambiguous, so they are rejected.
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
        "POST" => Method::Post,
        _ => Method::Other,
    };
    let target = parts.next()?.to_owned();
    let mut host = None;
    let mut origin = None;
    let mut fetch_site = None;
    let mut if_none_match = None;
    let mut content_length = None;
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
        } else if name.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return None;
            }
            content_length = Some(value.parse::<u64>().ok()?);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            // Browsers send a file with its size.
            return None;
        }
    }
    Some(Request {
        method,
        target,
        host,
        origin,
        fetch_site,
        if_none_match,
        content_length,
        body_start: Vec::new(),
    })
}

/// Write a response with no body.
pub(super) fn write_status(
    connection: &Connection,
    status: u16,
    headers: &[(&str, &str)],
) -> Outcome {
    let length = if status == 304 { None } else { Some(0) };
    Outcome {
        status,
        complete: write_head(connection, status, headers, length).is_ok(),
    }
}

/// Write one header block.
pub(super) fn write_head(
    connection: &Connection,
    status: u16,
    headers: &[(&str, &str)],
    length: Option<u64>,
) -> io::Result<()> {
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
    connection.write_all(text.as_bytes())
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
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

#[cfg(test)]
mod tests {
    use super::parse_request;

    #[test]
    fn parse_request_stops_at_the_end_of_the_headers() {
        let request = parse_request(
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:1\r\n\r\nIf-None-Match: \"body\"\r\nHost: rebind.example\r\n",
        )
        .expect("parse request");
        assert_eq!(request.host.as_deref(), Some("127.0.0.1:1"));
        assert!(request.if_none_match.is_none(), "the body is not a header");
    }

    #[test]
    fn parse_request_rejects_duplicate_host_headers() {
        assert!(
            parse_request("GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n").is_none(),
            "two Host headers are ambiguous"
        );
        assert!(parse_request("GET / HTTP/1.1\r\nHost: a\r\n\r\n").is_some());
    }
}
