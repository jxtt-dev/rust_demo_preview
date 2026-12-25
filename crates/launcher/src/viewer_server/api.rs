//! Requests of the viewer page for demos that play without an export.
//!
//! `docs/live-playback.md` lists the paths. The caller has checked `Host`,
//! `Origin`, and `Sec-Fetch-Site` already. A request that opens a demo must
//! also carry this server's own `Origin`, which only its own page sends.

use std::sync::Arc;
use std::time::Duration;

use demo_parser_core::replay::{LiveReplay, LiveTerrainPart};
use serde_json::{Value, json};

use super::connections::Connection;
use super::http::{BodyError, Method, Outcome, Request, read_body, write_head};
use crate::live::{Content, LiveError, LiveSessions};
use crate::state::scan_demos;

/// Path prefix of every API request.
pub(super) const PREFIX: &str = "/api/";

/// Largest demo that the parser accepts.
const MAX_DEMO_BYTES: u64 = demo_parser_core::limits::MAX_INPUT_BYTES;

/// Longest wait for a new update before the connection is checked.
const UPDATE_STEP: Duration = Duration::from_millis(100);

const JSON: &str = "application/json";
const BINARY: &str = "application/octet-stream";

/// Answer one API request.
pub(super) fn respond(
    connection: &Connection,
    request: &Request,
    sessions: &Arc<LiveSessions>,
) -> Outcome {
    let (path, query) = request
        .target
        .split_once('?')
        .unwrap_or((&request.target, ""));
    let path: Vec<&str> = path[PREFIX.len()..].split('/').collect();
    match (request.method, &path[..]) {
        (Method::Get, ["demos"]) => list_demos(connection, sessions),
        (Method::Post, ["live"]) => open_demo(connection, request, query, sessions),
        (Method::Get, ["live", id, "updates"]) => stream_updates(connection, id, query, sessions),
        (Method::Get, ["live", id, part @ ..]) => {
            match sessions.find(id).and_then(|content| match content {
                Content::Demo(demo) => read_part(&demo, part, query),
                Content::Pack(pack) if part == ["file"] => {
                    let (from, to) = (number(query, "from")?, number(query, "to")?);
                    Some(Part {
                        mime: BINARY,
                        chunks: vec![pack.read(from, to)?.into()],
                    })
                }
                Content::Pack(_) => None,
            }) {
                Some(Part { mime, chunks }) => {
                    let chunks: Vec<&[u8]> = chunks.iter().map(AsRef::as_ref).collect();
                    write_body(connection, 200, mime, &chunks)
                }
                None => fail(connection, 404, "This demo is not open any more."),
            }
        }
        (Method::Get | Method::Post, _) => fail(connection, 404, "Unknown request."),
        _ => fail(connection, 405, "Unknown method."),
    }
}

/// Demo files of the launcher's demo folder.
fn list_demos(connection: &Connection, sessions: &LiveSessions) -> Outcome {
    match scan_demos(&sessions.demo_dir()) {
        Ok(demos) => reply(connection, 200, &json!({ "demos": demos })),
        Err(error) => fail(connection, 500, &error),
    }
}

/// Open the demo that `?demo=` names, or the demo in the request body.
fn open_demo(
    connection: &Connection,
    request: &Request,
    query: &str,
    sessions: &Arc<LiveSessions>,
) -> Outcome {
    if request.origin.is_none() {
        return fail(connection, 403, "Only the viewer page can open a demo.");
    }
    let opened = match parameter(query, "demo") {
        Some(name) => sessions.open_named(&name),
        None => sessions
            .reserve()
            .and_then(|slot| slot.open_bytes(read_body(connection, request, MAX_DEMO_BYTES)?)),
    };
    match opened {
        Ok(id) => reply(connection, 200, &json!({ "id": id })),
        Err(error) => {
            let status = match error {
                LiveError::NotFound(_) => 404,
                LiveError::TooMany => 503,
                LiveError::Demo(_) => 400,
            };
            fail(connection, status, &error.to_string())
        }
    }
}

