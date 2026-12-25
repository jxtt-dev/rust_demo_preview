//! Observation and event fixtures for state tests.
//!
//! The fixtures build decoder observations directly, so state tests do not
//! depend on the wire layout.

use crate::contract::{
    ComponentMap, ComponentName, EntityKey, Event, EventSource, F32, IoSlot, NetworkComponent,
    PlayerComponent, Req, SpawnEvent, SteamId, U64Str,
};
use crate::decode::{
    EntityUpdate, InventoryUpdate, Observation, ObservationBody, PartialComponents,
    PositionPayload, TickPayload,
};
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) use crate::test_fixtures::test_header;

/// Next synthetic source record; each observation gets its own record.
static NEXT_RECORD: AtomicU64 = AtomicU64::new(0);

/// Wrap a finite test float as a contract [`F32`].
pub(crate) fn finite_f32(value: f32) -> F32 {
    F32::new(value).expect("test float is finite")
}

/// Source of a synthetic observation; `sub_event` keeps events of one record apart.
fn source(record: u64) -> EventSource {
    EventSource {
        record,
        offset: 0,
        raw_type: 0,
        sub_event: 0,
    }
}

fn nonzero(network: u64) -> NonZeroU64 {
    NonZeroU64::new(network).expect("test network id is nonzero")
}

pub(crate) fn observation(t_ms: u64, body: ObservationBody) -> Observation {
    Observation {
        t_ms,
        source: source(NEXT_RECORD.fetch_add(1, Ordering::Relaxed)),
        body,
    }
}

fn entity_update(network: u64, components: Option<PartialComponents>) -> EntityUpdate {
    EntityUpdate {
        network: nonzero(network),
        components: components.map(Box::new),
        clear: Vec::new(),
        inventory_update: None,
    }
}

pub(crate) fn entity_observation(
    t_ms: u64,
    network: u64,
    components: PartialComponents,
) -> Observation {
    observation(
        t_ms,
        ObservationBody::Entity(entity_update(network, Some(components))),
    )
}

pub(crate) fn entity_with_inventory(
    t_ms: u64,
    network: u64,
    components: PartialComponents,
    update: InventoryUpdate,
) -> Observation {
    let components = (!components.is_empty()).then_some(components);
    let mut entity = entity_update(network, components);
    entity.inventory_update = Some(update);
    observation(t_ms, ObservationBody::Entity(entity))
}

pub(crate) fn entity_clear_observation(
    t_ms: u64,
    network: u64,
    clear: Vec<ComponentName>,
) -> Observation {
    let mut entity = entity_update(network, None);
    entity.clear = clear;
    observation(t_ms, ObservationBody::Entity(entity))
}

pub(crate) fn remove_observation(t_ms: u64, network: u64, mode: u8) -> Observation {
    observation(
        t_ms,
        ObservationBody::Remove {
            network: nonzero(network),
            mode,
        },
    )
}

pub(crate) fn position_observation(
    t_ms: u64,
    network: u64,
    sample: PositionPayload,
) -> Observation {
    observation(
        t_ms,
        ObservationBody::Position {
            network: nonzero(network),
            sample,
        },
    )
}

pub(crate) fn tick_observation(t_ms: u64, payload: TickPayload) -> Observation {
    observation(t_ms, ObservationBody::Tick(payload))
}

pub(crate) fn network_only(prefab: u32) -> PartialComponents {
    PartialComponents {
        network: Some(NetworkComponent {
            prefab_id: Req(Some(prefab)),
            group: Req(Some(0)),
        }),
        ..PartialComponents::default()
    }
}

pub(crate) fn player_parts(steam: u64, name: &str) -> PartialComponents {
    PartialComponents {
        player: Some(Box::new(PlayerComponent {
            steam_id: Req(Some(SteamId(steam))),
            name: Req(Some(name.to_owned())),
        })),
        ..network_only(42)
    }
}

pub(crate) fn spawn_event(seq: u64, entity: EntityKey, components: ComponentMap) -> Event {
    Event::Spawn(SpawnEvent {
        t_ms: 0,
        seq,
        source: None,
        entity,
        components,
    })
}

pub(crate) fn io_slot(slot: u64, target: u64) -> IoSlot {
    IoSlot {
        slot,
        nice_name: Req::null(),
        raw_type: Req(Some(0)),
        connected_id: Req(Some(U64Str(target))),
        connected_entity: Req::null(),
        connected_to_slot: Req(Some(0)),
        in_use: Req(Some(true)),
        colour: Req(Some(0)),
        thickness: Req(Some(F32::ZERO)),
        origin: Req(Some([F32::ZERO, F32::ZERO, F32::ZERO].map(Some))),
        points: Vec::new(),
    }
}
