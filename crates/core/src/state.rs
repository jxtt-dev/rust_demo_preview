//! Replay reduction and normalization of decoder observations into timeline events.
//!
//! [`World`] validates and applies timeline events, and [`Normalizer`] merges
//! partial decoder observations into complete component replacements.

mod activity;
mod normalizer;
#[cfg(test)]
pub(crate) mod test_helpers;
mod world;

pub(crate) use crate::contract::CheckpointRecord;
pub(crate) use activity::derive_activity;
#[cfg(test)]
pub(crate) use normalizer::CollectSink;
pub(crate) use normalizer::{CatalogSink, DiscardSink, Normalizer, Sink, TransformPatch};
pub use world::Snapshot;
pub(crate) use world::World;
