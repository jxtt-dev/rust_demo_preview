//! CLI exit codes, exact standard output, and argument handling on synthetic
//! files.
//!
//! Drives the built binary with synthetic demos and maps only.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use demo_parser_core::trim::TrimSummary;
use serde_json::json;

/// Console command record type, `152`.
const CONSOLE_TYPE: u8 = 152;

/// Encode one unsigned LEB128 varint for the synthetic demos.
fn encode_varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value > 127 {
        out.push(u8::try_from(value & 0x7f).expect("low seven bits fit") | 128);
        value >>= 7;
    }
    out.push(u8::try_from(value).expect("final byte fits"));
    out
}

fn binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_rdp-cli"))
}

fn run_cli(args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .output()
        .expect("run cli binary")
}

fn run_cli_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(binary())
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run cli binary")
}

fn exit_code(output: &Output) -> i32 {
    output.status.code().expect("process has an exit code")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Header protobuf keys: 1 version, 4 tick rate, 11 duration.
fn header_payload(duration_ms: u64) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(0x08);
    out.extend(encode_varint(3));
    out.push(0x20);
    out.extend(encode_varint(1000));
    out.push(0x58);
    out.extend(encode_varint(duration_ms));
    out
}

fn demo_container(duration_ms: u64) -> Vec<u8> {
    let payload = header_payload(duration_ms);
    let header_len = u32::try_from(payload.len()).expect("header fits in u32");
    let mut out = Vec::new();
    out.extend_from_slice(b"\x10RUST DEMO FORMAT");
    out.extend_from_slice(&header_len.to_le_bytes());
    out.extend_from_slice(&payload);
    out.push(0);
    out
}

/// One demo record: leading zero, size, signed time, type, body, trailing zero.
fn demo_record(t_ms: u64, packet_type: u8, body: &[u8]) -> Vec<u8> {
    let size = u32::try_from(1 + body.len()).expect("record size fits in u32");
    let time = i64::try_from(t_ms).expect("time fits in i64");
    let mut out = vec![0_u8];
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&time.to_le_bytes());
    out.push(packet_type);
    out.extend_from_slice(body);
    out.push(0);
    out
}

/// Console record body: fixed32 byte length, then the UTF-8 command text.
fn console_body(text: &str) -> Vec<u8> {
    let length = u32::try_from(text.len()).expect("console text fits in u32");
    let mut out = length.to_le_bytes().to_vec();
    out.extend_from_slice(text.as_bytes());
    out
}

/// A synthetic demo with chat records, plus each record's start offset.
struct ChatDemo {
    bytes: Vec<u8>,
    offsets: Vec<u64>,
}

fn chat_demo(duration_ms: u64, messages: &[(u64, &str)]) -> ChatDemo {
    let payload = header_payload(duration_ms);
    let header_len = u32::try_from(payload.len()).expect("header fits in u32");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"\x10RUST DEMO FORMAT");
    bytes.extend_from_slice(&header_len.to_le_bytes());
    bytes.extend_from_slice(&payload);
    let mut offsets = Vec::new();
    for (t_ms, text) in messages {
        offsets.push(u64::try_from(bytes.len()).expect("offset fits in u64"));
        bytes.extend(demo_record(
            *t_ms,
            CONSOLE_TYPE,
            &console_body(&format!("chat.add 0 76561190000000001 {text}")),
        ));
    }
    bytes.push(0);
    ChatDemo { bytes, offsets }
}

/// One chat event line with the contract field order.
fn chat_line(t_ms: u64, seq: usize, record: usize, offset: u64, text: &str) -> String {
    format!(
        r#"{{"kind":"chat.message","tMs":{t_ms},"seq":{seq},"source":{{"record":{record},"offset":{offset},"rawType":152,"subEvent":0}},"channel":0,"sender":{{"steamId":"76561190000000001","name":null}},"text":"{text}"}}"#
    )
}

fn blob(field: u32, data: &[u8]) -> Vec<u8> {
    let mut out = encode_varint(u64::from(field) * 8 + 2);
    out.extend(encode_varint(data.len() as u64));
    out.extend_from_slice(data);
    out
}

/// Map protobuf keys: 1 world size, 2 layer; layer keys 1 name, 2 bytes.
fn world_body(size: u32) -> Vec<u8> {
    let mut out = vec![0x08];
    out.extend(encode_varint(u64::from(size)));
    let height: Vec<u8> = [0_i16, 1, 2, 3]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let layer = [blob(1, b"height"), blob(2, &height)].concat();
    out.extend(blob(2, &layer));
    out
}

fn map_file_bytes(size: u32) -> Vec<u8> {
    let body = world_body(size);
    let mut out = Vec::new();
    out.extend_from_slice(&10_u32.to_le_bytes());
    out.extend_from_slice(&123_u64.to_le_bytes());
    out.extend(encode_varint(0));
    out.extend(encode_varint(body.len() as u64));
    out.extend(body);
    out
}

fn write_bytes(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).expect("write synthetic file");
    path
}

fn synthetic_dir(prefix: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .expect("create temp dir")
}

fn synthetic_demo(dir: &Path, name: &str) -> PathBuf {
    write_bytes(dir, name, &demo_container(60_000))
}

fn synthetic_map(dir: &Path, name: &str) -> PathBuf {
    write_bytes(dir, name, &map_file_bytes(1000))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    use std::fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut out, byte| {
            write!(out, "{byte:02x}").expect("writing to a String cannot fail");
            out
        })
}

/// Write the `.sha256` sidecar that makes a cached map valid.
fn write_map_sidecar(map: &Path) {
    let bytes = std::fs::read(map).expect("read map");
    let mtime = std::fs::metadata(map)
        .expect("map metadata")
        .modified()
        .expect("map mtime")
        .duration_since(std::time::UNIX_EPOCH)
        .expect("mtime after epoch")
        .as_nanos();
    let mut sidecar = map.as_os_str().to_owned();
    sidecar.push(".sha256");
    std::fs::write(
        PathBuf::from(sidecar),
        format!("{} {} {mtime}\n", sha256_hex(&bytes), bytes.len()),
    )
    .expect("write sidecar");
}

fn export_with_map(demo: &Path, map: &Path, archive: &Path) -> Output {
    run_cli(&[
        "export",
        &demo.to_string_lossy(),
        "-o",
        &archive.to_string_lossy(),
        "--map",
        &map.to_string_lossy(),
    ])
}

/// Exact standard-output line for one exported archive.
fn export_line(input: &Path, output: &Path, index: usize, events: u64) -> String {
    format!(
        "{}\n",
        json!({
            "durationMs": 60_000,
            "eventCount": events,
            "index": index,
            "input": input.to_string_lossy(),
            "output": output.to_string_lossy(),
        })
    )
}

fn json_line(value: impl std::fmt::Display) -> String {
    format!("{value}\n")
}

