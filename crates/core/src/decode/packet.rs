//! Raw packet kinds and coverage status.
//!
//! `PacketType::try_from` is the single mapping from raw type byte to kind.
//! `PacketStatus::Supported` means that every wire field of the packet reaches
//! the contract exactly. `Partial` means that the decoder drops a wire field, a
//! method, or a value. Semantic gaps that do not drop a field stay in the
//! coverage warnings.

use crate::contract::PacketStatus;

/// Closed set of known demo packet types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum PacketType {
    /// Entity snapshot or delta.
    Entities,
    /// Entity removal.
    Remove,
    /// Group token.
    Group,
    /// Connection token.
    Token,
    /// Remote procedure call.
    Rpc,
    /// Absolute entity position.
    Position,
    /// Console command.
    Console,
    /// World effect.
    Effect,
    /// Recorder movement tick.
    Tick,
    /// Voice sample.
    Voice,
    /// Entity flags.
    Flags,
    /// Console variable dump.
    Convar,
    /// Entity sync.
    Sync,
}

impl PacketType {
    /// Coverage status for the type.
    #[must_use]
    pub(crate) fn status(self) -> PacketStatus {
        match self {
            Self::Remove | Self::Convar | Self::Group | Self::Token | Self::Flags => {
                PacketStatus::Supported
            }
            _ => PacketStatus::Partial,
        }
    }

    /// True for the zero-terminated record bodies.
    #[must_use]
    pub(crate) fn is_zero_terminated(self) -> bool {
        matches!(self, Self::Entities | Self::Tick)
    }
}

impl TryFrom<u8> for PacketType {
    type Error = u8;

    /// Connection tokens are raw types 148, 159, and 160. The source for 159 and
    /// 160 is not recorded; they share the 4-byte body of 148.
    fn try_from(raw: u8) -> Result<Self, Self::Error> {
        match raw {
            145 => Ok(Self::Entities),
            146 => Ok(Self::Remove),
            147 => Ok(Self::Group),
            148 | 159 | 160 => Ok(Self::Token),
            149 => Ok(Self::Rpc),
            150 => Ok(Self::Position),
            152 => Ok(Self::Console),
            153 => Ok(Self::Effect),
            155 => Ok(Self::Tick),
            161 => Ok(Self::Voice),
            163 => Ok(Self::Flags),
            165 => Ok(Self::Convar),
            168 => Ok(Self::Sync),
            other => Err(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_tokens_share_one_kind() {
        for raw in [148, 159, 160] {
            assert_eq!(PacketType::try_from(raw), Ok(PacketType::Token));
        }
    }
}
