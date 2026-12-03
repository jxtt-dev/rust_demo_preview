//! Version-1 timeline events and their serialization.
//!
//! Each event carries time, sequence order, and an optional diagnostic source.

use serde::{Deserialize, Deserializer, Serialize};

use crate::contract::{ComponentMap, ComponentName, EntityKey, F32, Req, SteamId, U32Str, U64Str};

/// Accepts an absent `source` key but rejects an explicit `null`.
fn de_source<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<EventSource>, D::Error> {
    EventSource::deserialize(deserializer).map(Some)
}

/// Observed player identity; a name alone is not a Steam identity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ObservedIdentity {
    /// Steam ID when the observation binds to an identity.
    #[serde(rename = "steamId")]
    pub(crate) steam_id: Req<SteamId>,
    /// Display name when known.
    pub(crate) name: Req<String>,
}

/// Stat value tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum StatValueType {
    /// JSON number text in float32 range.
    Number,
    /// Opaque text.
    Text,
    /// Signed 64-bit payload.
    I64,
    /// Unsigned 64-bit payload.
    U64,
    /// No numeric value.
    None,
}

/// Typed stat payload.
///
/// `type` is `number`, `text`, `i64`, `u64`, or `none`. `value` is a present,
/// nullable key: `none` requires `null`, and every other tag requires text.
/// `number` holds JSON number text in float32 range; `i64` and `u64` hold
/// canonical decimal text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StatValue {
    /// Payload tag.
    #[serde(rename = "type")]
    pub(crate) value_type: StatValueType,
    /// Payload text, or null for `none`.
    pub(crate) value: Req<String>,
}

/// Optional diagnostic source of an event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct EventSource {
    /// Zero-based record ordinal.
    pub(crate) record: u64,
    /// Zero-based byte offset within the input.
    pub(crate) offset: u64,
    /// Raw packet type.
    pub(crate) raw_type: u8,
    /// Zero-based sub-event ordinal.
    pub(crate) sub_event: u64,
}

/// Entity spawn event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SpawnEvent {
    /// Event time in milliseconds.
    #[serde(rename = "tMs")]
    pub(crate) t_ms: u64,
    /// Contiguous event sequence number.
    pub(crate) seq: u64,
    /// Diagnostic source when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_source"
    )]
    pub(crate) source: Option<EventSource>,
    /// Spawned lifetime key.
    pub(crate) entity: EntityKey,
    /// Complete known state at spawn.
    pub(crate) components: ComponentMap,
}

/// Entity patch event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PatchEvent {
    /// Event time in milliseconds.
    #[serde(rename = "tMs")]
    pub(crate) t_ms: u64,
    /// Contiguous event sequence number.
    pub(crate) seq: u64,
    /// Diagnostic source when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_source"
    )]
    pub(crate) source: Option<EventSource>,
    /// Patched lifetime key.
    pub(crate) entity: EntityKey,
    /// Whole-component replacements.
    pub(crate) set: ComponentMap,
    /// Deleted component names.
    pub(crate) clear: Vec<ComponentName>,
}

/// Entity removal event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RemoveEvent {
    /// Event time in milliseconds.
    #[serde(rename = "tMs")]
    pub(crate) t_ms: u64,
    /// Contiguous event sequence number.
    pub(crate) seq: u64,
    /// Diagnostic source when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_source"
    )]
    pub(crate) source: Option<EventSource>,
    /// Removed lifetime key.
    pub(crate) entity: EntityKey,
    /// Raw removal mode byte.
    pub(crate) raw_mode: u8,
    /// Removal reason, always unknown in version 1.
    pub(crate) reason: RemoveReason,
}

/// Removal reason; version 1 has no verified mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RemoveReason {
    /// Unknown removal reason.
    Unknown,
}

/// Chat message event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ChatEvent {
    /// Event time in milliseconds.
    #[serde(rename = "tMs")]
    pub(crate) t_ms: u64,
    /// Contiguous event sequence number.
    pub(crate) seq: u64,
    /// Diagnostic source when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_source"
    )]
    pub(crate) source: Option<EventSource>,
    /// Raw recorded channel.
    pub(crate) channel: Req<i32>,
    /// Message sender.
    pub(crate) sender: ObservedIdentity,
    /// Message text.
    pub(crate) text: String,
}

