//! Player catalog entries: identity observations keyed by Steam ID.

use serde::{Deserialize, Serialize};

use crate::contract::{EntityKey, Req, SteamId};

/// One identity observation in the player catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct PlayerObservation {
    /// Observation time in milliseconds.
    pub(crate) t_ms: u64,
    /// Timeline sequence of the event that carried the observation.
    pub(crate) seq: u64,
    /// Bound lifetime key; `null` for chat or stat only identities.
    pub(crate) entity: Req<EntityKey>,
    /// Display name; `null` when the observation carried no name.
    pub(crate) name: Req<String>,
}

/// One cataloged player with its observations in increasing `seq` order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PlayerCatalogEntry {
    /// Steam ID as a canonical decimal string.
    pub(crate) steam_id: SteamId,
    /// Observations in strictly increasing sequence order.
    pub(crate) observations: Vec<PlayerObservation>,
}

/// The `aux/players.json` document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlayerCatalog {
    /// Player entries, sorted by Steam ID.
    pub(crate) players: Vec<PlayerCatalogEntry>,
}

/// Opening bytes of the player catalog document, before the entries array.
pub(crate) const PLAYER_CATALOG_PREFIX: &[u8] = b"{\"players\":[";
/// Closing bytes after the player catalog entries array.
pub(crate) const PLAYER_CATALOG_SUFFIX: &[u8] = b"]}";
