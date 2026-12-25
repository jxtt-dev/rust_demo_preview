//! API tests over a real socket.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::live::LiveSessions;
use crate::live::tests::empty_demo;
use crate::viewer_server::{ViewerLog, ViewerServer};

struct Site {
    root: tempfile::TempDir,
    sessions: Arc<LiveSessions>,
    server: ViewerServer,
}

fn site() -> Site {
    let root = tempfile::tempdir().expect("root dir");
    for folder in ["public", "dist", "demos", "maps"] {
        std::fs::create_dir(root.path().join(folder)).expect("folder");
    }
    std::fs::write(root.path().join("public/index.html"), b"page").expect("page");
    std::fs::write(root.path().join("demos/a b.dem"), empty_demo()).expect("demo");
    std::fs::write(root.path().join("secret.dem"), empty_demo()).expect("other demo");
    let sessions = Arc::new(LiveSessions::new(
        root.path().join("demos"),
        demo_parser_assets::map::MapSettings::default(),
    ));
    let mut server = ViewerServer::new(
        root.path().join("public"),
        root.path().join("dist"),
        0,
        ViewerLog::new(|_| {}),
        Arc::clone(&sessions),
    );
    server.start().expect("start");
    Site {
        root,
        sessions,
        server,
    }
}

impl Site {
    /// Send one request and return the open socket.
    fn send(&self, head: &str, headers: &str, body: &[u8]) -> TcpStream {
        let port = self.server.port();
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        write!(
            stream,
            "{head} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{headers}\r\n"
        )
        .expect("head");
        // The server may refuse a large body before it is complete.
        let _ = stream.write_all(body);
        stream
    }

    fn call(&self, head: &str, headers: &str, body: &[u8]) -> (u16, Vec<u8>) {
        let mut response = Vec::new();
        self.send(head, headers, body)
            .read_to_end(&mut response)
            .expect("response");
        let end = response
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("headers");
        let status = std::str::from_utf8(&response[9..12]).expect("status");
        (
            status.parse().expect("number"),
            response[end + 4..].to_vec(),
        )
    }

    fn origin(&self) -> String {
        format!("Origin: http://127.0.0.1:{}\r\n", self.server.port())
    }

    fn post(&self, target: &str, body: &[u8]) -> (u16, Value) {
        let headers = format!("{}Content-Length: {}\r\n", self.origin(), body.len());
        let (status, body) = self.call(&format!("POST {target}"), &headers, body);
        (status, serde_json::from_slice(&body).expect("json"))
    }

    fn get(&self, target: &str) -> (u16, Vec<u8>) {
        self.call(&format!("GET {target}"), "", b"")
    }

    /// Open the stream and read lines until the demo is decoded.
    fn follow(&self, id: &str) -> (BufReader<TcpStream>, Vec<Value>) {
        let stream = self.send(&format!("GET /api/live/{id}/updates?from=0"), "", b"");
        let mut reader = BufReader::new(stream);
        let mut lines = Vec::new();
        loop {
            let mut line = String::new();
            assert!(
                reader.read_line(&mut line).expect("line") > 0,
                "the stream ended"
            );
            if line.starts_with('{') {
                let update: Value = serde_json::from_str(&line).expect("update");
                let done = update["type"] == "done";
                lines.push(update);
                if done {
                    return (reader, lines);
                }
            }
        }
    }
}

fn id(reply: &Value) -> &str {
    reply["id"].as_str().expect("session id")
}

#[test]
fn a_demo_opens_by_name_and_by_upload() {
    let site = site();
    let (status, list) = site.get("/api/demos");
    assert_eq!(status, 200);
    let list: Value = serde_json::from_slice(&list).expect("json");
    assert_eq!(list["demos"][0]["name"], "a b.dem");
    assert_eq!(list["demos"].as_array().expect("list").len(), 1);

    let (status, named) = site.post("/api/live?demo=a%20b.dem", b"");
    assert_eq!(status, 200, "{named}");
    let (status, sent) = site.post("/api/live", &empty_demo());
    assert_eq!(status, 200, "{sent}");
    for reply in [&named, &sent] {
        let (_stream, updates) = site.follow(id(reply));
        assert_eq!(updates[0]["type"], "open");
        assert_eq!(updates[0]["manifest"]["durationMs"], 1000);
        let path = format!("/api/live/{}", id(reply));
        let (status, body) = site.get(&format!("{path}/checkpoint?base=0&index=0"));
        assert_eq!(status, 200);
        assert_eq!(
            body[..4],
            u32::try_from(body.len()).expect("small").to_le_bytes()
        );
        for missing in [
            "events?from=0&to=0",
            "terrain/heights",
            "checkpoint?base=0",
            "other",
        ] {
            assert_eq!(site.get(&format!("{path}/{missing}")).0, 404, "{missing}");
        }
    }
}

#[test]
fn only_the_viewer_page_opens_demos() {
    let site = site();
    let length = "Content-Length: 0\r\n";
    let post = |headers: &str| site.call("POST /api/live?demo=a%20b.dem", headers, b"").0;
    assert_eq!(post(length), 403, "no origin");
    assert_eq!(
        post(&format!("Origin: http://evil.example\r\n{length}")),
        403
    );
    assert_eq!(post(&format!("Origin: null\r\n{length}")), 403);
    let cross_site = format!("{}Sec-Fetch-Site: cross-site\r\n{length}", site.origin());
    assert_eq!(post(&cross_site), 403);
    let foreign = site.call("GET /api/demos", "Sec-Fetch-Site: cross-site\r\n", b"");
    assert_eq!(foreign.0, 403);
    assert_eq!(post(&format!("{}{length}", site.origin())), 200);
}

