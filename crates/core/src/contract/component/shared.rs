//! Shared component shapes: items, containers, IO slots, seats, magazines, and modifiers.

use serde::{Deserialize, Serialize};

use crate::contract::{EntityKey, F32, F64InF32Range, ItemUid, Req, U64Str};

/// One inventory item. `uid` identifies the instance and `itemId` the
/// definition; both are needed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[expect(clippy::struct_field_names, reason = "JSON contract names")]
pub(crate) struct Item {
    /// Known item UID.
    pub(crate) uid: Req<ItemUid>,
    /// Signed item definition ID.
    pub(crate) item_id: Req<i32>,
    /// Known slot, retaining the source signed type.
    pub(crate) slot: Req<i32>,
    /// Known amount.
    pub(crate) amount: Req<i32>,
    /// Known skin ID.
    pub(crate) skin_id: Req<U64Str>,
    /// Short item name from the pinned catalog; display text only.
    pub(crate) shortname: Req<String>,
    /// Display name from the pinned catalog; display text only.
    pub(crate) display_name: Req<String>,
}

/// One item container with its full known item list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Container {
    /// Known container UID.
    pub(crate) uid: Req<U64Str>,
    /// Known slot count.
    pub(crate) slots: Req<i32>,
    /// Full known item list.
    pub(crate) items: Vec<Item>,
}

/// One wired IO endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct IoSlot {
    /// Position of this connection in its input or output list.
    pub(crate) slot: u64,
    /// Display name when known.
    pub(crate) nice_name: Req<String>,
    /// Raw slot type.
    pub(crate) raw_type: Req<i32>,
    /// Raw connected network ID.
    pub(crate) connected_id: Req<U64Str>,
    /// Resolved connected lifetime.
    pub(crate) connected_entity: Req<EntityKey>,
    /// Connected slot on the far endpoint.
    pub(crate) connected_to_slot: Req<i32>,
    /// Whether the slot is in use.
    pub(crate) in_use: Req<bool>,
    /// Colour value.
    pub(crate) colour: Req<i32>,
    /// Line thickness.
    pub(crate) thickness: Req<F32>,
    /// Line origin; omitted components are zero.
    pub(crate) origin: Req<[Option<F32>; 3]>,
    /// Recorded line points. A `null` point omitted its vector, and the fourth
    /// component has no verified meaning. Raw values; units unverified.
    pub(crate) points: Vec<Option<[Option<F32>; 4]>>,
}

/// One vehicle mount point: a seat or attachment slot, not an occupant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct MountPoint {
    /// Mount index: a seat or attachment slot, not an occupant.
    pub(crate) index: Req<i32>,
    /// Raw mountable network ID.
    pub(crate) mountable_id: Req<U64Str>,
    /// Resolved mountable lifetime.
    pub(crate) mountable_entity: Req<EntityKey>,
}

/// Projectile magazine state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Magazine {
    /// Magazine capacity.
    pub(crate) capacity: Req<i32>,
    /// Magazine contents.
    pub(crate) contents: Req<i32>,
    /// Ammunition type.
    pub(crate) ammo_type: Req<i32>,
}

/// One timed modifier entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[expect(clippy::struct_field_names, reason = "JSON contract names")]
pub(crate) struct Modifier {
    /// Modifier type.
    #[serde(rename = "type")]
    pub(crate) modifier_type: Req<i32>,
    /// Modifier source.
    pub(crate) source: Req<i32>,
    /// Modifier value.
    pub(crate) value: Req<F32>,
    /// Remaining time; the wire value is a raw float64 and the unit is unverified.
    pub(crate) time_remaining: Req<F64InF32Range>,
    /// Modifier duration; raw value, unit unverified.
    pub(crate) duration: Req<F32>,
}
