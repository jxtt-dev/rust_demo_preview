//! Event emission for non-entity observations.
//!
//! Chat, stat, effect, convar, flags, sync, group, token, and voice. The
//! cursor and sequence helpers are shared with the entity code.

use super::{Normalizer, ObservationContext, Sink};
use crate::contract::{
    ContractError, ConvarEvent, Event, EventSource, FlagsEvent, GroupEvent, Req, SyncEvent,
    TokenEvent, U64Str, validate_event_fields,
};
use crate::decode::{
    ChatPayload, ConvarPayload, FlagsPayload, FxPayload, GroupPayload, StatPayload, SyncPayload,
    TokenPayload, VoicePayload,
};

impl Normalizer {
    pub(super) fn next_source(&mut self, raw: &EventSource) -> EventSource {
        self.cursor.source_for(raw)
    }

    pub(super) fn next_seq(&self) -> u64 {
        self.world.next_seq()
    }

    pub(super) fn emit_one(
        &mut self,
        event: Event,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        validate_event_fields(&event, self.duration_ms)?;
        sink.before_event(&self.world, &event)?;
        self.world.apply_validated(&event)?;
        sink.event(event);
        Ok(())
    }

    pub(super) fn emit_chat(
        &mut self,
        ctx: &ObservationContext,
        payload: ChatPayload,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        let event = Event::Chat(crate::contract::ChatEvent {
            t_ms: ctx.t_ms,
            seq: self.next_seq(),
            source: Some(self.next_source(&ctx.source)),
            channel: Req(Some(payload.channel)),
            sender: payload.sender,
            text: payload.text,
        });
        self.emit_one(event, sink)
    }

    pub(super) fn emit_stat(
        &mut self,
        ctx: &ObservationContext,
        payload: StatPayload,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        let event = Event::Stat(crate::contract::StatEvent {
            t_ms: ctx.t_ms,
            seq: self.next_seq(),
            source: Some(self.next_source(&ctx.source)),
            name: payload.name,
            subject: payload.subject,
            value: payload.value,
        });
        self.emit_one(event, sink)
    }

    pub(super) fn emit_effect(
        &mut self,
        ctx: &ObservationContext,
        payload: FxPayload,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        let event = Event::Fx(crate::contract::FxEvent {
            t_ms: ctx.t_ms,
            seq: self.next_seq(),
            source: Some(self.next_source(&ctx.source)),
            pooled_string_id: payload.pooled_string_id,
            pooled_string_name: Req(payload.pooled_string_name),
            effect_type: Req(payload.effect_type),
            number: Req(payload.number),
            target_id: Req(payload.target_id.map(U64Str)),
            origin: Req(payload.origin),
            normal: Req(payload.normal),
            scale: Req(payload.scale),
            bone: Req(payload.bone),
            source_steam_id: Req(payload.source_steam_id.map(crate::contract::SteamId)),
            distance_override: Req(payload.distance_override),
            source_entity_id: Req(payload.source_entity_id.map(U64Str)),
        });
        self.emit_one(event, sink)
    }

    pub(super) fn emit_convar(
        &mut self,
        ctx: &ObservationContext,
        payload: ConvarPayload,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        let values = payload
            .values
            .into_iter()
            .map(|entry| crate::contract::ConvarValue {
                name: entry.name,
                value: entry.value,
            })
            .collect();
        let event = Event::Convar(ConvarEvent {
            t_ms: ctx.t_ms,
            seq: self.next_seq(),
            source: Some(self.next_source(&ctx.source)),
            values,
        });
        self.emit_one(event, sink)
    }

    pub(super) fn emit_flags(
        &mut self,
        ctx: &ObservationContext,
        payload: &FlagsPayload,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        let event = Event::Flags(FlagsEvent {
            t_ms: ctx.t_ms,
            seq: self.next_seq(),
            source: Some(self.next_source(&ctx.source)),
            target_id: U64Str(payload.target_id),
            flags: payload.flags,
        });
        self.emit_one(event, sink)
    }

    pub(super) fn emit_sync(
        &mut self,
        ctx: &ObservationContext,
        payload: &SyncPayload,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        let event = Event::Sync(SyncEvent {
            t_ms: ctx.t_ms,
            seq: self.next_seq(),
            source: Some(self.next_source(&ctx.source)),
            target_id: U64Str(payload.target_id),
            sync_kind: payload.sync_kind,
            value: payload.value,
            secondary_id: Req(payload.secondary_id.map(U64Str)),
        });
        self.emit_one(event, sink)
    }

    pub(super) fn emit_group(
        &mut self,
        ctx: &ObservationContext,
        payload: &GroupPayload,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        let event = Event::Group(GroupEvent {
            t_ms: ctx.t_ms,
            seq: self.next_seq(),
            source: Some(self.next_source(&ctx.source)),
            target_id: U64Str(payload.target_id),
            token: payload.token,
        });
        self.emit_one(event, sink)
    }

    pub(super) fn emit_token(
        &mut self,
        ctx: &ObservationContext,
        payload: &TokenPayload,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        let event = Event::Token(TokenEvent {
            t_ms: ctx.t_ms,
            seq: self.next_seq(),
            source: Some(self.next_source(&ctx.source)),
            token: payload.token,
        });
        self.emit_one(event, sink)
    }

    pub(super) fn emit_voice(
        &mut self,
        ctx: &ObservationContext,
        payload: VoicePayload,
        sink: &mut impl Sink,
    ) -> Result<(), ContractError> {
        let event = Event::Voice(crate::contract::VoiceEvent {
            t_ms: ctx.t_ms,
            seq: self.next_seq(),
            source: Some(self.next_source(&ctx.source)),
            speaker_id: crate::contract::U32Str(payload.speaker_id),
            bytes: payload.bytes,
            file: Req(payload.file),
            offset: Req(payload.offset),
        });
        self.emit_one(event, sink)
    }
}
