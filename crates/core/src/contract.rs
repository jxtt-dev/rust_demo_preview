//! Version-1 replay contract types and validation.
//!
//! The replay JSON format in `docs/replay-format.md` is the public schema. The Rust
//! types in this module are opaque: a caller reads and writes contract data as
//! JSON, not through the fields. Scalar 64-bit identifiers other than
//! [`EntityKey`] cross the JSON boundary as canonical decimal strings.
//!
//! Validation is internal: the replay archive reader validates the manifest,
//! the timeline events, and the player catalog before it returns them as
//! archive data. Checkpoint state needs
//! [`crate::replay::ReplayArchive::validate`].

mod activity;
mod component;
mod error;
mod event;
mod manifest;
mod players;
mod records;
mod scalar;
mod validate;

pub use activity::ActivityEvent;
pub(crate) use activity::ActivityKind;
pub(crate) use component::component_list;
pub(crate) use component::*;
pub use error::ContractError;
pub use event::{
    ChatEvent, ConvarEvent, Event, FlagsEvent, FxEvent, GroupEvent, PatchEvent, RemoveEvent,
    SpawnEvent, StatEvent, SyncEvent, TokenEvent, VoiceEvent,
};
pub(crate) use event::{
    ConvarValue, EventSource, ObservedIdentity, RemoveReason, StatValue, StatValueType, SyncValue,
};
pub(crate) use manifest::checksum_valid;
pub(crate) use manifest::{
    ArchiveEntry, AuxIndex, Checkpoint, CoordinateAxes, CoordinateSpace, CoordinateUnits,
    CoordinatesInfo, Coverage, CoverageGap, CoverageGapKind, DemoInfo, GameDelay, GridOrder,
    Handedness, HeightEncoding, ManifestFormat, MapInfo, PacketCoverage, PacketStatus,
    ProducerInfo, RequiredAsset, RotationOrder, RotationRepresentation, RotationUnits,
    TerrainIndex, TimelineEntry, TimingInfo, TimingMethod,
};
pub use manifest::{DecorPlacement, Manifest, TerrainMetadata};
pub use players::PlayerCatalogEntry;
pub(crate) use players::{
    PLAYER_CATALOG_PREFIX, PLAYER_CATALOG_SUFFIX, PlayerCatalog, PlayerObservation,
};
pub use records::CheckpointRecord;
pub use scalar::EntityKey;
pub(crate) use scalar::{F32, F64InF32Range, I64Str, ItemUid, Req, SteamId, U32Str, U64Str};
pub(crate) use validate::{
    JsonKind, JsonReadError, from_slice_typed, validate_activity_fields, validate_entry_path,
    validate_event_fields, validate_manifest,
};