#[test]
fn other_files_and_bad_bodies_are_refused() {
    let site = site();
    for name in [
        "..%2Fsecret.dem",
        "%2E%2E%5Csecret.dem",
        "C%3A%5Cx.dem",
        "missing.dem",
    ] {
        assert_eq!(
            site.post(&format!("/api/live?demo={name}"), b"").0,
            404,
            "{name}"
        );
    }
    let (status, reply) = site.post("/api/live", b"no demo");
    assert_eq!(status, 400);
    assert!(
        reply["error"]
            .as_str()
            .expect("text")
            .starts_with("Cannot open")
    );

    let too_large = format!("{}Content-Length: 99999999999\r\n", site.origin());
    assert_eq!(site.call("POST /api/live", &too_large, &[0; 1000]).0, 400);
    assert_eq!(
        site.call("POST /api/live", &site.origin(), b"").0,
        400,
        "no size"
    );
    let chunked = format!("{}Transfer-Encoding: chunked\r\n", site.origin());
    assert_eq!(site.call("POST /api/live", &chunked, b"").0, 400);
    assert_eq!(site.call("DELETE /api/live", &site.origin(), b"").0, 405);
    let guess = format!("/api/live/{}/updates?from=0", "0".repeat(32));
    assert_eq!(site.get(&guess).0, 404);
}

#[test]
fn open_streams_leave_room_for_files_and_end_at_stop() {
    let mut site = site();
    let (_, reply) = site.post("/api/live?demo=a%20b.dem", b"");
    let streams: Vec<_> = (0..8).map(|_| site.follow(id(&reply)).0).collect();
    let ninth = format!("/api/live/{}/updates?from=0", id(&reply));
    assert_eq!(site.get(&ninth).0, 404, "streams are limited");
    let started = Instant::now();
    assert_eq!(site.get("/").0, 200);
    assert!(started.elapsed() < Duration::from_secs(1));
    let started = Instant::now();
    site.server.stop();
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    drop(streams);
}

#[test]
fn a_session_ends_when_its_stream_closes() {
    let site = site();
    let (_, first) = site.post("/api/live?demo=a%20b.dem", b"");
    let (stream, _) = site.follow(id(&first));
    let (_, second) = site.post("/api/live?demo=a%20b.dem", b"");
    let (_kept, _) = site.follow(id(&second));
    assert_eq!(site.post("/api/live?demo=a%20b.dem", b"").0, 503);
    drop(stream);
    let deadline = Instant::now() + Duration::from_secs(5);
    while site.post("/api/live?demo=a%20b.dem", b"").0 != 200 {
        assert!(Instant::now() < deadline, "the closed tab keeps its demo");
        std::thread::sleep(Duration::from_millis(20));
    }
    let gone = format!("/api/live/{}/checkpoint?base=0&index=0", id(&first));
    assert_eq!(site.get(&gone).0, 404);
}

#[test]
fn a_pack_file_is_read_in_ranges() {
    use demo_parser_core::replay::{PackContents, pack_demo};

    let site = site();
    let demo = site.root.path().join("demos").join("a b.dem");
    let packs = site.root.path().join("packs");
    let pack = packs.join("a.rustpack");
    let convert = |pack: &std::path::Path, contents| {
        pack_demo(&demo, pack, contents, |_, _| Ok(None), &|_| ()).expect("converts");
    };
    convert(&pack, PackContents::Full);
    assert_eq!(
        site.post("/api/live?demo=a.rustpack", b"").0,
        404,
        "unknown folder"
    );
    site.sessions.set_pack_dir(&packs);
    let (status, reply) = site.post("/api/live?demo=a.rustpack", b"");
    assert_eq!(status, 200, "{reply}");
    let path = format!("/api/live/{}", id(&reply));
    let stream = site.send(&format!("GET {path}/updates?from=0"), "", b"");
    let mut line = String::new();
    let mut lines = BufReader::new(&stream);
    while !line.starts_with('{') {
        line.clear();
        assert!(lines.read_line(&mut line).expect("line") > 0);
    }
    let update: Value = serde_json::from_str(&line).expect("update");
    let bytes = std::fs::read(&pack).expect("pack");
    assert_eq!(update["type"], "file");
    assert_eq!(update["bytes"], bytes.len());

    let (status, body) = site.get(&format!("{path}/file?from=2&to=30"));
    assert_eq!((status, &body[..]), (200, &bytes[2..30]));
    for wrong in [
        format!("file?from=0&to={}", bytes.len() + 1),
        "file?from=9&to=3".to_owned(),
        "file?from=-1&to=3".to_owned(),
        "file?from=0&to=99999999999999999999".to_owned(),
        "file".to_owned(),
        "events?from=0&to=0".to_owned(),
    ] {
        assert_eq!(site.get(&format!("{path}/{wrong}")).0, 404, "{wrong}");
    }

    // Without a replay, the recorded demo inside is decoded.
    convert(&packs.join("b.rustpack"), PackContents::Original);
    let (status, reply) = site.post("/api/live?demo=b.rustpack", b"");
    assert_eq!(status, 200, "{reply}");
    let (_stream, updates) = site.follow(id(&reply));
    assert_eq!(updates[0]["manifest"]["durationMs"], 1000);
}
