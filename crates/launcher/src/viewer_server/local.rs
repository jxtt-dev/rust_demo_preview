//! Requests of the viewer page for models from an installed game.
//!
//! - `/local/catalog.json`: the models that the game has, or 404 without a game
//! - `/local/model/<prefab path without .prefab>?level=<number>`
//! - `/local/texture/<name from a model>?limit=<pixels>`
//!
//! Every answer is made on the spot from the game files, each on its own
//! connection thread, so a large model does not hold up others. `no-store` keeps
//! the browser from writing game files to its disk cache.

use demo_parser_assets::{LocalError, LocalSource};

use super::api::parameter;
use super::connections::Connection;
use super::http::{Method, Outcome, Request, write_head};

/// Path prefix of every request for local models.
pub(super) const PREFIX: &str = "/local/";

const MODEL: &str = "model/";
const TEXTURE: &str = "texture/";
/// Texture side when the page names no limit.
const DEFAULT_TEXTURE_LIMIT: u32 = 512;

/// Answer one GET or HEAD request.
pub(super) fn respond(connection: &Connection, request: &Request, source: &LocalSource) -> Outcome {
    let (path, query) = request
        .target
        .split_once('?')
        .unwrap_or((&request.target, ""));
    let number = |name| parameter(query, name).and_then(|value| value.parse::<u32>().ok());
    let path = percent_encoding::percent_decode_str(&path[PREFIX.len()..]).decode_utf8_lossy();
    let answer = if path == "catalog.json" {
        source.catalog().map(|json| ("application/json", json))
    } else if let Some(name) = path.strip_prefix(MODEL) {
        let level = number("level").and_then(|level| usize::try_from(level).ok());
        source
            .model(name, level.unwrap_or(0))
            .map(|model| ("application/octet-stream", model.bytes))
    } else if let Some(name) = path.strip_prefix(TEXTURE) {
        source
            .texture(name, number("limit").unwrap_or(DEFAULT_TEXTURE_LIMIT))
            .map(|texture| ("application/octet-stream", texture))
    } else {
        Err(LocalError::Off)
    };
    let (status, mime, body) = match answer {
        Ok((mime, body)) => (200, mime, body),
        Err(error) => {
            let status = match error {
                LocalError::Failed(_) => 500,
                _ => 404,
            };
            (
                status,
                "text/plain; charset=utf-8",
                error.to_string().into(),
            )
        }
    };
    let headers = [("Content-Type", mime), ("Cache-Control", "no-store")];
    let sent = write_head(connection, status, &headers, Some(body.len() as u64));
    let sent = sent.and_then(|()| match request.method {
        Method::Head => Ok(()),
        _ => connection.write_all(&body),
    });
    Outcome {
        status,
        complete: sent.is_ok(),
    }
}