/// Stat event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct StatEvent {
    /// Event time in milliseconds.
    #[serde(rename = "tMs")]
    pub(crate) t_ms: u64,
    /// Contiguous event sequence number.
    pub(crate) seq: u64,
    /// Diagnostic source when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_source"
    )]
    pub(crate) source: Option<EventSource>,
    /// Stat name.
    pub(crate) name: String,
    /// Stat subject.
    pub(crate) subject: ObservedIdentity,
    /// Typed stat payload.
    pub(crate) value: StatValue,
}

/// Effect observation event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct FxEvent {
    /// Event time in milliseconds.
    #[serde(rename = "tMs")]
    pub(crate) t_ms: u64,
    /// Contiguous event sequence number.
    pub(crate) seq: u64,
    /// Diagnostic source when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_source"
    )]
    pub(crate) source: Option<EventSource>,
    /// Pooled effect string ID.
    pub(crate) pooled_string_id: u32,
    /// Decode-time effect name when known.
    pub(crate) pooled_string_name: Req<String>,
    /// Effect type, present and nullable.
    pub(crate) effect_type: Req<u32>,
    /// Effect count, present and nullable.
    pub(crate) number: Req<u32>,
    /// Target network ID.
    pub(crate) target_id: Req<U64Str>,
    /// Effect origin; omitted components are zero.
    pub(crate) origin: Req<[Option<F32>; 3]>,
    /// Effect normal; omitted components are zero.
    pub(crate) normal: Req<[Option<F32>; 3]>,
    /// Effect scale.
    pub(crate) scale: Req<F32>,
    /// Bone index.
    pub(crate) bone: Req<u32>,
    /// Source Steam ID.
    pub(crate) source_steam_id: Req<SteamId>,
    /// Distance override.
    pub(crate) distance_override: Req<F32>,
    /// Source entity network ID.
    pub(crate) source_entity_id: Req<U64Str>,
}

/// One console variable name/value pair from a dump.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ConvarValue {
    /// Variable name.
    pub(crate) name: String,
    /// Value text as recorded; not parsed.
    pub(crate) value: String,
}

/// Console variable dump event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ConvarEvent {
    /// Event time in milliseconds.
    #[serde(rename = "tMs")]
    pub(crate) t_ms: u64,
    /// Contiguous event sequence number.
    pub(crate) seq: u64,
    /// Diagnostic source when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_source"
    )]
    pub(crate) source: Option<EventSource>,
    /// Dumped values, bounded by the collection limit.
    pub(crate) values: Vec<ConvarValue>,
}

/// Per-entity raw flag sample event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct FlagsEvent {
    /// Event time in milliseconds.
    #[serde(rename = "tMs")]
    pub(crate) t_ms: u64,
    /// Contiguous event sequence number.
    pub(crate) seq: u64,
    /// Diagnostic source when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_source"
    )]
    pub(crate) source: Option<EventSource>,
    /// Target network ID.
    pub(crate) target_id: U64Str,
    /// Raw flag bits.
    pub(crate) flags: u32,
}

/// Tagged sync value.
///
/// `type` is `float` or `raw`. A `float` value is a finite float32 number for sync
/// kind 2. A `raw` value is an unsigned 32-bit word that the contract never
/// reinterprets as float bits.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum SyncValue {
    /// Finite float32 value.
    Float {
        /// Sync number.
        value: F32,
    },
    /// Raw 32-bit sync word.
    Raw {
        /// Sync word.
        value: u32,
    },
}

/// Per-entity sync sample event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SyncEvent {
    /// Event time in milliseconds.
    #[serde(rename = "tMs")]
    pub(crate) t_ms: u64,
    /// Contiguous event sequence number.
    pub(crate) seq: u64,
    /// Diagnostic source when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_source"
    )]
    pub(crate) source: Option<EventSource>,
    /// Target network ID.
    pub(crate) target_id: U64Str,
    /// Sync kind.
    pub(crate) sync_kind: u32,
    /// Tagged sync value; kind 2 carries `float`, and every other kind carries `raw`.
    pub(crate) value: SyncValue,
    /// Secondary network ID.
    pub(crate) secondary_id: Req<U64Str>,
}

