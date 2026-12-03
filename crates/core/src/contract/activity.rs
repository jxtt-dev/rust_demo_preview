//! Player activity events: lifecycle observations outside the entity timeline.
//!
//! Only players produce activity rows.

use serde::{Deserialize, Serialize};

use crate::contract::{I64Str, Req, SteamId};

/// Activity lifecycle event kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ActivityKind {
    /// Player death.
    Died,
    /// Player connection loss.
    Disconnected,
    /// Player departure.
    Left,
}

/// Player activity event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ActivityEvent {
    /// Event time in milliseconds.
    pub(crate) t_ms: u64,
    /// Activity sequence number: the first row is 0 and each next row adds 1.
    /// This sequence is separate from the event sequence.
    pub(crate) seq: u64,
    /// Activity kind.
    pub(crate) kind: ActivityKind,
    /// Steam ID when the observation binds to an identity.
    pub(crate) steam_id: Req<SteamId>,
    /// Display name when known.
    pub(crate) name: Req<String>,
    /// Signed clan ID when known.
    pub(crate) clan_id: Req<I64Str>,
}
