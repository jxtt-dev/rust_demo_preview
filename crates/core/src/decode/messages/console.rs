//! Console records: chat commands from `ConsoleCommand` and name/value dumps
//! from the `ConVarDump` packet.
//!
//! A `ConsoleCommand` body is `[u32 text length][UTF-8 text]`; the text starts
//! with a command name. `chat.add` carries `channel sender text` and `chat.add2`
//! adds a name and presentation arguments.
//!
//! `ConVarDump` is a fixed layout, not a protobuf message:
//!
//! | Offset | Field | Type |
//! | --- | --- | --- |
//! | 0 | entry count | `u32` |
//! | 4 | entries | repeated `[u32 name length][name][u32 value length][value]` |
//!
//! Source for both layouts: not recorded.

use super::super::diagnostics::DecoderSession;
use super::super::fields::read_text_fixed;
use super::super::observation::{ChatPayload, ConvarEntry, ConvarPayload};
use crate::contract::{ObservedIdentity, Req, SteamId};
use crate::limits::{MAX_COLLECTION, MAX_CONSOLE_BYTES, MAX_STRING_BYTES};
use crate::wire::{WireError, WireReader};

/// Split a `chat.add`/`chat.add2` command line. A malformed line is rejected,
/// and the caller records it as unparsed.
fn chat_args(text: &str) -> Option<Vec<String>> {
    let mut args = Vec::new();
    let mut iter = text.char_indices().peekable();
    while let Some(&(_, ch)) = iter.peek() {
        if ch.is_whitespace() {
            iter.next();
            continue;
        }
        parse_chat_token(&mut iter, &mut args)?;
    }
    Some(args)
}

fn parse_chat_token(
    iter: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
    args: &mut Vec<String>,
) -> Option<()> {
    let Some((_, first)) = iter.next() else {
        return Some(());
    };
    let quoted = first == '"';
    let mut value = String::new();
    let mut closed = !quoted;
    if !quoted {
        value.push(first);
    }
    while let Some((_, ch)) = iter.next() {
        if ch == '\\'
            && let Some(&(_, next)) = iter.peek()
            && next == '"'
        {
            iter.next();
            value.push('"');
        } else if quoted && ch == '"' {
            closed = true;
            break;
        } else if !quoted && ch.is_whitespace() {
            break;
        } else if !quoted && ch == '"' {
            return None;
        } else {
            value.push(ch);
        }
    }
    if !closed {
        return None;
    }
    if quoted
        && let Some(&(_, ch)) = iter.peek()
        && !ch.is_whitespace()
    {
        return None;
    }
    args.push(value);
    if args.len() > 8 {
        return None;
    }
    Some(())
}

fn build_chat_payload(
    session: &mut DecoderSession,
    command: &str,
    args: Vec<String>,
) -> Option<ChatPayload> {
    let expected_counts: &[usize] = if command == "chat.add" { &[4] } else { &[7, 8] };
    if !expected_counts.contains(&args.len()) {
        return None;
    }
    let channel_text = args[1].as_str();
    if !is_int32_decimal(channel_text) {
        return None;
    }
    let channel: i32 = channel_text.parse().ok()?;
    let sender_text = args[2].as_str();
    if !is_uint64_decimal(sender_text) {
        return None;
    }
    let sender_num: u64 = sender_text.parse().ok()?;
    let mut args = args;
    let message = std::mem::take(&mut args[3]);
    let name = if command == "chat.add2" {
        Some(std::mem::take(&mut args[4]))
    } else {
        None
    };
    for value in [&message, name.as_deref().unwrap_or("")] {
        if value.len() > MAX_STRING_BYTES {
            return None;
        }
    }
    if command == "chat.add2" {
        session.note_unsupported("ConsoleCommand.chatPresentation");
    }
    Some(ChatPayload {
        channel,
        sender: ObservedIdentity {
            steam_id: Req(Some(SteamId(sender_num))),
            name: Req(name),
        },
        text: message,
    })
}

fn is_int32_decimal(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() {
        return false;
    }
    if digits.len() > 1 && digits.starts_with('0') {
        return false;
    }
    if digits == "0" && text.starts_with('-') {
        return false;
    }
    digits.bytes().all(|b| b.is_ascii_digit()) && text.len() <= 11 && text.parse::<i32>().is_ok()
}

fn is_uint64_decimal(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    if text.len() > 1 && text.starts_with('0') {
        return false;
    }
    text.bytes().all(|b| b.is_ascii_digit()) && text.len() <= 20 && text.parse::<u64>().is_ok()
}

/// Decode one `ConsoleCommand` record.
///
/// A chat command with malformed arguments is untrusted input. It is recorded
/// as `ConsoleCommand.chatUnparsed` and skipped; it never aborts the decode.
///
/// # Errors
///
/// Returns [`WireError`] when the record framing or the UTF-8 text is invalid.
pub(crate) fn decode_console(
    session: &mut DecoderSession,
    reader: &mut WireReader<'_>,
) -> Result<Option<ChatPayload>, WireError> {
    let text = read_text_fixed(reader, "console string", MAX_CONSOLE_BYTES, true)?;
    let command: &str = text.split_whitespace().next().unwrap_or("");
    if command != "chat.add" && command != "chat.add2" {
        session.note_unsupported("ConsoleCommand.nonChat");
        return Ok(None);
    }
    let parsed = chat_args(&text).and_then(|args| build_chat_payload(session, command, args));
    if let Some(payload) = parsed {
        return Ok(Some(payload));
    }
    session.note_unsupported("ConsoleCommand.chatUnparsed");
    Ok(None)
}

/// Decode one `ConVarDump` record. A zero entry count is a valid, empty dump.
///
/// # Errors
///
/// Returns [`WireError`] when the count, a string, or the trailing bytes are invalid.
pub(crate) fn decode_convar(reader: &mut WireReader<'_>) -> Result<ConvarPayload, WireError> {
    let count_off = reader.offset();
    let count = reader.read_fixed32()?;
    let count = usize::try_from(count).expect("a u32 fits in usize");
    if count > MAX_COLLECTION {
        return Err(reader.fail_at(
            format!("ConVarDump entry count exceeds {MAX_COLLECTION}"),
            count_off,
        ));
    }
    let mut values = Vec::new();
    for _ in 0..count {
        let name = read_text_fixed(reader, "ConVarDump name", MAX_STRING_BYTES, false)?;
        let value = read_text_fixed(reader, "ConVarDump value", MAX_STRING_BYTES, false)?;
        values.push(ConvarEntry { name, value });
    }
    if reader.remaining() > 0 {
        return Err(reader.fail(format!(
            "ConVarDump has {} trailing byte(s)",
            reader.remaining()
        )));
    }
    Ok(ConvarPayload { values })
}
