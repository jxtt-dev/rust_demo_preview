//! Feet of standing players as ground points.
//!
//! A player who stands is never below the ground: on the six checked maps the
//! lowest percentile is 4 cm. Most of them outside buildings stand on it, but
//! some stand on a rock, a roof, or a vehicle. This module keeps the lowest
//! feet per small square; the fit decides which of them fit the ground.

use rustc_hash::FxHashMap;

use super::samples::{Ground, Source, vector};
use crate::wire::{WireError, WireReader, WireType};

/// `assets/prefabs/player/player.prefab`.
pub(super) const PLAYER_PREFAB: u32 = 4_108_440_852;
/// Position packet: `u64` network ID, position, rotation, and time, then
/// `u64` parent for a player on a vehicle or lift.
const POSITION_LEN: usize = 36;
const POSITION_LEN_WITH_PARENT: usize = 44;
/// Side of the squares that keep one point, in metres.
const SQUARE: f32 = 2.0;
/// Most squares that one recording can fill.
const MAX_SQUARES: usize = 500_000;

/// Model state flags. Their meaning follows from the heights of the players
/// that have them.
const ON_GROUND: u64 = 1 << 2;
/// Sleeping, on a ladder, flying, and mounted.
const NOT_STANDING: u64 = 1 << 3 | 1 << 5 | 1 << 6 | 1 << 9;

/// Lowest feet per square, and the players that stand.
#[derive(Debug, Default)]
pub(super) struct Feet {
    standing: FxHashMap<u64, bool>,
    lowest: FxHashMap<(i32, i32), [f32; 3]>,
}

/// True when the flags and the water level say that the player stands on
/// something solid.
fn stands(message: &mut WireReader<'_>) -> Result<bool, WireError> {
    let (mut flags, mut water) = (0, 0.0);
    while let Some((field, wire)) = message.read_key()? {
        match (field, wire) {
            (4, WireType::Fixed32) => water = message.read_float32()?,
            (11, WireType::Varint) => flags = message.read_uint64()?,
            _ => message.skip(wire)?,
        }
    }
    Ok(flags & ON_GROUND != 0 && flags & NOT_STANDING == 0 && water <= 0.0)
}

impl Feet {
    /// Read the rest of a player entity after its network message.
    pub(super) fn entity(
        &mut self,
        player: u64,
        mut message: WireReader<'_>,
    ) -> Result<(), WireError> {
        while let Some((field, wire)) = message.read_key()? {
            if (field, wire) != (3, WireType::LengthDelimited) {
                message.skip(wire)?;
                continue;
            }
            let mut base = message.submessage(false)?;
            while let Some((field, wire)) = base.read_key()? {
                if (field, wire) == (6, WireType::LengthDelimited) {
                    let stands = stands(&mut base.submessage(false)?)?;
                    self.standing.insert(player, stands);
                } else {
                    base.skip(wire)?;
                }
            }
        }
        Ok(())
    }

    /// Read the arguments of a model state RPC.
    pub(super) fn model_state(&mut self, player: u64, body: &[u8]) -> Result<(), WireError> {
        let stands = stands(&mut WireReader::new(body).with_zero_terminated(true))?;
        // Only an entity packet tells which IDs are players.
        if let Some(known) = self.standing.get_mut(&player) {
            *known = stands;
        }
        Ok(())
    }

    /// Read a position packet.
    pub(super) fn position(&mut self, body: &[u8]) {
        let parented = match body.len() {
            POSITION_LEN => false,
            POSITION_LEN_WITH_PARENT => body[POSITION_LEN..].iter().any(|byte| *byte != 0),
            _ => return,
        };
        let player = u64::from_le_bytes(*body.first_chunk().expect("the length is checked"));
        if !parented && self.standing.get(&player) == Some(&true) {
            let axis = |at: usize| {
                f32::from_le_bytes(*body[at..].first_chunk().expect("the length is checked"))
            };
            self.stand([axis(8), axis(12), axis(16)]);
        }
    }

    /// Read a tick of the recording player.
    pub(super) fn tick(&mut self, body: &[u8]) -> Result<(), WireError> {
        let mut message = WireReader::new(body).with_zero_terminated(true);
        let (mut position, mut standing, mut parent) = (None, false, 0);
        while let Some((field, wire)) = message.read_key()? {
            match (field, wire) {
                (2, WireType::LengthDelimited) => {
                    position = Some(vector(&mut message.submessage(false)?)?);
                }
                (4, WireType::LengthDelimited) => {
                    standing = stands(&mut message.submessage(false)?)?;
                }
                (7, WireType::Varint) => parent = message.read_uint64()?,
                _ => message.skip(wire)?,
            }
        }
        if let Some(position) = position.filter(|_| standing && parent == 0) {
            self.stand(position);
        }
        Ok(())
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "a position far outside the map saturates and is dropped later"
    )]
    fn stand(&mut self, [x, height, z]: [f32; 3]) {
        // A player at the exact origin has no position yet.
        if !(x.is_finite() && height.is_finite() && z.is_finite()) || (x == 0.0 && z == 0.0) {
            return;
        }
        let square = ((x / SQUARE).floor() as i32, (z / SQUARE).floor() as i32);
        if let Some(lowest) = self.lowest.get_mut(&square) {
            if height < lowest[1] {
                *lowest = [x, height, z];
            }
        } else if self.lowest.len() < MAX_SQUARES {
            self.lowest.insert(square, [x, height, z]);
        }
    }

    /// One point per square in a fixed order.
    pub(super) fn finish(self) -> Vec<Ground> {
        let mut squares: Vec<_> = self.lowest.into_iter().collect();
        squares.sort_unstable_by_key(|(square, _)| *square);
        squares
            .into_iter()
            .map(|(_, [x, height, z])| Ground {
                x,
                z,
                height,
                biome: None,
                forest: false,
                source: Source::Feet,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