/// Group message event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct GroupEvent {
    /// Event time in milliseconds.
    #[serde(rename = "tMs")]
    pub(crate) t_ms: u64,
    /// Contiguous event sequence number.
    pub(crate) seq: u64,
    /// Diagnostic source when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_source"
    )]
    pub(crate) source: Option<EventSource>,
    /// Target network ID.
    pub(crate) target_id: U64Str,
    /// Group token.
    pub(crate) token: u32,
}

/// Token message event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TokenEvent {
    /// Event time in milliseconds.
    #[serde(rename = "tMs")]
    pub(crate) t_ms: u64,
    /// Contiguous event sequence number.
    pub(crate) seq: u64,
    /// Diagnostic source when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_source"
    )]
    pub(crate) source: Option<EventSource>,
    /// Token value.
    pub(crate) token: u32,
}

/// Counted voice observation event; audio bytes are never stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct VoiceEvent {
    /// Event time in milliseconds.
    #[serde(rename = "tMs")]
    pub(crate) t_ms: u64,
    /// Contiguous event sequence number.
    pub(crate) seq: u64,
    /// Diagnostic source when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_source"
    )]
    pub(crate) source: Option<EventSource>,
    /// 32-bit speaker identifier; not verified as a Steam ID.
    pub(crate) speaker_id: U32Str,
    /// Recorded voice byte count.
    pub(crate) bytes: u32,
    /// Destination file when exported with `--export-voice`.
    pub(crate) file: Req<String>,
    /// Destination offset within the file.
    pub(crate) offset: Req<u32>,
}

/// Any version-1 timeline event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Event {
    /// Entity spawn.
    #[serde(rename = "entity.spawn")]
    Spawn(SpawnEvent),
    /// Entity patch.
    #[serde(rename = "entity.patch")]
    Patch(PatchEvent),
    /// Entity removal.
    #[serde(rename = "entity.remove")]
    Remove(RemoveEvent),
    /// Chat message.
    #[serde(rename = "chat.message")]
    Chat(ChatEvent),
    /// Stat observation.
    #[serde(rename = "stat.event")]
    Stat(StatEvent),
    /// Effect observation.
    #[serde(rename = "fx.event")]
    Fx(FxEvent),
    /// Console variable dump.
    #[serde(rename = "convar.event")]
    Convar(ConvarEvent),
    /// Per-entity flag sample.
    #[serde(rename = "flags.event")]
    Flags(FlagsEvent),
    /// Per-entity sync sample.
    #[serde(rename = "sync.event")]
    Sync(SyncEvent),
    /// Group message.
    #[serde(rename = "group.event")]
    Group(GroupEvent),
    /// Token message.
    #[serde(rename = "token.event")]
    Token(TokenEvent),
    /// Counted voice observation.
    #[serde(rename = "voice.event")]
    Voice(VoiceEvent),
}

impl Event {
    /// Event time in milliseconds.
    pub(crate) fn t_ms(&self) -> u64 {
        match self {
            Self::Spawn(event) => event.t_ms,
            Self::Patch(event) => event.t_ms,
            Self::Remove(event) => event.t_ms,
            Self::Chat(event) => event.t_ms,
            Self::Stat(event) => event.t_ms,
            Self::Fx(event) => event.t_ms,
            Self::Convar(event) => event.t_ms,
            Self::Flags(event) => event.t_ms,
            Self::Sync(event) => event.t_ms,
            Self::Group(event) => event.t_ms,
            Self::Token(event) => event.t_ms,
            Self::Voice(event) => event.t_ms,
        }
    }

    /// Contiguous event sequence number.
    pub(crate) fn seq(&self) -> u64 {
        match self {
            Self::Spawn(event) => event.seq,
            Self::Patch(event) => event.seq,
            Self::Remove(event) => event.seq,
            Self::Chat(event) => event.seq,
            Self::Stat(event) => event.seq,
            Self::Fx(event) => event.seq,
            Self::Convar(event) => event.seq,
            Self::Flags(event) => event.seq,
            Self::Sync(event) => event.seq,
            Self::Group(event) => event.seq,
            Self::Token(event) => event.seq,
            Self::Voice(event) => event.seq,
        }
    }

