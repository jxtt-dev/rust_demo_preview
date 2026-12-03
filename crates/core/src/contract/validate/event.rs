//! Typed event and activity field checks against the version-1 contract.

use crate::contract::component::{ComponentContext, check_safe, sweep_opt_str, sweep_str};
use crate::contract::scalar::{fits_f32, parse_signed, parse_unsigned};
use crate::contract::{
    ActivityEvent, ComponentName, ContractError, Event, EventSource, StatValue, StatValueType,
};
use crate::limits::{MAX_DURATION_MS, MAX_INPUT_BYTES};

pub(super) fn sweep_event(event: &Event) -> Result<(), ContractError> {
    match event {
        Event::Spawn(body) => body.components.sweep("event.components"),
        Event::Patch(body) => body.set.sweep("event.set"),
        Event::Remove(_) | Event::Flags(_) | Event::Group(_) | Event::Token(_) | Event::Sync(_) => {
            Ok(())
        }
        Event::Chat(body) => {
            sweep_opt_str(&body.sender.name, "event.sender.name")?;
            sweep_str(&body.text, "event.text")?;
            Ok(())
        }
        Event::Stat(body) => {
            sweep_str(&body.name, "event.name")?;
            sweep_opt_str(&body.subject.name, "event.subject.name")?;
            sweep_opt_str(&body.value.value, "event.value.value")?;
            Ok(())
        }
        Event::Fx(body) => sweep_opt_str(&body.pooled_string_name, "event.pooledStringName"),
        Event::Convar(body) => {
            for entry in &body.values {
                sweep_str(&entry.name, "event.values.name")?;
                sweep_str(&entry.value, "event.values.value")?;
            }
            Ok(())
        }
        Event::Voice(body) => sweep_opt_str(&body.file, "event.file"),
    }
}

fn check_duration(duration_ms: u64, path: &str) -> Result<(), ContractError> {
    if duration_ms > MAX_DURATION_MS {
        return Err(ContractError::limit(path, "duration", MAX_DURATION_MS));
    }
    Ok(())
}

fn check_time(value: u64, duration_ms: u64, path: &str) -> Result<(), ContractError> {
    if value > duration_ms {
        return Err(ContractError::range(path, "time exceeds duration"));
    }
    Ok(())
}

fn check_source(source: Option<&EventSource>) -> Result<(), ContractError> {
    let Some(source) = source else {
        return Ok(());
    };
    check_safe(source.record, "event.source.record")?;
    if source.offset > MAX_INPUT_BYTES {
        return Err(ContractError::limit(
            "event.source.offset",
            "source offset",
            MAX_INPUT_BYTES,
        ));
    }
    check_safe(source.sub_event, "event.source.subEvent")?;
    Ok(())
}

fn is_number_text(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0;
    if bytes.first() == Some(&b'-') {
        index = 1;
    }
    if index >= bytes.len() {
        return false;
    }
    if bytes[index] == b'0' {
        index += 1;
    } else if (b'1'..=b'9').contains(&bytes[index]) {
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
    } else {
        return false;
    }
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == start {
            return false;
        }
    }
    if bytes.get(index) == Some(&b'e') || bytes.get(index) == Some(&b'E') {
        index += 1;
        if bytes.get(index) == Some(&b'+') || bytes.get(index) == Some(&b'-') {
            index += 1;
        }
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == start {
            return false;
        }
    }
    index == bytes.len()
}

fn require_payload(value: Option<&str>) -> Result<&str, ContractError> {
    value.ok_or_else(|| ContractError::missing("event.value", "typed value requires payload"))
}

fn check_stat_value(value: &StatValue) -> Result<(), ContractError> {
    let payload = value.value.0.as_deref();
    match value.value_type {
        StatValueType::None => {
            if payload.is_some() {
                return Err(ContractError::conflict("event.value", "none requires null"));
            }
            Ok(())
        }
        StatValueType::Text => {
            require_payload(payload)?;
            Ok(())
        }
        StatValueType::I64 => {
            parse_signed(require_payload(payload)?, "event.value.value")?;
            Ok(())
        }
        StatValueType::U64 => {
            parse_unsigned(require_payload(payload)?, "event.value.value")?;
            Ok(())
        }
        StatValueType::Number => {
            let payload = require_payload(payload)?;
            if !is_number_text(payload) {
                return Err(ContractError::syntax(
                    "event.value.value",
                    "expected finite JSON number text",
                ));
            }
            let parsed: f64 = payload.parse().map_err(|_| {
                ContractError::syntax("event.value.value", "expected finite JSON number text")
            })?;
            if !fits_f32(parsed) {
                return Err(ContractError::range(
                    "event.value.value",
                    "expected number in float32 range",
                ));
            }
            Ok(())
        }
    }
}

/// Validate typed event fields against the version-1 contract.
///
/// Checks the time and sequence bounds, the optional source ordinals, string
/// byte limits, the patch set/clear rules, the stat payload grammar, and the
/// per-component rules of [`crate::contract::Component`]. Float ranges are
/// checked by the scalar deserializers.
///
/// # Errors
///
/// Returns [`ContractError`] when any field violates the version-1 contract.
pub(crate) fn validate_event_fields(event: &Event, duration_ms: u64) -> Result<(), ContractError> {
    check_duration(duration_ms, "manifest.durationMs")?;
    sweep_event(event)?;
    check_time(event.t_ms(), duration_ms, "event.tMs")?;
    check_safe(event.seq(), "event.seq")?;
    check_source(event.source())?;
    match event {
        Event::Spawn(body) => {
            body.components
                .validate("event.components", ComponentContext::Spawn)?;
        }
        Event::Patch(body) => {
            body.set.validate("event.set", ComponentContext::Patch)?;
            let set_mask = body.set.mask();
            let mut clear_mask = 0_u64;
            for name in &body.clear {
                let bit = name.bit();
                if clear_mask & bit != 0 || set_mask & bit != 0 {
                    return Err(ContractError::conflict(
                        "event.clear",
                        "duplicate clear or set/clear conflict",
                    ));
                }
                clear_mask |= bit;
            }
            if clear_mask & ComponentName::Network.bit() != 0 {
                return Err(ContractError::conflict("event.clear", "network clear"));
            }
            if set_mask == 0 && body.clear.is_empty() {
                return Err(ContractError::missing("event.set", "empty patch"));
            }
        }
        Event::Stat(body) => check_stat_value(&body.value)?,
        Event::Chat(_)
        | Event::Remove(_)
        | Event::Fx(_)
        | Event::Convar(_)
        | Event::Flags(_)
        | Event::Sync(_)
        | Event::Group(_)
        | Event::Token(_)
        | Event::Voice(_) => {}
    }
    Ok(())
}

/// Validate typed activity fields against the version-1 contract.
///
/// # Errors
///
/// Returns [`ContractError`] when any activity field violates the contract.
pub(crate) fn validate_activity_fields(
    activity: &ActivityEvent,
    duration_ms: u64,
) -> Result<(), ContractError> {
    check_duration(duration_ms, "manifest.durationMs")?;
    sweep_opt_str(&activity.name, "activity.name")?;
    check_time(activity.t_ms, duration_ms, "activity.tMs")?;
    check_safe(activity.seq, "activity.seq")?;
    Ok(())
}
