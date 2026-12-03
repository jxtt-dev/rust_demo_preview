//! Decoded observation types and payload structures.
//!
//! A [`Observation`] is one decoded record body or one stat extracted from it.
//! Partial components keep the presence of every field that the packet carried.
use super::PartialComponents;
use crate::contract::{
    ComponentName, Container, EventSource, F32, ModelStateComponent, ObservedIdentity, StatValue,
    SyncValue,
};
use std::num::NonZeroU64;

/// Chat payload of a console `chat.add` or `chat.add2` record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChatPayload {
    /// Raw recorded channel; the game channel map is unverified.
    pub(crate) channel: i32,
    /// Sender identity from the command arguments.
    pub(crate) sender: ObservedIdentity,
    /// Message text as recorded.
    pub(crate) text: String,
}

/// Ownership stat payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StatPayload {
    /// Stat name from the ownership property.
    pub(crate) name: String,
    /// Player that the ownership property belongs to.
    pub(crate) subject: ObservedIdentity,
    /// Tagged stat value.
    pub(crate) value: StatValue,
}

/// World effect payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FxPayload {
    /// Pooled effect string ID.
    pub(crate) pooled_string_id: u32,
    /// Decode-time effect name when the catalog knows the ID.
    pub(crate) pooled_string_name: Option<String>,
    /// Effect type from the game data; the values have no verified meaning.
    pub(crate) effect_type: Option<u32>,
    /// Effect count.
    pub(crate) number: Option<u32>,
    /// Network id of the effect target.
    pub(crate) target_id: Option<u64>,
    /// Effect origin, in metres; omitted components are zero.
    pub(crate) origin: Option<[Option<F32>; 3]>,
    /// Effect normal; omitted components are zero.
    pub(crate) normal: Option<[Option<F32>; 3]>,
    /// Effect scale.
    pub(crate) scale: Option<F32>,
    /// Bone index.
    pub(crate) bone: Option<u32>,
    /// Source Steam ID when the game writes one.
    pub(crate) source_steam_id: Option<u64>,
    /// Distance override; the unit is unverified.
    pub(crate) distance_override: Option<F32>,
    /// Network id of the source entity.
    pub(crate) source_entity_id: Option<u64>,
}

/// Console variable dump payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConvarPayload {
    /// Dumped name/value pairs; an empty dump is valid.
    pub(crate) values: Vec<ConvarEntry>,
}

/// Single console variable entry.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConvarEntry {
    pub(crate) name: String,
    /// Value text as recorded; not parsed or converted.
    pub(crate) value: String,
}

/// Per-entity flags payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FlagsPayload {
    /// Entity that the flag word applies to.
    pub(crate) target_id: u64,
    /// Raw flag bits; the bit meanings are unverified.
    pub(crate) flags: u32,
}

/// Per-entity sync payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SyncPayload {
    /// Entity that the sync word applies to.
    pub(crate) target_id: u64,
    /// Kind word as recorded; the decoder validates the 16-byte short form and
    /// the named form.
    pub(crate) sync_kind: u32,
    /// Tagged sync value.
    pub(crate) value: SyncValue,
    /// Second word when the form carries it: the paired form, and the named form
    /// with the secondary-id bit.
    pub(crate) secondary_id: Option<u64>,
}

/// Group token payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GroupPayload {
    /// Entity that the group record applies to.
    pub(crate) target_id: u64,
    /// Token word from the group record.
    pub(crate) token: u32,
}

/// Connection token payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TokenPayload {
    /// Token word from the connection record.
    pub(crate) token: u32,
}

/// Voice sample payload; the audio body is counted and optionally exported.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VoicePayload {
    /// Speaker word from the 32-bit wire value; not verified as a Steam ID.
    pub(crate) speaker_id: u32,
    /// Complete record body bytes, including the 12-byte voice header.
    pub(crate) bytes: u32,
    /// Export file name relative to the voice directory when exported.
    pub(crate) file: Option<String>,
    /// Byte offset of the body in the export file when exported.
    pub(crate) offset: Option<u32>,
}

/// Inventory update carried by an `UpdateItemContainer` RPC primary.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InventoryUpdate {
    /// Supplied containers.
    pub(crate) containers: Vec<Container>,
}

/// Compact absolute position payload (raw 150).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PositionPayload {
    /// World position triple, in metres.
    pub(crate) position: [F32; 3],
    /// Rotation triple; the unit and order are unverified.
    pub(crate) rotation: [F32; 3],
    /// Explicit parent network id when present.
    pub(crate) parent_id: Option<u64>,
}

/// Compact recorder tick payload (raw 155).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TickPayload {
    /// Tick position when field 2 was supplied; omitted components are zero.
    pub(crate) position: Option<[Option<F32>; 3]>,
    /// Tick model state when field 4 was supplied.
    pub(crate) model_state: Option<ModelStateComponent>,
    /// Parent network id when field 7 was supplied. `None` means the packet omitted
    /// the field; `Some(0)` is an explicit parent clear.
    pub(crate) parent: Option<u64>,
}

/// Entity observation with a nonzero network id.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EntityUpdate {
    /// Target network id, never zero.
    pub(crate) network: NonZeroU64,
    /// Partial components when the entity message carried them.
    pub(crate) components: Option<Box<PartialComponents>>,
    /// Components to clear. An entity packet is a full snapshot: every
    /// component that the packet omits is cleared, except network and transform.
    pub(crate) clear: Vec<ComponentName>,
    /// Inventory update from an `UpdateItemContainer` RPC.
    pub(crate) inventory_update: Option<InventoryUpdate>,
}

/// One decoded observation body; each variant is one real combination.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ObservationBody {
    /// Full or delta entity snapshot, or an inventory RPC primary.
    Entity(EntityUpdate),
    /// Entity removal with a nonzero network id.
    Remove {
        /// Target network id, never zero.
        network: NonZeroU64,
        /// Raw removal mode byte; the mode meanings are unverified.
        mode: u8,
    },
    /// Absolute entity position with a nonzero network id.
    Position {
        /// Target network id, never zero.
        network: NonZeroU64,
        /// Position sample.
        sample: PositionPayload,
    },
    /// Recorder movement tick.
    Tick(TickPayload),
    /// Chat message.
    Chat(ChatPayload),
    /// Ownership stat.
    Stat(StatPayload),
    /// World effect.
    Effect(FxPayload),
    /// Console variable dump.
    Convar(ConvarPayload),
    /// Per-entity flags sample.
    Flags(FlagsPayload),
    /// Per-entity sync sample.
    Sync(SyncPayload),
    /// Group token.
    Group(GroupPayload),
    /// Connection token.
    Token(TokenPayload),
    /// Voice sample.
    Voice(VoicePayload),
}

/// One decoded observation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Observation {
    /// Event time in milliseconds.
    pub(crate) t_ms: u64,
    /// Record identity. The normalizer owns the `subEvent` ordinal and always
    /// replaces the decoded value.
    pub(crate) source: EventSource,
    /// Typed body.
    pub(crate) body: ObservationBody,
}
