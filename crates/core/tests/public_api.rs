//! Public types that public items carry must be nameable by a downstream crate.

use demo_parser_core::contract::CheckpointRecord;
use demo_parser_core::replay::ReplayError;
use demo_parser_core::trim::TrimError;
use demo_parser_core::{DecodeError, VoiceError, WireError};

fn decode_error_is_nameable(error: DecodeError) -> &'static str {
    match error {
        DecodeError::Wire(error) => {
            let _: WireError = error;
            "wire"
        }
        DecodeError::VoiceDir { .. } => "voice directory",
        DecodeError::Voice(error) => {
            let _: VoiceError = error;
            "voice"
        }
        _ => "other",
    }
}

fn replay_error_is_nameable(error: ReplayError) -> &'static str {
    if let ReplayError::Decode(error) = error {
        let _: DecodeError = error;
        return "decode";
    }
    "other"
}

fn trim_error_is_nameable(error: TrimError) -> &'static str {
    match error {
        TrimError::Decode(error) => {
            let _: DecodeError = error;
            "decode"
        }
        TrimError::Wire(error) => {
            let _: WireError = error;
            "wire"
        }
        _ => "other",
    }
}

fn checkpoint_record_is_nameable(record: CheckpointRecord) -> CheckpointRecord {
    record
}

#[test]
fn public_item_types_are_nameable() {
    let _: fn(DecodeError) -> &'static str = decode_error_is_nameable;
    let _: fn(ReplayError) -> &'static str = replay_error_is_nameable;
    let _: fn(TrimError) -> &'static str = trim_error_is_nameable;
    let _: fn(CheckpointRecord) -> CheckpointRecord = checkpoint_record_is_nameable;
}