#[test]
fn missing_input_export_exits_2() {
    let dir = synthetic_dir("missing");
    let missing = dir.path().join("absent.dem");
    let archive = dir.path().join("out.rustreplay");
    let output = run_cli(&[
        "export",
        &missing.to_string_lossy(),
        "-o",
        &archive.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 2, "missing input is a user error");
    assert!(
        stderr(&output).contains("i/o error"),
        "stderr names the failed read: {}",
        stderr(&output)
    );
}

#[test]
fn export_without_map_warns_and_has_no_terrain() {
    let dir = synthetic_dir("no-map");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let archive = dir.path().join("out.rustreplay");
    let demo_arg = demo.to_string_lossy().into_owned();
    let archive_arg = archive.to_string_lossy().into_owned();
    let args = ["export", &demo_arg, "-o", &archive_arg, "--no-game-maps"];
    let output = run_cli(&args);
    assert_eq!(exit_code(&output), 0, "export stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), export_line(&demo, &archive, 0, 0));
    let text = stderr(&output);
    assert!(
        text.contains("rdp-cli: no map: no local file is the map of this demo")
            && text.contains("exporting without terrain"),
        "stderr explains the missing terrain: {text}"
    );
}

#[test]
fn require_map_without_a_map_exits_2() {
    let dir = synthetic_dir("require-map");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let archive = dir.path().join("out.rustreplay");
    let output = run_cli(&[
        "export",
        &demo.to_string_lossy(),
        "-o",
        &archive.to_string_lossy(),
        "--no-game-maps",
        "--require-map",
    ]);
    assert_eq!(exit_code(&output), 2, "--require-map keeps the failure");
    assert!(
        stderr(&output).contains("no local file is the map of this demo"),
        "stderr explains the failure: {}",
        stderr(&output)
    );
    assert!(!archive.exists(), "no archive is written");
}

#[test]
fn export_with_synthetic_map_succeeds() {
    let dir = synthetic_dir("export-ok");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let archive = dir.path().join("out.rustreplay");
    let output = export_with_map(&demo, &map, &archive);
    assert_eq!(exit_code(&output), 0, "export stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), export_line(&demo, &archive, 0, 0));
    assert!(archive.is_file(), "archive file exists");
}

#[test]
fn players_on_synthetic_demo_writes_exact_stdout() {
    let dir = synthetic_dir("players");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let output = run_cli(&["players", &demo.to_string_lossy()]);
    assert_eq!(exit_code(&output), 0, "players stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "{\"players\":[]}\n");
}

#[test]
fn players_output_file_prints_the_batch_shape() {
    let dir = synthetic_dir("players-file");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let report = dir.path().join("players.json");
    let output = run_cli(&[
        "players",
        &demo.to_string_lossy(),
        "-o",
        &report.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 0, "players stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        json_line(json!({
            "input": demo.to_string_lossy(),
            "output": report.to_string_lossy(),
            "records": 0,
        }))
    );
    assert_eq!(
        std::fs::read_to_string(&report).expect("players report"),
        "{\"players\":[]}\n"
    );
}

#[test]
fn chat_on_synthetic_demo_writes_exact_stdout() {
    let dir = synthetic_dir("chat-ok");
    let demo = chat_demo(
        60_000,
        &[(0, "hello"), (20_000, "middle"), (60_000, "last")],
    );
    let path = write_bytes(dir.path(), "chat.dem", &demo.bytes);
    let output = run_cli(&["chat", &path.to_string_lossy()]);
    assert_eq!(exit_code(&output), 0, "chat stderr: {}", stderr(&output));
    let mut want = String::new();
    for (index, (t_ms, text)) in [(0_u64, "hello"), (20_000, "middle"), (60_000, "last")]
        .into_iter()
        .enumerate()
    {
        want.push_str(&chat_line(t_ms, index, index, demo.offsets[index], text));
        want.push('\n');
    }
    assert_eq!(stdout(&output), want);
}

#[test]
fn chat_and_players_print_decode_warnings_for_a_raw_demo() {
    let dir = synthetic_dir("decode-warning");
    let mut demo = chat_demo(60_000, &[(1_000, "hello")]);
    demo.bytes.pop();
    demo.bytes.extend(demo_record(2_000, 146, &[0, 0, 0]));
    demo.bytes.push(0);
    let path = write_bytes(dir.path(), "broken.dem", &demo.bytes);
    for command in ["chat", "players"] {
        let output = run_cli(&[command, &path.to_string_lossy()]);
        assert_eq!(
            exit_code(&output),
            0,
            "{command} stderr: {}",
            stderr(&output)
        );
        let text = stderr(&output);
        assert!(
            text.contains("Record type 146 at offset")
                && text.contains("Entity removal body must have exactly 9 bytes"),
            "{command} prints the skipped-record warning: {text}"
        );
    }
}

#[test]
fn chat_include_end_adds_only_the_recording_end() {
    let dir = synthetic_dir("chat-end");
    let demo = chat_demo(60_000, &[(0, "hello"), (60_000, "last")]);
    let path = write_bytes(dir.path(), "chat.dem", &demo.bytes);
    let first = chat_line(0, 0, 0, demo.offsets[0], "hello");
    let end = chat_line(60_000, 1, 1, demo.offsets[1], "last");
    let exclusive = run_cli(&["chat", &path.to_string_lossy(), "--to", "60"]);
    assert_eq!(exit_code(&exclusive), 0, "{}", stderr(&exclusive));
    assert_eq!(stdout(&exclusive), format!("{first}\n"));
    let inclusive = run_cli(&[
        "chat",
        &path.to_string_lossy(),
        "--to",
        "60",
        "--include-end",
    ]);
    assert_eq!(exit_code(&inclusive), 0, "{}", stderr(&inclusive));
    assert_eq!(stdout(&inclusive), format!("{first}\n{end}\n"));
}

#[test]
fn chat_with_inverted_range_exits_2() {
    let dir = synthetic_dir("chat-range");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let output = run_cli(&[
        "chat",
        &demo.to_string_lossy(),
        "--from",
        "50",
        "--to",
        "10",
    ]);
    assert_eq!(exit_code(&output), 2, "inverted range is a user error");
    assert!(
        stderr(&output).contains("range"),
        "stderr explains the range: {}",
        stderr(&output)
    );
}

#[test]
fn bad_at_text_exits_2() {
    let dir = synthetic_dir("bad-at");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let output = run_cli(&["players", &demo.to_string_lossy(), "--at", "bad"]);
    assert_eq!(exit_code(&output), 2, "bad time text is a user error");
    assert!(
        stderr(&output).contains("nonnegative decimal seconds"),
        "stderr explains the time format: {}",
        stderr(&output)
    );
}

#[test]
fn clap_errors_do_not_use_json_progress() {
    let dir = synthetic_dir("clap-json");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let output = run_cli(&[
        "players",
        &demo.to_string_lossy(),
        "--at",
        "bad",
        "--progress",
        "json",
    ]);
    assert_eq!(exit_code(&output), 2, "bad time text is a user error");
    assert!(
        !stderr(&output).contains("\"event\""),
        "clap writes its own text before the command runs: {}",
        stderr(&output)
    );
}

#[test]
fn jobs_zero_exits_2() {
    let dir = synthetic_dir("jobs-zero");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let output = run_cli(&["players", &demo.to_string_lossy(), "--jobs", "0"]);
    assert_eq!(exit_code(&output), 2, "zero workers is a user error");
    assert!(
        stderr(&output).contains("jobs must be 1 or more"),
        "stderr explains the job count: {}",
        stderr(&output)
    );
}

#[test]
fn progress_json_emits_log_events_with_verbose() {
    let dir = synthetic_dir("progress-json");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let output = run_cli(&[
        "players",
        &demo.to_string_lossy(),
        "-v",
        "--progress",
        "json",
    ]);
    assert_eq!(exit_code(&output), 0, "players stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("\"event\":\"log\""),
        "json mode emits log events with -v: {}",
        stderr(&output)
    );
    assert_eq!(stdout(&output), "{\"players\":[]}\n");
}

#[test]
fn progress_json_without_verbose_emits_no_events() {
    let dir = synthetic_dir("progress-json-quiet");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let output = run_cli(&["players", &demo.to_string_lossy(), "--progress", "json"]);
    assert_eq!(exit_code(&output), 0, "players stderr: {}", stderr(&output));
    assert_eq!(stderr(&output), "", "no events without -v");
}

#[test]
fn progress_json_emits_error_events() {
    let dir = synthetic_dir("progress-json-error");
    let missing = dir.path().join("absent.dem");
    let output = run_cli(&["players", &missing.to_string_lossy(), "--progress", "json"]);
    assert_eq!(exit_code(&output), 2, "missing input is a user error");
    assert!(
        stderr(&output).contains("\"event\":\"error\""),
        "json mode emits error events: {}",
        stderr(&output)
    );
}

#[test]
fn snapshot_beyond_duration_exits_2() {
    let dir = synthetic_dir("snapshot-far");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let archive = dir.path().join("out.rustreplay");
    let exported = export_with_map(&demo, &map, &archive);
    assert_eq!(exit_code(&exported), 0, "export works");
    let output = run_cli(&["snapshot", &archive.to_string_lossy(), "--at", "9999"]);
    assert_eq!(exit_code(&output), 2, "time past duration is a user error");
    assert!(
        stderr(&output).contains("query time 9999000 ms is outside the recording"),
        "stderr explains the time range: {}",
        stderr(&output)
    );
}

#[test]
fn snapshot_missing_file_names_the_path() {
    let dir = synthetic_dir("snapshot-missing");
    let missing = dir.path().join("absent.dem");
    let output = run_cli(&["snapshot", &missing.to_string_lossy(), "--at", "0"]);
    assert_eq!(exit_code(&output), 2, "missing file is a user error");
    assert!(
        stderr(&output).contains("file not found"),
        "stderr names the missing file: {}",
        stderr(&output)
    );
    assert!(
        stderr(&output).contains(missing.to_string_lossy().as_ref()),
        "stderr names the path: {}",
        stderr(&output)
    );
}

#[test]
fn players_at_on_demo_exits_2() {
    let dir = synthetic_dir("players-at-demo");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let output = run_cli(&["players", &demo.to_string_lossy(), "--at", "1"]);
    assert_eq!(exit_code(&output), 2, "--at needs a replay archive");
    assert!(
        stderr(&output).contains("players --at requires a replay archive"),
        "stderr explains the input kind: {}",
        stderr(&output)
    );
}

#[test]
fn io_errors_name_the_path_once() {
    let dir = synthetic_dir("io-path");
    let missing = dir.path().join("absent.dem");
    let archive = dir.path().join("out.rustreplay");
    let output = run_cli(&[
        "export",
        &missing.to_string_lossy(),
        "-o",
        &archive.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 2, "missing input is a user error");
    let text = stderr(&output);
    let path = missing.to_string_lossy();
    assert_eq!(
        text.matches(path.as_ref()).count(),
        1,
        "the demo path appears once: {text}"
    );
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let missing_map = dir.path().join("absent.map");
    let output = run_cli(&[
        "export",
        &demo.to_string_lossy(),
        "-o",
        &archive.to_string_lossy(),
        "--map",
        &missing_map.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 2, "missing map is a user error");
    let text = stderr(&output);
    let path = missing_map.to_string_lossy();
    assert_eq!(
        text.matches(path.as_ref()).count(),
        1,
        "the map path appears once: {text}"
    );

    let blocked = dir.path().join("blocked");
    std::fs::write(&blocked, b"x").expect("write blocked parent");
    let map = synthetic_map(dir.path(), "test.map");
    let output = blocked.join("out.rustreplay");
    let output_result = export_with_map(&demo, &map, &output);
    assert_eq!(
        exit_code(&output_result),
        2,
        "a file as output parent fails"
    );
    let text = stderr(&output_result);
    let blocked_text = blocked.to_string_lossy();
    assert_eq!(
        text.matches(blocked_text.as_ref()).count(),
        1,
        "the output path appears once: {text}"
    );
}

#[test]
fn players_at_accepts_a_replay_with_a_folder_output() {
    let dir = synthetic_dir("players-at-folder");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let archive = dir.path().join("out.rustreplay");
    let exported = export_with_map(&demo, &map, &archive);
    assert_eq!(
        exit_code(&exported),
        0,
        "export stderr: {}",
        stderr(&exported)
    );
    let out_dir = dir.path().join("players");
    std::fs::create_dir(&out_dir).expect("create output folder");
    let output = run_cli(&[
        "players",
        &archive.to_string_lossy(),
        "--at",
        "1",
        "-o",
        &out_dir.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 0, "players stderr: {}", stderr(&output));
    let report = out_dir.join("out-players.json");
    assert_eq!(
        std::fs::read_to_string(&report).expect("players report"),
        "{\"players\":[]}\n"
    );
}

/// Glob pattern for `*.dem` in `dir`.
fn dem_glob(dir: &Path) -> String {
    format!("{}\\*.dem", dir.to_string_lossy())
}

#[test]
fn export_glob_writes_one_archive_per_demo() {
    let dir = synthetic_dir("batch-glob");
    let first = synthetic_demo(dir.path(), "a.dem");
    let second = synthetic_demo(dir.path(), "b.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let out_dir = dir.path().join("out");
    let output = run_cli(&[
        "export",
        &dem_glob(dir.path()),
        "-o",
        &out_dir.to_string_lossy(),
        "--map",
        &map.to_string_lossy(),
        "--jobs",
        "1",
        "--format",
        "rustreplay",
    ]);
    assert_eq!(exit_code(&output), 0, "batch stderr: {}", stderr(&output));
    let first_archive = out_dir.join("a.rustreplay");
    let second_archive = out_dir.join("b.rustreplay");
    assert_eq!(
        stdout(&output),
        format!(
            "{}{}",
            export_line(&first, &first_archive, 0, 0),
            export_line(&second, &second_archive, 1, 0)
        )
    );
    assert!(first_archive.is_file(), "first archive");
    assert!(second_archive.is_file(), "second archive");
}

#[test]
fn export_batch_accepts_several_workers() {
    let dir = synthetic_dir("batch-jobs");
    let first = synthetic_demo(dir.path(), "a.dem");
    let second = synthetic_demo(dir.path(), "b.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let out_dir = dir.path().join("out");
    let output = run_cli(&[
        "export",
        &dem_glob(dir.path()),
        "-o",
        &out_dir.to_string_lossy(),
        "--map",
        &map.to_string_lossy(),
        "--jobs",
        "2",
        "--format",
        "rustreplay",
    ]);
    assert_eq!(exit_code(&output), 0, "batch stderr: {}", stderr(&output));
    assert!(out_dir.join("a.rustreplay").is_file());
    assert!(out_dir.join("b.rustreplay").is_file());
    let expected: std::collections::BTreeSet<String> = [
        export_line(&first, &out_dir.join("a.rustreplay"), 0, 0),
        export_line(&second, &out_dir.join("b.rustreplay"), 1, 0),
    ]
    .into_iter()
    .collect();
    let got: std::collections::BTreeSet<String> = stdout(&output)
        .lines()
        .map(|line| format!("{line}\n"))
        .collect();
    assert_eq!(got, expected, "one summary line per input, in any order");
}

#[test]
fn glob_without_matches_exits_2() {
    let dir = synthetic_dir("glob-none");
    let output = run_cli(&["players", &dem_glob(dir.path())]);
    assert_eq!(exit_code(&output), 2, "empty glob is a user error");
    assert!(
        stderr(&output).contains("no files match"),
        "stderr names the empty glob: {}",
        stderr(&output)
    );
}

#[cfg(windows)]
#[test]
fn batch_case_only_output_collision_exits_2() {
    let dir = synthetic_dir("batch-case");
    let upper_dir = dir.path().join("upper");
    let lower_dir = dir.path().join("lower");
    std::fs::create_dir(&upper_dir).expect("create upper folder");
    std::fs::create_dir(&lower_dir).expect("create lower folder");
    let upper = synthetic_demo(&upper_dir, "A.dem");
    let lower = synthetic_demo(&lower_dir, "a.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let out_dir = dir.path().join("out");
    let output = run_cli(&[
        "export",
        &upper.to_string_lossy(),
        &lower.to_string_lossy(),
        "-o",
        &out_dir.to_string_lossy(),
        "--map",
        &map.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 2, "case-only names collide on Windows");
    assert!(
        stderr(&output).contains("duplicate output filenames"),
        "stderr names the collision: {}",
        stderr(&output)
    );
}

#[test]
fn duplicate_input_is_rejected_before_the_outputs() {
    let dir = synthetic_dir("duplicate-input");
    let demo = synthetic_demo(dir.path(), "clip.dem");
    let out = dir.path().join("out");
    let demo_text = demo.to_string_lossy();
    let out_text = out.to_string_lossy();
    for command in ["export", "players", "chat"] {
        let output = run_cli(&[
            command,
            demo_text.as_ref(),
            demo_text.as_ref(),
            "-o",
            out_text.as_ref(),
        ]);
        assert_eq!(exit_code(&output), 2, "{command} rejects a repeated input");
        assert!(
            stderr(&output).contains(&format!("input listed twice: {demo_text}")),
            "{command} stderr names the input: {}",
            stderr(&output)
        );
        assert!(!out.exists(), "{command} writes no output");
    }
}

#[test]
fn batch_voice_dir_must_differ_from_output() {
    let dir = synthetic_dir("batch-voice");
    synthetic_demo(dir.path(), "a.dem");
    synthetic_demo(dir.path(), "b.dem");
    let out_dir = dir.path().join("out");
    let output = run_cli(&[
        "export",
        &dem_glob(dir.path()),
        "-o",
        &out_dir.to_string_lossy(),
        "--export-voice",
        &out_dir.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 2, "shared voice folder is a user error");
    assert!(
        stderr(&output).contains("voice export folder must not contain an input or the output"),
        "stderr names the clash: {}",
        stderr(&output)
    );
}

#[test]
fn voice_export_creates_its_folder() {
    let dir = synthetic_dir("voice-ok");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let archive = dir.path().join("out.rustreplay");
    let voice = dir.path().join("voice");
    let output = run_cli(&[
        "export",
        &demo.to_string_lossy(),
        "-o",
        &archive.to_string_lossy(),
        "--map",
        &map.to_string_lossy(),
        "--export-voice",
        &voice.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 0, "export stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), export_line(&demo, &archive, 0, 0));
    assert!(voice.is_dir(), "voice folder is created");
    assert!(archive.is_file(), "archive is written");
}

#[test]
fn voice_export_rejects_the_input_path() {
    let dir = synthetic_dir("voice-input");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let archive = dir.path().join("out.rustreplay");
    let output = run_cli(&[
        "export",
        &demo.to_string_lossy(),
        "-o",
        &archive.to_string_lossy(),
        "--export-voice",
        &demo.to_string_lossy(),
    ]);
    assert_eq!(
        exit_code(&output),
        2,
        "voice path equal to input is a user error"
    );
    assert!(
        stderr(&output).contains("voice export folder must not contain an input or the output"),
        "stderr names the clash: {}",
        stderr(&output)
    );
}

#[test]
fn map_flag_takes_precedence_over_the_cache() {
    let dir = synthetic_dir("map-precedence");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let cache = dir.path().join("cache");
    std::fs::create_dir(&cache).expect("create cache folder");
    let header = demo_parser_core::demo::read_header(&demo).expect("demo header");
    let key = demo_parser_core::terrain::map_key(&header);
    // The cache holds a valid map that differs from the one on the command line.
    let cached = write_bytes(&cache, &format!("{key}.map"), &map_file_bytes(2000));
    write_map_sidecar(&cached);
    let missing_map = dir.path().join("missing.map");
    let archive = dir.path().join("out.rustreplay");
    let output = run_cli(&[
        "export",
        &demo.to_string_lossy(),
        "-o",
        &archive.to_string_lossy(),
        "--map",
        &missing_map.to_string_lossy(),
        "--cache-dir",
        &cache.to_string_lossy(),
        "--allow-download",
    ]);
    assert_eq!(exit_code(&output), 2, "--map wins over the cached map");
    assert!(
        stderr(&output).contains(missing_map.to_string_lossy().as_ref()),
        "stderr names the --map file: {}",
        stderr(&output)
    );
    assert!(!archive.exists(), "no archive is written");
}

#[test]
fn export_output_equal_to_the_map_keeps_the_map() {
    let dir = synthetic_dir("export-map-same");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let before = std::fs::read(&map).expect("read map");
    let output = run_cli(&[
        "export",
        &demo.to_string_lossy(),
        "-o",
        &map.to_string_lossy(),
        "--map",
        &map.to_string_lossy(),
    ]);
    assert_eq!(
        exit_code(&output),
        2,
        "same-file map output is a user error"
    );
    assert!(
        stderr(&output).contains("map and output must be different files"),
        "stderr names the guard: {}",
        stderr(&output)
    );
    assert_eq!(std::fs::read(&map).expect("read map"), before);
}

#[test]
fn export_output_equal_to_the_cached_map_keeps_the_map() {
    let dir = synthetic_dir("export-cache-same");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let cache = dir.path().join("cache");
    std::fs::create_dir(&cache).expect("create cache folder");
    let header = demo_parser_core::demo::read_header(&demo).expect("demo header");
    let key = demo_parser_core::terrain::map_key(&header);
    let cached = write_bytes(&cache, &format!("{key}.map"), &map_file_bytes(1000));
    write_map_sidecar(&cached);
    let before = std::fs::read(&cached).expect("read cached map");
    let output = run_cli(&[
        "export",
        &demo.to_string_lossy(),
        "-o",
        &cached.to_string_lossy(),
        "--cache-dir",
        &cache.to_string_lossy(),
    ]);
    assert_eq!(
        exit_code(&output),
        2,
        "same-file cached map output is a user error"
    );
    assert!(
        stderr(&output).contains("cached map and output must be different files"),
        "stderr names the guard: {}",
        stderr(&output)
    );
    assert_eq!(std::fs::read(&cached).expect("read cached map"), before);
}

#[test]
fn export_output_equal_to_input_keeps_the_demo() {
    let dir = synthetic_dir("export-same");
    let demo = synthetic_demo(dir.path(), "clip.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let before = std::fs::read(&demo).expect("read demo");
    let output = run_cli(&[
        "export",
        &demo.to_string_lossy(),
        "-o",
        &demo.to_string_lossy(),
        "--map",
        &map.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 2, "same-file export is a user error");
    assert!(
        stderr(&output).contains("input and output must be different files"),
        "stderr names the guard: {}",
        stderr(&output)
    );
    assert_eq!(std::fs::read(&demo).expect("read demo"), before);
}

#[test]
fn players_output_equal_to_input_keeps_the_demo() {
    let dir = synthetic_dir("players-same");
    let demo = synthetic_demo(dir.path(), "clip.dem");
    let before = std::fs::read(&demo).expect("read demo");
    let output = run_cli(&[
        "players",
        &demo.to_string_lossy(),
        "-o",
        &demo.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 2, "same-file players is a user error");
    assert!(
        stderr(&output).contains("input and output must be different files"),
        "stderr names the guard: {}",
        stderr(&output)
    );
    assert_eq!(std::fs::read(&demo).expect("read demo"), before);
}

#[test]
fn trim_output_equal_to_input_keeps_the_demo() {
    let dir = synthetic_dir("trim-same");
    let demo = synthetic_demo(dir.path(), "clip.dem");
    let before = std::fs::read(&demo).expect("read demo");
    let output = run_cli(&[
        "trim",
        &demo.to_string_lossy(),
        "-o",
        &demo.to_string_lossy(),
        "--start",
        "10",
        "--end",
        "30",
    ]);
    assert_eq!(exit_code(&output), 2, "same-file trim is a user error");
    assert!(
        stderr(&output).contains("input and output must be different files"),
        "stderr names the guard: {}",
        stderr(&output)
    );
    assert_eq!(std::fs::read(&demo).expect("read demo"), before);
}

#[test]
fn chat_output_equal_to_input_keeps_the_demo() {
    let dir = synthetic_dir("chat-same");
    let demo = synthetic_demo(dir.path(), "clip.dem");
    let before = std::fs::read(&demo).expect("read demo");
    let output = run_cli(&[
        "chat",
        &demo.to_string_lossy(),
        "-o",
        &demo.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 2, "same-file chat is a user error");
    assert!(
        stderr(&output).contains("input and output must be different files"),
        "stderr names the guard: {}",
        stderr(&output)
    );
    assert_eq!(std::fs::read(&demo).expect("read demo"), before);
}

#[test]
fn snapshot_output_equal_to_archive_keeps_the_archive() {
    let dir = synthetic_dir("snapshot-same");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let archive = dir.path().join("out.rustreplay");
    let exported = export_with_map(&demo, &map, &archive);
    assert_eq!(
        exit_code(&exported),
        0,
        "export stderr: {}",
        stderr(&exported)
    );
    let before = std::fs::read(&archive).expect("read archive");
    let output = run_cli(&[
        "snapshot",
        &archive.to_string_lossy(),
        "--at",
        "0",
        "-o",
        &archive.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 2, "same-file snapshot is a user error");
    assert!(
        stderr(&output).contains("input and output must be different files"),
        "stderr names the guard: {}",
        stderr(&output)
    );
    assert_eq!(std::fs::read(&archive).expect("read archive"), before);
}

#[test]
fn inspect_output_equal_to_archive_keeps_the_archive() {
    let dir = synthetic_dir("inspect-same");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let archive = dir.path().join("out.rustreplay");
    let exported = export_with_map(&demo, &map, &archive);
    assert_eq!(
        exit_code(&exported),
        0,
        "export stderr: {}",
        stderr(&exported)
    );
    let before = std::fs::read(&archive).expect("read archive");
    let output = run_cli(&[
        "inspect",
        &archive.to_string_lossy(),
        "-o",
        &archive.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 2, "same-file inspect is a user error");
    assert!(
        stderr(&output).contains("input and output must be different files"),
        "stderr names the guard: {}",
        stderr(&output)
    );
    assert_eq!(std::fs::read(&archive).expect("read archive"), before);
}

#[test]
fn inspect_reports_the_archive_manifest() {
    let dir = synthetic_dir("inspect");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let archive = dir.path().join("out.rustreplay");
    let exported = export_with_map(&demo, &map, &archive);
    assert_eq!(
        exit_code(&exported),
        0,
        "export stderr: {}",
        stderr(&exported)
    );
    let report = dir.path().join("inspect.json");
    let output = run_cli(&[
        "inspect",
        &archive.to_string_lossy(),
        "-o",
        &report.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 0, "inspect stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "");
    let manifest = demo_parser_core::replay::ReplayArchive::open(&archive)
        .expect("open archive")
        .inspect()
        .expect("inspect archive");
    let want = format!(
        "{}\n",
        serde_json::to_string_pretty(&manifest).expect("serialize manifest")
    );
    assert_eq!(
        std::fs::read_to_string(&report).expect("inspect output"),
        want
    );
}

#[test]
fn inspect_rejects_a_demo_input() {
    let dir = synthetic_dir("inspect-demo");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let output = run_cli(&["inspect", &demo.to_string_lossy()]);
    assert_eq!(exit_code(&output), 2, "a demo is not an archive");
    assert!(
        stderr(&output).contains("inspect requires a replay archive"),
        "stderr explains the input kind: {}",
        stderr(&output)
    );
}

#[test]
fn map_reports_present_state_for_a_demo() {
    let dir = synthetic_dir("map-cache");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let cache = dir.path().join("cache");
    std::fs::create_dir(&cache).expect("create cache folder");
    let cache_arg = cache.to_string_lossy().into_owned();
    let demo_arg = demo.to_string_lossy().into_owned();
    let header = demo_parser_core::demo::read_header(&demo).expect("demo header");
    let key = demo_parser_core::terrain::map_key(&header);
    let path = cache.join(format!("{key}.map"));
    let missing = run_cli(&[
        "map",
        &demo_arg,
        "--cache-dir",
        &cache_arg,
        "--no-game-maps",
    ]);
    assert_eq!(exit_code(&missing), 0, "map stderr: {}", stderr(&missing));
    assert_eq!(
        stdout(&missing),
        json_line(json!({
            "map": key,
            "path": path.to_string_lossy(),
            "present": false,
            "source": null,
            "match": null,
        }))
    );
    // A map without its sidecar is not a valid cache entry.
    let cached = write_bytes(&cache, &format!("{key}.map"), &map_file_bytes(1000));
    let no_sidecar = run_cli(&[
        "map",
        &demo_arg,
        "--cache-dir",
        &cache_arg,
        "--no-game-maps",
    ]);
    assert_eq!(
        exit_code(&no_sidecar),
        0,
        "map stderr: {}",
        stderr(&no_sidecar)
    );
    assert_eq!(
        stdout(&no_sidecar),
        json_line(json!({
            "map": key,
            "path": path.to_string_lossy(),
            "present": false,
            "source": null,
            "match": null,
        }))
    );
    write_map_sidecar(&cached);
    let with_sidecar = run_cli(&[
        "map",
        &demo_arg,
        "--cache-dir",
        &cache_arg,
        "--no-game-maps",
    ]);
    assert_eq!(
        exit_code(&with_sidecar),
        0,
        "map stderr: {}",
        stderr(&with_sidecar)
    );
    assert_eq!(
        stdout(&with_sidecar),
        json_line(json!({
            "map": key,
            "path": path.to_string_lossy(),
            "present": true,
            "source": "cache",
            "match": "unverified",
        }))
    );
}

#[test]
fn trim_start_after_end_exits_2() {
    let dir = synthetic_dir("trim-bad");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let output = run_cli(&[
        "trim",
        &demo.to_string_lossy(),
        "--start",
        "20",
        "--end",
        "10",
    ]);
    assert_eq!(exit_code(&output), 2, "start past end is a user error");
    assert!(
        stderr(&output).contains("trim start must be before trim end"),
        "stderr explains the bounds: {}",
        stderr(&output)
    );
}

#[test]
fn trim_writes_the_window_and_summary() {
    let dir = synthetic_dir("trim-ok");
    let demo = chat_demo(
        60_000,
        &[(0, "hello"), (20_000, "middle"), (60_000, "last")],
    );
    let input = write_bytes(dir.path(), "chat.dem", &demo.bytes);
    let output_path = dir.path().join("trimmed.dem");
    let output = run_cli(&[
        "trim",
        &input.to_string_lossy(),
        "-o",
        &output_path.to_string_lossy(),
        "--start",
        "10",
        "--end",
        "30",
        "--style",
        "simple",
    ]);
    assert_eq!(exit_code(&output), 0, "trim stderr: {}", stderr(&output));
    let summary = TrimSummary {
        output: output_path.to_string_lossy().into_owned(),
        input_duration_ms: 60_000,
        duration_ms: 20_000,
        start_ms: 10_000,
        end_ms: 30_000,
        style: demo_parser_core::trim::TrimStyle::Simple,
        records: 1,
        size_bytes: std::fs::metadata(&output_path)
            .expect("trim output metadata")
            .len(),
    };
    assert_eq!(
        stdout(&output),
        json_line(serde_json::to_string(&summary).expect("serialize summary"))
    );
}

#[test]
fn single_mode_dash_writes_standard_output() {
    let dir = synthetic_dir("dash-single");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let output = run_cli_in(dir.path(), &["players", &demo.to_string_lossy(), "-o", "-"]);
    assert_eq!(exit_code(&output), 0, "players stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "{\"players\":[]}\n");
    assert!(!dir.path().join("-").exists(), "no folder named -");
}

#[test]
fn batch_text_errors_name_the_input_file() {
    let dir = synthetic_dir("batch-error");
    synthetic_demo(dir.path(), "a.dem");
    let missing = dir.path().join("absent.dem");
    let out_dir = dir.path().join("out");
    let output = run_cli(&[
        "players",
        &dir.path().join("a.dem").to_string_lossy(),
        &missing.to_string_lossy(),
        "-o",
        &out_dir.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 2, "one bad input fails the batch");
    let text = stderr(&output);
    let missing_text = missing.to_string_lossy();
    assert!(
        text.contains(missing_text.as_ref()),
        "stderr names the failing input: {text}"
    );
    assert_eq!(
        text.matches(missing_text.as_ref()).count(),
        1,
        "the failing path appears once: {text}"
    );
    assert!(text.contains("rdp-cli:"), "text mode prefix: {text}");
}

#[test]
fn batch_json_errors_carry_the_file_and_index() {
    let dir = synthetic_dir("batch-error-json");
    synthetic_demo(dir.path(), "a.dem");
    let missing = dir.path().join("absent.dem");
    let out_dir = dir.path().join("out");
    let output = run_cli(&[
        "players",
        &dir.path().join("a.dem").to_string_lossy(),
        &missing.to_string_lossy(),
        "-o",
        &out_dir.to_string_lossy(),
        "--progress",
        "json",
    ]);
    assert_eq!(exit_code(&output), 2, "one bad input fails the batch");
    let text = stderr(&output);
    assert!(
        text.contains("\"event\":\"error\""),
        "json error event: {text}"
    );
    assert!(
        text.contains("\"file\":") && text.contains("\"index\":1"),
        "json error names the file and index: {text}"
    );
}

#[test]
fn chat_batch_mode_dash_is_a_folder() {
    let dir = synthetic_dir("chat-dash-batch");
    synthetic_demo(dir.path(), "a.dem");
    synthetic_demo(dir.path(), "b.dem");
    let output = run_cli_in(dir.path(), &["chat", "a.dem", "b.dem", "-o", "-"]);
    assert_eq!(exit_code(&output), 0, "batch stderr: {}", stderr(&output));
    for name in ["a-chat.jsonl", "b-chat.jsonl"] {
        let path = dir.path().join("-").join(name);
        assert_eq!(std::fs::read_to_string(&path).expect("batch chat file"), "");
    }
}

#[test]
fn batch_mode_dash_is_a_folder() {
    let dir = synthetic_dir("dash-batch");
    synthetic_demo(dir.path(), "a.dem");
    synthetic_demo(dir.path(), "b.dem");
    let output = run_cli_in(dir.path(), &["players", "a.dem", "b.dem", "-o", "-"]);
    assert_eq!(exit_code(&output), 0, "batch stderr: {}", stderr(&output));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("-").join("a-players.json"))
            .expect("first batch file"),
        "{\"players\":[]}\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("-").join("b-players.json"))
            .expect("second batch file"),
        "{\"players\":[]}\n"
    );
}

#[test]
fn single_input_dash_keeps_standard_output_with_a_folder_named_dash() {
    let dir = synthetic_dir("dash-folder-stdout");
    synthetic_demo(dir.path(), "empty.dem");
    std::fs::create_dir(dir.path().join("-")).expect("folder named -");
    let output = run_cli_in(dir.path(), &["players", "empty.dem", "-o", "-"]);
    assert_eq!(exit_code(&output), 0, "players stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "{\"players\":[]}\n");
    assert!(dir.path().join("-").is_dir(), "the folder is untouched");
}

#[test]
fn export_dash_is_a_file_named_dash() {
    let dir = synthetic_dir("export-dash");
    synthetic_demo(dir.path(), "empty.dem");
    synthetic_map(dir.path(), "test.map");
    let output = run_cli_in(
        dir.path(),
        &[
            "export",
            "empty.dem",
            "-o",
            "-",
            "--map",
            "test.map",
            "--format",
            "rustreplay",
        ],
    );
    assert_eq!(exit_code(&output), 0, "export stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        json_line(json!({
            "durationMs": 60_000,
            "eventCount": 0,
            "index": 0,
            "input": "empty.dem",
            "output": "-",
        }))
    );
    assert!(dir.path().join("-").is_file(), "the file named - exists");
}

#[test]
fn export_dash_does_not_write_inside_a_folder_named_dash() {
    let dir = synthetic_dir("export-dash-folder");
    synthetic_demo(dir.path(), "empty.dem");
    synthetic_map(dir.path(), "test.map");
    std::fs::create_dir(dir.path().join("-")).expect("folder named -");
    let output = run_cli_in(
        dir.path(),
        &["export", "empty.dem", "-o", "-", "--map", "test.map"],
    );
    // Windows cannot hold a file and a folder with the same name, so the file
    // write fails instead of silently writing into the folder.
    assert_eq!(exit_code(&output), 2, "the file name is taken");
    assert!(
        !dir.path().join("-").join("empty.rustreplay").exists(),
        "no archive is written inside the folder"
    );
}

#[test]
fn trim_default_name_and_folder_output() {
    let dir = synthetic_dir("trim-names");
    let demo = chat_demo(
        60_000,
        &[(0, "hello"), (20_000, "middle"), (60_000, "last")],
    );
    write_bytes(dir.path(), "chat.dem", &demo.bytes);
    let default = run_cli_in(
        dir.path(),
        &[
            "trim", "chat.dem", "--start", "10", "--end", "30", "--style", "simple",
        ],
    );
    assert_eq!(exit_code(&default), 0, "trim stderr: {}", stderr(&default));
    let default_name = dir.path().join("chat-trim-10s-30s-simple.dem");
    assert!(default_name.is_file(), "default name next to the input");
    let summary: serde_json::Value =
        serde_json::from_str(stdout(&default).trim()).expect("summary JSON");
    assert_eq!(summary["output"], "chat-trim-10s-30s-simple.dem");

    let out_dir = dir.path().join("out");
    std::fs::create_dir(&out_dir).expect("create output folder");
    let folder = run_cli_in(
        dir.path(),
        &[
            "trim", "chat.dem", "-o", "out", "--start", "10", "--end", "30",
        ],
    );
    assert_eq!(exit_code(&folder), 0, "trim stderr: {}", stderr(&folder));
    assert!(
        out_dir.join("chat-trim-10s-30s-synthetic.dem").is_file(),
        "the default name is written inside the folder"
    );
}

#[test]
fn trim_dash_is_a_file_named_dash() {
    let dir = synthetic_dir("trim-dash");
    let demo = chat_demo(
        60_000,
        &[(0, "hello"), (20_000, "middle"), (60_000, "last")],
    );
    write_bytes(dir.path(), "chat.dem", &demo.bytes);
    let output = run_cli_in(
        dir.path(),
        &[
            "trim", "chat.dem", "-o", "-", "--start", "10", "--end", "30", "--style", "simple",
        ],
    );
    assert_eq!(exit_code(&output), 0, "trim stderr: {}", stderr(&output));
    assert!(dir.path().join("-").is_file(), "the file named - exists");
    let summary: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("summary JSON");
    assert_eq!(summary["output"], "-");
}

#[test]
fn trim_overwrite_warning_follows_window_validation() {
    let dir = synthetic_dir("trim-overwrite");
    synthetic_demo(dir.path(), "empty.dem");
    let existing = dir.path().join("existing.dem");
    std::fs::write(&existing, b"old").expect("old output");
    let bad = run_cli(&[
        "trim",
        &dir.path().join("empty.dem").to_string_lossy(),
        "-o",
        &existing.to_string_lossy(),
        "--start",
        "40",
        "--end",
        "20",
    ]);
    assert_eq!(exit_code(&bad), 2, "inverted bounds are a user error");
    assert!(
        !stderr(&bad).contains("overwriting"),
        "a rejected window does not warn about the output: {}",
        stderr(&bad)
    );
    let good = run_cli(&[
        "trim",
        &dir.path().join("empty.dem").to_string_lossy(),
        "-o",
        &existing.to_string_lossy(),
        "--start",
        "10",
        "--end",
        "30",
    ]);
    assert_eq!(exit_code(&good), 0, "trim stderr: {}", stderr(&good));
    assert!(
        stderr(&good).contains("overwriting"),
        "a valid trim warns once about the existing file: {}",
        stderr(&good)
    );
}

#[test]
fn chat_include_end_without_to_succeeds() {
    let dir = synthetic_dir("chat-end-omitted");
    let demo = chat_demo(60_000, &[(0, "hello"), (60_000, "last")]);
    let path = write_bytes(dir.path(), "chat.dem", &demo.bytes);
    let output = run_cli(&["chat", &path.to_string_lossy(), "--include-end"]);
    assert_eq!(exit_code(&output), 0, "chat stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        format!(
            "{}\n{}\n",
            chat_line(0, 0, 0, demo.offsets[0], "hello"),
            chat_line(60_000, 1, 1, demo.offsets[1], "last")
        )
    );
}

#[test]
fn chat_include_end_before_the_end_exits_2() {
    let dir = synthetic_dir("chat-end-rejected");
    let demo = chat_demo(60_000, &[(0, "hello"), (60_000, "last")]);
    let path = write_bytes(dir.path(), "chat.dem", &demo.bytes);
    let output = run_cli(&[
        "chat",
        &path.to_string_lossy(),
        "--to",
        "10",
        "--include-end",
    ]);
    assert_eq!(
        exit_code(&output),
        2,
        "an early inclusive end is a user error"
    );
    assert!(
        stderr(&output).contains("inclusive endpoint is allowed only at the recording duration"),
        "stderr explains the rule: {}",
        stderr(&output)
    );
}

#[test]
fn voice_export_rejects_a_folder_that_contains_the_input() {
    let dir = synthetic_dir("voice-contains");
    let voice = dir.path().join("voice");
    std::fs::create_dir(&voice).expect("create voice folder");
    let demo = synthetic_demo(&voice, "clip.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let archive = dir.path().join("out.rustreplay");
    let output = run_cli(&[
        "export",
        &demo.to_string_lossy(),
        "-o",
        &archive.to_string_lossy(),
        "--map",
        &map.to_string_lossy(),
        "--export-voice",
        &voice.to_string_lossy(),
    ]);
    assert_eq!(exit_code(&output), 2, "the voice folder holds the input");
    assert!(
        stderr(&output).contains("voice export folder must not contain an input"),
        "stderr names the clash: {}",
        stderr(&output)
    );
    assert!(!archive.exists(), "no archive is written");
}

#[test]
fn voice_export_rejects_an_output_inside_the_voice_folder() {
    let dir = synthetic_dir("voice-output");
    let demo = synthetic_demo(dir.path(), "clip.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let voice = dir.path().join("voice");
    let archive = voice.join("out.rustreplay");
    let output = run_cli(&[
        "export",
        &demo.to_string_lossy(),
        "-o",
        &archive.to_string_lossy(),
        "--map",
        &map.to_string_lossy(),
        "--export-voice",
        &voice.to_string_lossy(),
    ]);
    assert_eq!(
        exit_code(&output),
        2,
        "the output is inside the voice folder"
    );
    assert!(
        stderr(&output).contains("voice export folder must not contain an input or the output"),
        "stderr names the clash: {}",
        stderr(&output)
    );
    assert!(!archive.exists(), "no archive is written");
}

#[test]
fn snapshot_writes_the_state_document() {
    let dir = synthetic_dir("snapshot-ok");
    let demo = synthetic_demo(dir.path(), "empty.dem");
    let map = synthetic_map(dir.path(), "test.map");
    let archive = dir.path().join("out.rustreplay");
    let exported = export_with_map(&demo, &map, &archive);
    assert_eq!(
        exit_code(&exported),
        0,
        "export stderr: {}",
        stderr(&exported)
    );
    let report = dir.path().join("snapshot.json");
    let output = run_cli(&[
        "snapshot",
        &archive.to_string_lossy(),
        "--at",
        "0",
        "-o",
        &report.to_string_lossy(),
    ]);
    assert_eq!(
        exit_code(&output),
        0,
        "snapshot stderr: {}",
        stderr(&output)
    );
    assert_eq!(stdout(&output), "");
    let snapshot = demo_parser_core::replay::ReplayArchive::open(&archive)
        .expect("open archive")
        .snapshot(0)
        .expect("snapshot");
    let want = format!(
        "{}\n",
        serde_json::to_string_pretty(&snapshot).expect("serialize snapshot")
    );
    assert_eq!(
        std::fs::read_to_string(&report).expect("snapshot output"),
        want
    );
}

#[test]
fn batch_progress_reports_each_file() {
    let dir = synthetic_dir("batch-progress");
    synthetic_demo(dir.path(), "a.dem");
    synthetic_demo(dir.path(), "b.dem");
    let out_dir = dir.path().join("out");
    let output = run_cli_in(
        dir.path(),
        &[
            "players",
            "a.dem",
            "b.dem",
            "-o",
            "out",
            "-v",
            "--progress",
            "json",
        ],
    );
    assert_eq!(exit_code(&output), 0, "players stderr: {}", stderr(&output));
    let text = stderr(&output);
    assert_eq!(
        text.matches("\"message\":\"reading ").count(),
        2,
        "one reading line per input: {text}"
    );
    assert_eq!(
        text.matches("\"message\":\"wrote 0 player(s)").count(),
        2,
        "one wrote line per input: {text}"
    );
    assert!(out_dir.is_dir(), "the batch folder exists");
}

/// Convert demos into the folder `packs` below `dir`.
fn convert(dir: &Path, inputs: &[&str], flags: &[&str]) -> Output {
    let mut args = vec!["export"];
    args.extend(inputs);
    args.extend(["-o", "packs"]);
    args.extend(flags);
    run_cli_in(dir, &args)
}

fn json_lines(output: &Output) -> Vec<serde_json::Value> {
    stdout(output)
        .lines()
        .map(|line| serde_json::from_str(line).expect("json line"))
        .collect()
}

#[test]
fn converted_demos_come_back_byte_for_byte() {
    let dir = synthetic_dir("pack-roundtrip");
    let first = chat_demo(60_000, &[(1_000, "hello"), (2_000, "world")]).bytes;
    write_bytes(dir.path(), "a.dem", &first);
    write_bytes(dir.path(), "b.dem", b"no demo at all");
    let output = convert(dir.path(), &["*.dem"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let lines = json_lines(&output);
    let broken = lines.iter().find(|line| line["index"] == 1).expect("b.dem");
    assert!(broken["noReplay"].is_string(), "{broken}");
    assert_eq!(broken["inputBytes"], 14);

    let output = run_cli_in(dir.path(), &["verify", "packs/*.rustpack"]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let output = run_cli_in(dir.path(), &["restore", "packs/*.rustpack", "-o", "back"]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    for name in ["a.dem", "b.dem"] {
        let path = |folder: &str| dir.path().join(folder).join(name);
        let (old, new) = (path(""), path("back"));
        let bytes = |path: &Path| std::fs::read(path).expect("read");
        assert_eq!(bytes(&old), bytes(&new), "{name}");
        let time = |path: &Path| {
            std::fs::metadata(path)
                .expect("file")
                .modified()
                .expect("time")
        };
        assert_eq!(time(&old), time(&new), "{name}");
    }

    let chat = |input: &str| stdout(&run_cli_in(dir.path(), &["chat", input]));
    assert_eq!(chat("packs/a.rustpack"), chat("a.dem"));
    let output = run_cli_in(dir.path(), &["inspect", "packs/a.rustpack"]);
    let facts: serde_json::Value = serde_json::from_str(&stdout(&output)).expect("json");
    assert_eq!(facts["demo"]["name"], "a.dem");
    assert_eq!(facts["replay"]["manifest"]["durationMs"], 60_000);
    let output = run_cli_in(dir.path(), &["snapshot", "packs/a.rustpack", "--at", "1"]);
    assert_eq!(exit_code(&output), 2);
    assert!(stderr(&output).contains("--format rustreplay"));
}

#[test]
fn a_second_conversion_skips_and_never_replaces_another_demo() {
    let dir = synthetic_dir("pack-again");
    synthetic_demo(dir.path(), "a.dem");
    let again = |flags: &[&str]| {
        let output = convert(dir.path(), &["a.dem"], flags);
        (exit_code(&output), json_lines(&output), stderr(&output))
    };
    std::fs::create_dir(dir.path().join("packs")).expect("folder");
    assert_eq!(again(&["--contents", "demo"]).1[0]["skipped"], false);
    assert_eq!(again(&["--contents", "demo"]).1[0]["skipped"], true);
    // A fuller file replaces the smaller one, but not the other way.
    assert_eq!(again(&[]).1[0]["skipped"], false);
    assert_eq!(again(&[]).1[0]["skipped"], true);
    assert_eq!(again(&["--contents", "demo"]).1[0]["skipped"], true);
    assert_eq!(again(&["--overwrite"]).1[0]["skipped"], false);
    let (code, lines, _) = again(&["--contents", "replay"]);
    assert_eq!((code, &lines[0]["skipped"]), (0, &false.into()));
    assert!(dir.path().join("packs/a-replay.rustpack").is_file());

    // Another demo with this name: the file may be the only copy of the first.
    let pack = std::fs::read(dir.path().join("packs/a.rustpack")).expect("pack");
    write_bytes(
        dir.path(),
        "a.dem",
        &chat_demo(60_000, &[(1_000, "x")]).bytes,
    );
    let (code, _, error) = again(&[]);
    assert_eq!(code, 2);
    assert!(error.contains("--overwrite"), "{error}");
    assert_eq!(
        std::fs::read(dir.path().join("packs/a.rustpack")).expect("pack"),
        pack
    );
    let output = run_cli_in(dir.path(), &["restore", "packs/a.rustpack", "-o", "a.dem"]);
    assert_eq!(exit_code(&output), 2);
    assert!(
        stderr(&output).contains("already exists"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn damaged_files_and_a_failed_demo_do_not_stop_the_others() {
    let dir = synthetic_dir("pack-damage");
    synthetic_demo(dir.path(), "a.dem");
    synthetic_demo(dir.path(), "c.dem");
    write_bytes(dir.path(), "list.txt", b"a.dem\nmissing.dem\nc.dem\n");
    let output = convert(dir.path(), &["--input-list", "list.txt"], &[]);
    assert_eq!(exit_code(&output), 2);
    assert!(stderr(&output).contains("missing.dem"));
    assert_eq!(json_lines(&output).len(), 2);

    let pack = dir.path().join("packs/a.rustpack");
    let mut bytes = std::fs::read(&pack).expect("pack");
    bytes[40] ^= 1;
    std::fs::write(&pack, &bytes).expect("write");
    std::fs::write(dir.path().join("packs/b.rustpack"), &bytes[..90]).expect("write");
    let output = run_cli_in(dir.path(), &["verify", "packs/*.rustpack"]);
    assert_eq!(exit_code(&output), 2);
    let errors = stderr(&output);
    assert!(errors.contains("does not match its checksum"), "{errors}");
    assert!(errors.contains("the file is incomplete"), "{errors}");
    assert_eq!(json_lines(&output).len(), 1);
}

#[test]
fn a_rust_folder_supplies_the_demo() {
    let dir = tempfile::tempdir().expect("temp dir");
    let client = dir.path().join("Rust");
    std::fs::create_dir_all(client.join("Demos")).expect("demo folder");
    std::fs::create_dir_all(client.join("Bundles")).expect("bundle folder");
    std::fs::write(client.join("RustClient.exe"), b"").expect("client");
    std::fs::write(client.join("Demos").join("broken.dem"), b"x").expect("demo");
    let inside = client.join("Demos");
    let inside = inside.to_str().expect("path text");

    let output = run_cli(&["assets", "client", inside]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let line: serde_json::Value = serde_json::from_str(&stdout(&output)).expect("one JSON line");
    assert_eq!(line["assets"], "unityBundles");
    assert_eq!(line["maps"], serde_json::Value::Null);

    let map = |name| {
        run_cli_in(
            dir.path(),
            &["map", name, "--cache-dir", "c", "--rust-dir", inside],
        )
    };
    let (found, missing) = (stderr(&map("broken.dem")), stderr(&map("other.dem")));
    assert!(!found.contains("not found"), "{found}");
    assert_ne!(found, missing);

    let nowhere = run_cli(&[
        "assets",
        "client",
        dir.path().join("none").to_str().expect("path"),
    ]);
    assert_eq!(exit_code(&nowhere), 2);
}
