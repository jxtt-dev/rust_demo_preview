//! Shared logic for Rust `.dem` demos and replay archives: a demo is read,
//! decoded, and normalized into events, and the events are written to or read
//! back from a `.rustreplay` archive.

pub mod catalog;
pub mod contract;
mod decode;
pub mod demo;
pub mod fsutil;
pub mod limits;
pub(crate) mod md5;
pub mod replay;
mod state;
pub mod terrain;
#[cfg(test)]
pub(crate) mod test_fixtures;
pub mod time;
pub mod trim;
mod wire;

pub use contract::CheckpointRecord;
pub use decode::{DecodeError, VoiceError};
pub use wire::WireError;
