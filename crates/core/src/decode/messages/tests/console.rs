use super::*;
use crate::limits::MAX_COLLECTION;

#[test]
fn chat_add_and_add2_decode() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let text = "chat.add \"0\" \"9007199254740993\" \"hello world\"";
    let obs = decode_one(&mut decoder, &console_body(text), 152);
    assert_eq!(obs.len(), 1);
    match &obs[0].body {
        ObservationBody::Chat(chat) => {
            assert_eq!(chat.channel, 0);
            assert_eq!(chat.text, "hello world");
            assert_eq!(
                chat.sender.steam_id.0.map(|id| id.0),
                Some(9_007_199_254_740_993)
            );
            assert_eq!(chat.sender.name.0, None);
        }
        other => panic!("expected chat, got {other:?}"),
    }
    let text = "chat.add2 \"0\" \"9007199254740993\" \"hi\" \"Bob\" \"#abcdef\" \"1\"";
    let obs = decode_one(&mut decoder, &console_body(text), 152);
    match &obs[0].body {
        ObservationBody::Chat(chat) => {
            assert_eq!(chat.sender.name.0.as_deref(), Some("Bob"));
            assert_eq!(
                chat.sender.steam_id.0.map(|id| id.0),
                Some(9_007_199_254_740_993)
            );
        }
        other => panic!("expected chat, got {other:?}"),
    }
}

#[test]
fn non_chat_console_is_skipped() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let obs = decode_one(&mut decoder, &console_body("say hello"), 152);
    assert_eq!(obs.len(), 0, "non-chat console yields no observation");
    assert!(
        decoder
            .coverage()
            .unsupported_fields
            .iter()
            .any(|name| name == "ConsoleCommand.nonChat")
    );
}

#[test]
fn malformed_chat_lines_are_skipped() {
    for text in [
        "chat.add \"x\" \"1\" \"hi\"",
        "chat.add \"0\" \"notanumber\" \"hi\"",
        "chat.add \"0\" \"+1\" \"hi\"",
        "chat.add \"0\" \"1\"",
        "chat.add \"0\" \"1\" \"hi\" \"extra\"",
        "chat.add \"0\" \"1\" \"unterminated",
        "chat.add 0 1 ba\"re\"",
        "chat.add \"0\" \"1\" \"hi\"suffix",
    ] {
        let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
        let obs = decode_one(&mut decoder, &console_body(text), 152);
        assert!(obs.is_empty(), "{text:?} must be skipped");
        assert!(
            decoder
                .coverage()
                .unsupported_fields
                .iter()
                .any(|name| name == "ConsoleCommand.chatUnparsed"),
            "{text:?} must record its own skip"
        );
    }
}

#[test]
fn empty_convar_dump_is_accepted() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let obs = decode_one(&mut decoder, &0_u32.to_le_bytes(), 165);
    match &obs[0].body {
        ObservationBody::Convar(payload) => assert_eq!(payload.values, Vec::new()),
        other => panic!("expected convar, got {other:?}"),
    }
}

#[test]
fn convar_entries_decode() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let mut body = 2_u32.to_le_bytes().to_vec();
    body.extend(convar_text("alpha"));
    body.extend(convar_text("1"));
    body.extend(convar_text("beta"));
    body.extend(convar_text("two"));
    let obs = decode_one(&mut decoder, &body, 165);
    match &obs[0].body {
        ObservationBody::Convar(payload) => {
            assert_eq!(payload.values.len(), 2);
            assert_eq!(payload.values[1].name, "beta");
            assert_eq!(payload.values[1].value, "two");
        }
        other => panic!("expected convar, got {other:?}"),
    }
}

#[test]
fn convar_count_over_limit_fails() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let count = u32::try_from(MAX_COLLECTION + 1).expect("count fits");
    decode_err(
        &mut decoder,
        &count.to_le_bytes(),
        165,
        &format!("ConVarDump entry count exceeds {MAX_COLLECTION}"),
    );
}

#[test]
fn convar_trailing_bytes_fail() {
    let mut decoder = Decoder::new(test_header(100, Some(1)), None).expect("decoder");
    let mut body = 0_u32.to_le_bytes().to_vec();
    body.push(1);
    decode_err(
        &mut decoder,
        &body,
        165,
        "ConVarDump has 1 trailing byte(s)",
    );
}
