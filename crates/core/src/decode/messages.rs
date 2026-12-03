//! Non-entity packet decoders: position, tick, removal, chat, convar, effect,
//! flags, sync, group, token, and RPC.
//!
//! Each decoder turns one record body into its typed payload structure. The
//! decoders are grouped by record family in the submodules below.

mod console;
mod effect;
mod entity_state;
mod motion;
mod rpc;
#[cfg(test)]
mod tests;

pub(crate) use console::{decode_console, decode_convar};
pub(crate) use effect::decode_effect;
pub(crate) use entity_state::{decode_flags, decode_group, decode_sync, decode_token};
pub(crate) use motion::{decode_position, decode_remove, decode_tick};
pub(crate) use rpc::decode_rpc;
