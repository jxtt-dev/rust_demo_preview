//! Base combat component decoder.
//!
//! Health uses the positive-infinity sentinel: a sentinel value becomes
//! `Supplied::Null` (unknown), and an omitted field stays `Supplied::Absent`.

use super::super::diagnostics::DecoderSession;
use super::super::fields::{SeenFields, Supplied, read_f32r, read_health};
use super::super::partial::PartialCombat;
use crate::contract::F32;
use crate::wire::{WireError, WireReader, WireType};

pub(super) fn decode_base_combat(
    diagnostics: &mut DecoderSession,
    reader: &mut WireReader<'_>,
    t_ms: u64,
) -> Result<PartialCombat, WireError> {
    let mut combat_state: Option<i32> = None;
    let mut health: Supplied<F32> = Supplied::Absent;
    let mut max_health: Option<F32> = None;
    let mut max_health_override: Option<F32> = None;
    let mut seen = SeenFields::default();
    while let Some((field, wire)) = reader.read_key()? {
        match field {
            1 => {
                reader.expect_wire(field, wire, WireType::Varint)?;
                seen.check(field, reader)?;
                combat_state = Some(reader.read_int32()?);
            }
            2 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                health = match read_health(diagnostics, reader, t_ms, "BaseCombat.health")? {
                    Some(value) => Supplied::Value(value),
                    None => Supplied::Null,
                };
            }
            3 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                max_health = Some(read_f32r(reader, "BaseCombat.maxHealth")?);
            }
            4 => {
                reader.expect_wire(field, wire, WireType::Fixed32)?;
                seen.check(field, reader)?;
                max_health_override = Some(read_f32r(reader, "BaseCombat.maxHealthOverride")?);
            }
            _ => diagnostics.skip_unsupported_field(reader, "BaseCombat", field, wire)?,
        }
    }
    Ok(PartialCombat {
        state: combat_state,
        health,
        max_health,
        max_health_override,
    })
}
