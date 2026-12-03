//! Packet decoding into presence-tracked observations.
//!
//! [`Decoder`] turns record bodies into [`Observation`] values. A record body can
//! yield more than one observation. [`Decoder::decode_slices_chunked`] decodes a
//! record batch in parallel and merges the coverage of every worker.

mod decoder;
mod diagnostics;
mod entity;
mod fields;
mod messages;
mod observation;
mod packet;
mod partial;
#[cfg(test)]
mod test_helpers;
mod voice;

pub use decoder::DecodeError;
pub(crate) use decoder::{Decoder, SCHEMA_REVISION};
pub(crate) use diagnostics::{DecodeCoverage, REQUIRED_UNVERIFIED};
pub(crate) use fields::Supplied;
#[cfg(test)]
pub(crate) use observation::EntityUpdate;
pub(crate) use observation::{
    ChatPayload, ConvarPayload, FlagsPayload, FxPayload, GroupPayload, InventoryUpdate,
    Observation, ObservationBody, PositionPayload, StatPayload, SyncPayload, TickPayload,
    TokenPayload, VoicePayload,
};
pub(crate) use partial::{
    PartialCombat, PartialComponents, PartialFlags, PartialInventory, PartialMetabolism,
    PartialParent, PartialTransform,
};
pub use voice::VoiceError;