/// Send update lines until the client leaves or the server stops.
///
/// The open stream is what keeps the session, so it also stays open after the
/// last line.
fn stream_updates(
    connection: &Connection,
    id: &str,
    query: &str,
    sessions: &Arc<LiveSessions>,
) -> Outcome {
    let Some(stream) = sessions.connect(id) else {
        return fail(connection, 404, "This demo is not open any more.");
    };
    let mut next: usize = number(query, "from").unwrap_or(0);
    let headers = [
        ("Content-Type", "application/x-ndjson"),
        ("Cache-Control", "no-store"),
    ];
    let mut sent = write_head(connection, 200, &headers, None);
    let replay = match &stream.content {
        Content::Demo(replay) => replay,
        Content::Pack(pack) => {
            // The page reads everything else from the file.
            let line = json!({ "type": "file", "bytes": pack.bytes });
            sent = sent.and_then(|()| connection.write_all(format!("{line}\n").as_bytes()));
            while sent.is_ok() && !connection.closed() {
                std::thread::sleep(UPDATE_STEP);
            }
            return Outcome {
                status: 200,
                complete: true,
            };
        }
    };
    while sent.is_ok() && !connection.closed() {
        let lines = replay.updates(next, UPDATE_STEP);
        next += lines.len();
        let mut text = lines.join("\n");
        if !text.is_empty() {
            text.push('\n');
            sent = connection.write_all(text.as_bytes());
        }
    }
    // The client always ends this response, so that is not an abort.
    Outcome {
        status: 200,
        complete: true,
    }
}

/// One body of a session.
struct Part {
    mime: &'static str,
    chunks: Vec<Arc<[u8]>>,
}

fn read_part(demo: &LiveReplay, path: &[&str], query: &str) -> Option<Part> {
    let binary = |chunks| Part {
        mime: BINARY,
        chunks,
    };
    let terrain = |part, mime| {
        demo.terrain(part).map(|bytes| Part {
            mime,
            chunks: vec![bytes.into()],
        })
    };
    match path {
        ["events"] => demo
            .events(number(query, "from")?, number(query, "to")?)
            .map(binary),
        ["checkpoint"] => {
            let chunks = demo
                .checkpoint(number(query, "base")?, number(query, "index")?)
                .ok()??;
            Some(binary(chunks.into_iter().map(Arc::from).collect()))
        }
        ["terrain", "metadata"] => terrain(LiveTerrainPart::Metadata, JSON),
        ["terrain", "heights"] => terrain(LiveTerrainPart::Heights, BINARY),
        ["terrain", "surface"] => terrain(LiveTerrainPart::Surface, "image/png"),
        _ => None,
    }
}

/// Decoded value of one query parameter.
pub(super) fn parameter(query: &str, name: &str) -> Option<String> {
    let value = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find_map(|(key, value)| (key == name).then_some(value))?;
    let text = percent_encoding::percent_decode_str(value);
    text.decode_utf8().ok().map(std::borrow::Cow::into_owned)
}

fn number<T: std::str::FromStr>(query: &str, name: &str) -> Option<T> {
    parameter(query, name)?.parse().ok()
}

fn fail(connection: &Connection, status: u16, message: &str) -> Outcome {
    reply(connection, status, &json!({ "error": message }))
}

fn reply(connection: &Connection, status: u16, body: &Value) -> Outcome {
    write_body(connection, status, JSON, &[body.to_string().as_bytes()])
}

fn write_body(connection: &Connection, status: u16, mime: &str, chunks: &[&[u8]]) -> Outcome {
    let headers = [("Content-Type", mime), ("Cache-Control", "no-store")];
    let length = chunks.iter().map(|chunk| chunk.len() as u64).sum();
    let sent = write_head(connection, status, &headers, Some(length)).and_then(|()| {
        chunks
            .iter()
            .try_for_each(|chunk| connection.write_all(chunk))
    });
    Outcome {
        status,
        complete: sent.is_ok(),
    }
}

impl From<BodyError> for LiveError {
    fn from(error: BodyError) -> Self {
        Self::Demo(error.to_string())
    }
}

#[cfg(test)]
#[path = "api_tests.rs"]
mod tests;