    /// Event kind string.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Spawn(_) => "entity.spawn",
            Self::Patch(_) => "entity.patch",
            Self::Remove(_) => "entity.remove",
            Self::Chat(_) => "chat.message",
            Self::Stat(_) => "stat.event",
            Self::Fx(_) => "fx.event",
            Self::Convar(_) => "convar.event",
            Self::Flags(_) => "flags.event",
            Self::Sync(_) => "sync.event",
            Self::Group(_) => "group.event",
            Self::Token(_) => "token.event",
            Self::Voice(_) => "voice.event",
        }
    }

    /// Diagnostic source when present.
    pub(crate) fn source(&self) -> Option<&EventSource> {
        match self {
            Self::Spawn(event) => event.source.as_ref(),
            Self::Patch(event) => event.source.as_ref(),
            Self::Remove(event) => event.source.as_ref(),
            Self::Chat(event) => event.source.as_ref(),
            Self::Stat(event) => event.source.as_ref(),
            Self::Fx(event) => event.source.as_ref(),
            Self::Convar(event) => event.source.as_ref(),
            Self::Flags(event) => event.source.as_ref(),
            Self::Sync(event) => event.source.as_ref(),
            Self::Group(event) => event.source.as_ref(),
            Self::Token(event) => event.source.as_ref(),
            Self::Voice(event) => event.source.as_ref(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One minimal record per event kind; every required key is present.
    const SAMPLES: &[&str] = &[
        r#"{"kind":"entity.spawn","tMs":0,"seq":0,"entity":"1:0","components":{}}"#,
        r#"{"kind":"entity.patch","tMs":0,"seq":0,"entity":"1:0","set":{},"clear":[]}"#,
        r#"{"kind":"entity.remove","tMs":0,"seq":0,"entity":"1:0","rawMode":0,"reason":"unknown"}"#,
        r#"{"kind":"chat.message","tMs":0,"seq":0,"channel":0,"sender":{"steamId":null,"name":null},"text":"a"}"#,
        r#"{"kind":"stat.event","tMs":0,"seq":0,"name":"n","subject":{"steamId":null,"name":null},"value":{"type":"none","value":null}}"#,
        r#"{"kind":"fx.event","tMs":0,"seq":0,"pooledStringId":0,"pooledStringName":null,"effectType":null,"number":null,"targetId":null,"origin":null,"normal":null,"scale":null,"bone":null,"sourceSteamId":null,"distanceOverride":null,"sourceEntityId":null}"#,
        r#"{"kind":"convar.event","tMs":0,"seq":0,"values":[]}"#,
        r#"{"kind":"flags.event","tMs":0,"seq":0,"targetId":"1","flags":0}"#,
        r#"{"kind":"sync.event","tMs":0,"seq":0,"targetId":"1","syncKind":0,"value":{"type":"raw","value":0},"secondaryId":null}"#,
        r#"{"kind":"group.event","tMs":0,"seq":0,"targetId":"1","token":0}"#,
        r#"{"kind":"token.event","tMs":0,"seq":0,"token":0}"#,
        r#"{"kind":"voice.event","tMs":0,"seq":0,"speakerId":"1","bytes":0,"file":null,"offset":null}"#,
    ];

    #[test]
    fn sync_value_is_tagged_and_strict() {
        let raw: SyncValue =
            serde_json::from_str(r#"{"type":"raw","value":4294967295}"#).expect("raw value");
        assert_eq!(raw, SyncValue::Raw { value: u32::MAX });
        let float: SyncValue =
            serde_json::from_str(r#"{"type":"float","value":1.5}"#).expect("float value");
        assert_eq!(
            float,
            SyncValue::Float {
                value: F32::new(1.5).expect("finite")
            }
        );
        for text in [
            r#"{"type":"raw","value":1,"extra":2}"#,
            r#"{"type":"raw","value":-1}"#,
            r#"{"type":"raw","value":4294967296}"#,
            r#"{"type":"float","value":1e39}"#,
            r#"{"type":"other","value":1}"#,
        ] {
            assert!(
                serde_json::from_str::<SyncValue>(text).is_err(),
                "{text} must be rejected"
            );
        }
    }

    #[test]
    fn kind_matches_the_serialized_tag() {
        for text in SAMPLES {
            let event: Event = serde_json::from_str(text).expect("sample decodes");
            let value = serde_json::to_value(&event).expect("event encodes");
            assert_eq!(value["kind"].as_str(), Some(event.kind()), "{text}");
        }
    }
}
