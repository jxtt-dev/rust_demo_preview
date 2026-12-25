# Direct demo playback

The viewer can play a `.dem` file without an export. The launcher decodes the
demo in its own process, and the viewer reads the decoded timeline from the
launcher's viewer server while the decode still runs. The result is the same
state that the exported `.rustreplay` gives.

The browser alone cannot do this. A `.dem` file needs the launcher; without it,
the viewer says so and opens only `.rustpack` and `.rustreplay` files.

A [`.rustpack`](rustpack-format.md) holds a finished session. The browser reads a picked file
itself. A file of the output folder plays through a session, so the browser loads only the parts
that it needs.

## Parts

| Part | Task |
| --- | --- |
| `crates\core\src\replay\export\pipeline\live.rs` (`LiveReplay`) | Decode a demo with the export pipeline and keep the timeline in memory |
| `crates\launcher\src\live.rs` (`LiveSessions`) | Open and close sessions, find the terrain |
| `crates\launcher\src\viewer_server\api.rs` | The requests below |
| `demo_viewer\src\replay\liveArchive.ts` (`LiveArchive`) | Read a session through the same `ReplaySource` interface as an archive |

A live session uses the wave decoder, the normalizer, and the limits of the
export. Only the end differs: rows go into memory in a compact form instead of a
ZIP archive.

## Session

- The launcher holds two decoded sessions and eight pack files at most. A decoded
  session can use several times the size of its demo in memory; a pack file uses
  almost none. A pack file without a replay is decoded like a demo. A session belongs to the viewer tab that opened
  it. It ends five seconds after its last update stream closes.
- The first frame needs only the first part of the timeline. A seek past the
  decoded part waits until that part is there.
- Terrain loads on its own thread and arrives later. It comes from the map file,
  or, without one, from the ground points in this and other recordings of the map.
  When both fail, the demo plays without terrain. Five seconds later the exact map
  of a Rust install is copied into the map cache, on a thread with low priority.
- A demo that breaks off stays playable up to that point, and the viewer lists
  the problem as a coverage warning.

## Requests

The server listens on `127.0.0.1` only, and checks `Host`, `Origin`, and
`Sec-Fetch-Site` for every request. A session id has 128 random bits. A request
can open only a demo that the demo folder lists, or bytes that the page sends.

| Request | Reply |
| --- | --- |
| `GET /api/demos` | `{"demos":[{"name","mtime","size_bytes"}]}` of the demo folder |
| `POST /api/live?demo=<name>` | Open a demo of the demo folder or a pack file of the output folder: `{"id"}` |
| `POST /api/live` with the file as the body | Open these bytes. `Content-Length` is required, and 2.5 GB is the limit |
| `GET /api/live/<id>/updates?from=<n>` | Update lines from number `n` on. The reply stays open and keeps the session |
| `GET /api/live/<id>/events?from=<a>&to=<b>` | Event chunks `a` to `b`, 256 at most |
| `GET /api/live/<id>/file?from=<a>&to=<b>` | Bytes of the pack file, 64 MiB at most |
| `GET /api/live/<id>/checkpoint?base=<a>&index=<b>` | Change from checkpoint `a` to checkpoint `b` |
| `GET /api/live/<id>/terrain/metadata`, `heights`, or `surface` | One terrain file as in an archive |

An error reply is `{"error":"<message>"}`. `POST` needs an `Origin` header with
the server's own address.

The viewer opens a demo of the demo folder with `?demo=<name>` in its address.
The **Watch** button of the launcher uses this address.

## Update lines

Each line is one JSON object. Fields have the meaning that
[replay-format.md](replay-format.md) gives them.

| `type` | Content |
| --- | --- |
| `file` | `bytes`. The session is a pack file, which the viewer reads with `file` requests. The only line of such a session |
| `open` | `manifest` without timeline entries and coverage. The first line of a decoded demo |
| `events` | `entries`: one `[firstTMs, lastTMs, firstSeq, lastSeq, records, bytes]` per new chunk, and `chat`: the chat events in them |
| `activity` | `rows` of the activity log |
| `checkpoint` | `tMs`, `afterSeq`, `entities` of the next 30-second checkpoint |
| `players` | `players` and `recorderId`. Sent early with the players so far, and again at the end |
| `terrain` | `present`, `decor`, `warnings`. When `present` is true, the terrain files can be read |
| `done` | `coverage`. The timeline is complete |
| `error` | `message`. The decode stopped, and earlier parts stay readable |

The events of one decode step come before its activity rows and its checkpoint.
An `events`, `activity`, `checkpoint`, or `done` line therefore confirms that
everything before the previous events is complete.

Checkpoint 0 is the empty world. The first chunk of a checkpoint reply holds the
keys of removed entities, and the others hold the changed
`{entity, components}` rows.

## Chunk layout

Events and checkpoints use packed rows, because reading them takes a fraction of
the time that JSON text needs. A reply is a list of chunks. All numbers are
little-endian.

| Bytes | Content |
| --- | --- |
| 0 to 15 | Four `u32`: chunk size, row count, offset of the strings, offset of the shapes |
| 16 to strings | Rows, one value each |
| strings to shapes | JSON array of the strings that the rows use |
| shapes to end | JSON array of key lists, one per object shape |

Each value starts with a tag byte:

| Tag | Value |
| --- | --- |
| `0`, `1`, `2` | `null`, `false`, `true` |
| `3`, `4` | Unsigned integer, or negative integer as its absolute value, as a varint |
| `5` | `f64` |
| `6` | String, varint index |
| `7` | Array, varint length, then the items |
| `8` | Object, `u16` shape index, then one value per key |
| `9` | Array with three items |
| `0x10` + e | `i32` divided by 10^e, for a decimal number with e digits after the point |
| `0x40` + i | String with an index below 64 |
| `0x80` + n | Integer below 128 |

The `source` field of an event is left out, because the viewer does not use it.
`crates\core\tests\fixtures\live-chunk.json` holds one chunk and its rows; the
tests of both sides read it.

## Test server

`RustDemoPreview.exe --serve <project folder> <demo folder> <maps folder> <port>`
starts the viewer server without the launcher window. It writes the request log
to standard output and stops when standard input closes. The maps folder is also
the map cache, so a downloaded map is written there. It does not copy maps of a
Rust install.
