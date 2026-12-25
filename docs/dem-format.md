# The `.dem` recording format

A Rust demo is a recording of the network packets that the game client received from the server,
plus a small header. The game plays a demo by feeding those packets back into the client. This
project reads the same packets without the game and turns them into a `.rustreplay` archive for
the browser viewer.

This document has two parts:

1. [File layout](#file-layout) and [packet types](#packet-types): the bytes in a `.dem` file.
2. [How the parser reads a demo](#how-the-parser-reads-a-demo): the pipeline in `crates/core`
   that turns packets into replay events.

Facepunch does not publish this format. Everything here comes from reverse engineering and tests
on real recordings. The protobuf field numbers, packet type numbers, and RPC method IDs have no
official source, and a game update can change them. When that happens, the parser loses the
affected data until its tables are updated.

## Conventions

- Fixed-size integers and floats are little-endian.
- Most structured payloads are protobuf. The repository has no `.proto` files: the decoders in
  `crates/core/src/decode/` hard-code the field numbers.
- The protobuf reader accepts wire types 0 (varint), 1 (fixed64), 2 (length-delimited), and
  5 (fixed32). Groups (wire types 3 and 4) and field number 0 are rejected.
- Protobuf lets a writer omit a field. The parser keeps "omitted" and "sent as zero" apart,
  because they mean different things in a replay. See [Absent is not zero](#absent-is-not-zero).

## File layout

```text
magic           17 bytes    0x10 "RUST DEMO FORMAT"
header length   u32
header          protobuf    "header length" bytes
records                     one per packet, in time order
end byte        u8          0x00
```

### Header

| Field | Wire type | Meaning | Use |
| --- | --- | --- | --- |
| 1 | varint | Container version | Required. Must be 3 |
| 2 | length-delimited | Map name | Map identity, manifest |
| 3 | varint | Map seed | Map identity, manifest |
| 4 | varint | Map size in metres | Map identity. Must match the `.map` file |
| 5 | length-delimited | Map checksum text | Map identity, manifest |
| 6 | varint | Steam ID of the recording player | Binds the recorder's entity. 0 means unknown |
| 7 | length-delimited | Vector: position at the recording start | Not used |
| 8 | length-delimited | Vector: view rotation or direction, only in some recordings | Not used |
| 9 | length-delimited | Map download URL | Map download |
| 10 | varint | Recording time, raw | Copied to the manifest as text; not decoded |
| 11 | varint | Duration in milliseconds | Required. 0 through 2,700,000 (45 minutes) |

Fields 7, 8, and 12 (length-delimited) and 13 and 14 (varint) are type-checked and ignored. The
meaning of 7 and 8 comes from the values in 21 recordings, and none of those has 12, 13, or 14.
Other unknown fields are skipped. The header payload is 1 byte to 1 MiB.

The checksum in field 5 is an MD5 over the placed objects of the map, so it can be compared with a
local `.map` file. Fields 2, 3, 4, 5, and 9 identify the map. `map-format.md` (section "How the parser finds the
map") explains how they become a cache key and a download.

### Records

```text
u8      0x00            leading zero
u32     size            type byte + body
i64     time            milliseconds since recording start
u8      type            packet type
[u8]    body            size - 1 bytes
u8      0x00            trailing zero
```

Records follow each other directly, so two zero bytes sit between consecutive records (one
trailing, one leading). After the last record the file has a single extra `0x00`. A zero byte at
the last file offset marks the end.

The frame of every record is validated before any body is decoded:

- `size` is 1 through 64 MiB (`MAX_PACKET_BYTES`), and the record ends inside the file.
- `time` is non-negative, at most the header duration, and never less than the previous
  record's time. Equal times are common.
- The leading and trailing bytes are zero.
- At most 40,000,000 records (`MAX_RECORDS`) and 2.5 GB per file (`MAX_INPUT_BYTES`).

A frame error is fatal and reports the byte offset. A malformed *body* inside a valid frame is
not fatal; see [Step 2](#step-2-decode).

## Packet types

| Type | Name | Body | Replay output |
| --- | --- | --- | --- |
| 145 | Entities | `u32` prefix + protobuf | Entity spawns and patches, ownership stats |
| 146 | Entity removal | Fixed, 9 bytes | `entity.remove` |
| 147 | Group token | Fixed, 12 bytes | `group.event` |
| 148, 159, 160 | Connection token | Fixed, 4 bytes | `token.event` |
| 149 | RPC | Fixed prefix + protobuf | Inventory updates, ownership stats |
| 150 | Entity position | Fixed, 36 or 44 bytes | Transform updates |
| 152 | Console command | Length-prefixed text | `chat.message` |
| 153 | Effect | Protobuf | `fx.event` |
| 155 | Player tick | Protobuf | The recorder's movement |
| 161 | Voice | Fixed prefix + payload | `voice.event` |
| 163 | Entity flags | Fixed, 12 bytes | `flags.event` |
| 165 | Convar dump | Length-prefixed strings | `convar.event` |
| 168 | Entity sync | Fixed prefix + 4, 8, or more bytes | `sync.event` |

Other types are counted and skipped. The coverage report lists them with status `unknown`.

A **network ID** is the server's ID for an entity. Most packets use it as a `u64`; flags, sync,
and group tokens carry it as a `u32`. An ID can come back after a removal, which the parser
handles with [entity keys](#step-3-normalize).

### 145: Entities

```text
u32         prefix word (ignored)
protobuf    Entity message, terminated by a 0x00 key byte
```

The game builds entities from a class hierarchy (`BaseNetworkable`, `BaseEntity`, `BasePlayer`,
...), and each class serializes into its own sub-message field. Selected fields:

| Field | Sub-message | Extracted |
| --- | --- | --- |
| 1 | `BaseNetworkable` | Network ID (required), network group, prefab ID |
| 2 | `BaseEntity` | Position, rotation, entity flags, skin ID |
| 3 | `BasePlayer` | Steam ID, name, clan, team, held item, inventory, metabolism, model state, player flags, health |
| 5 | `BaseResource` | Resource stage and health |
| 6 | `BuildingBlock` | Grade, model ID, demolish flag |
| 10 | `ParentInfo` | Parent entity |
| 12 | `CodeLock` | Code and authorization flags |
| 24 | `BaseCombat` | Combat state, health |
| 29 | `BaseVehicle` | Mount points |
| 45 | `IOEntity` | Electrical and pipe links |
| 211 | `BaseMountable` | Mount state |

About 60 fields are known, mostly vehicle and weapon types; the full table is at the top of
`crates/core/src/decode/entity.rs`. Each known field may appear once. Unknown fields are skipped
and reported in `coverage.unsupportedFields`.

The prefab ID is resolved against the pinned catalog `crates/core/data/prefabs.json`. Unknown
IDs go to `coverage.unknownPrefabIds`.

### 146: Entity removal

`[u64 network ID][u8 mode]`. The mode is kept as `rawMode`; its meaning is unknown.

### 147, 148, 159, 160: Tokens

Group token: `[u32 target][u32 0][u32 token]`. Connection token: `[u32 token]`. Kept as raw
values; their game meaning is undocumented. Types 159 and 160 are read like 148 because they
share its 4-byte body. No source confirms this.

### 149: RPC

```text
u64         target network ID
u32         method ID (hash of the method name)
protobuf    arguments
```

| Method ID | Method | Use |
| --- | --- | --- |
| 1,571,447,769 | `UpdateItemContainer` | Container contents; builds player inventory. Only update type 1 is handled |
| 3,559,537,971 | `UpdateItem` | One item; ownership stats only |
| 1,779,218,792 | Not known | New `ModelState` of the player in the target field; the arguments are its fields. Used only for approximate terrain |

Other methods are skipped and reported. Full inventory and health exist only for the recording
player; the viewer shows other players as `unknown`.

**Plant list.** Method ID 2,644,606,552 lists every tree and bush of the whole map, not only the
ones near the recorder. All 21 checked recordings have it in the first 52 ms, with 35,000 to
130,000 plants split over many packets. The replay does not use it, but an export without a map
file rebuilds the ground from it (`map-format.md`, section "Approximate terrain"). Positions are
half-precision floats. The method name is not known, and the two forms of the arguments were found
from the data:

- Older recordings (April to October 2026): field 1 repeats one message per plant: 1 network ID,
  2 prefab ID, 3 a message with x, y, and z as varints that hold the half-precision bits, 4 scale
  as `fixed32`.
- A recording from December 2026 has columns: 1 repeats a table of prefab IDs, 2 the network ID
  steps (the first one is the ID itself), 3 an index into the table, 4 all positions as bytes,
  6 per plant, and 5 the scale as `fixed32`.

### 150: Entity position

| Offset | Field | Type |
| --- | --- | --- |
| 0 | Network ID | `u64` |
| 8 | Position | 3 × `f32` |
| 20 | Rotation | 3 × `f32` |
| 32 | Sample time | `f32`, ignored |
| 36 | Parent network ID | `u64`, 44-byte form only |

Any other body length is an error.

### 152: Console command

`[u32 length][UTF-8 text]`. Only two commands are parsed; the rest are counted and skipped:

```text
chat.add  <channel> <steam id> <message>
chat.add2 <channel> <steam id> <message> <name> <2 or 3 display args>
```

Arguments are space-separated; double quotes group spaces and `\"` escapes a quote. Channel must
be a canonical `i32` and the Steam ID a canonical `u64`. Unparseable chat lines are counted as
`ConsoleCommand.chatUnparsed` and skipped.

### 153: Effect

Protobuf `EffectData`. Field 2, the pooled string ID, is required; its name is looked up in
`crates/core/data/pooled_strings.json` (source not recorded). Other fields carry the effect
type, origin, normal, scale, target entity, bone, source Steam ID, distance override, and source
entity. The viewer does not render effects.

### 155: Player tick

Protobuf terminated by a `0x00` key byte:

| Field | Wire type | Meaning |
| --- | --- | --- |
| 2 | length-delimited | Position |
| 4 | length-delimited | Model state |
| 7 | varint | Parent network ID |

A tick carries no entity ID. It belongs to the recorder, which the parser binds through header
field 6. Many demos leave that field empty. Then the first player that arrives with its own main
inventory is the recorder, because a client receives that container for its own player only. Ticks
before that are unbound, and the coverage report records a `tickParent` gap.

### 161: Voice

`[u32 speaker][u32 0][u32 payload length][payload]`, where the length must equal the remaining
bytes. Audio is not decoded; the replay stores the speaker and byte count. `--export-voice` dumps
the raw bodies.

### 163: Entity flags

`[u32 target][u32 0][u32 flags]`.

### 165: Convar dump

`[u32 count]` then `count` × `[u32 len][name][u32 len][value]`. Trailing bytes are an error.

### 168: Entity sync

Starts with `[u32 target][u32 0][u32 kind]`; the remaining length selects the form:

- **4 bytes:** kind 2 is an `f32`; kinds 1 and 128 are a raw `u32`. Other kinds are rejected.
- **8 bytes:** two `u32` words. Kind 1 means a secondary ID followed by a zero word.
- **Longer:** named form for kinds 3, 7, 11, and 15: a word, a length-prefixed UTF-8 name, then a
  presence byte if kind bit `0x4` is set and a secondary ID if bit `0x8` is set.

Kind semantics are unknown; the replay keeps the raw kind and value.

## How the parser reads a demo

```text
 .dem
  |  1. read + scan       demo/
  v
 Vec<RecordSlice>
  |  2. decode            decode/       (parallel)
  v
 observations
  |  3. normalize         state/        (single thread, record order)
  v
 events + World
  |  4. write             replay/export/
  v
 .rustreplay
```

All paths are under `crates/core/src/`.

### Step 1: Read and scan

`export` reads the whole file into memory, then `scan_demo_bytes` (`demo/scan.rs`) validates the
prefix, header, and every frame, and returns one `RecordSlice` per record (ordinal, offset, time,
type, body range). Bodies are not touched yet, and later stages borrow them from the buffer
without copying. Peak export memory is about 6 to 7 times the demo size.

`chat` and `players` on a `.dem` run steps 1 to 3 and skip step 4, so they need no map. `trim`
never decodes the world: it streams records with `DemoReader` (`demo/stream.rs`), which applies
the same frame checks, and writes a new `.dem`.

### Step 2: Decode

`Decoder` (`decode/decoder.rs`) maps each record to zero or more `Observation` values, typed
descriptions of what one packet said. Packets are independent at this stage, so slices are
decoded with rayon in chunks of 8,192 and reassembled in record order. Voice export is the
exception: it appends to files, so it runs sequentially.

Bodies are parsed with `WireReader` (`wire.rs`), a protobuf reader for untrusted input:

- Every read is bounds-checked, and errors carry the absolute file offset.
- A work budget caps parsing effort per record. It scales with body size (4 units per byte,
  minimum 100,000), so valid large records still fit.
- Sub-message nesting is capped at 64.
- Known fields must have the expected wire type and must not repeat.

A malformed body of a known type does not stop the export. The decoder discards that record's
partial observations, records a `decodeFailure` gap and a warning (type, record offset, failure
offset, reason), and moves on.

The decoder also accumulates coverage: per-type packet counts, skipped field names, unknown
prefab IDs, and gaps. Worker sessions are merged at the end.

#### Absent is not zero

Decoded fields are tri-state: absent, or present with a value (`Option` and `Supplied` in
`decode/fields.rs` and `decode/partial.rs`). An omitted health becomes `null` in the replay,
never `0`.

Vector axes are the exception. The game's serializer leaves out a zero axis and reads a
missing axis as zero, so the decoder writes `0` for it. A position sent as only x and z
becomes `[1.0, 0.0, 2.0]`. A zero `BaseEntity` position or rotation is left out completely,
so the decoder writes `[0.0, 0.0, 0.0]` for it.

### Step 3: Normalize

`Normalizer` (`state/normalizer.rs`) consumes observations in record order and maintains a
`World` (`state/world.rs`) of live entities and their components. It emits:

- `entity.spawn` for an entity not yet in the world, with all its components.
- `entity.patch` with only the changed components in `set` and the removed ones in `clear`. No
  change means no event.
- `entity.remove` for a removal packet.
- One event each for chat, effects, convars, flags, sync, tokens, voice, and ownership stats.

Each event gets `tMs` (record time), a gapless `seq` starting at 0, and a `source` (record
ordinal, offset, raw type, sub-event index).

**Entity keys.** A network ID can be reused after a removal, so each lifetime gets a key
`network:generation`: `51234:0`, then `51234:1`, and so on.

Merge rules:

- **Entities packets are full snapshots.** A component the entity had but the packet omits is
  cleared. On real demos the component set is stable, and what disappears is real (unparent,
  dismount). `transform` is the exception: position packets and ticks also move entities, so an
  omitted transform keeps its last value.
- **Position sources are ranked.** The recorder's own tick wins for the recorder; otherwise a
  type 150 position beats the position inside an Entities packet. A change of source or space
  bumps `transform.segment` and sets `discontinuity`, so the viewer does not draw a movement
  across the jump. The first position packet after a spawn is the exception: nothing jumped there.
- **Pre-spawn updates are buffered** and merged into the spawn when it arrives.
- **Links are resolved to keys.** Raw IDs (parent, mounted entity, IO connections) become entity
  keys; when a target spawns later, dependents get a patch.
- **Inventory RPCs are bound** to the player's main, belt, and wear containers by container UID.

Side outputs built in the same pass:

- **Player catalog:** every Steam ID seen in entities, chat, or stats, with its names and bound
  entities over time.
- **Activity log:** deaths, disconnects, and departures, inferred from player flags and combat
  state. Heuristic.
- **Required assets:** each prefab, grade, and skin combination the viewer must load.

Every event is validated against the replay contract before it is applied, and `World` rejects
impossible transitions (for example a patch to an unknown key). These errors abort the export,
since they indicate a parser bug rather than bad input.

### Step 4: Write

The archive writer seals event chunks at 5 s or about 8 MiB, compresses them, and writes a
checkpoint (a full world copy) every 30 s of recording time. It finishes with the player
catalog, side logs, terrain, and manifest. `replay-format.md` describes the result.

Threads: a prefetch thread decodes, the calling thread normalizes, and an archive thread writes,
connected by bounded channels. A fourth thread loads and bakes the map concurrently (see
`map-format.md`, section "How the parser bakes the terrain"). Every thread is joined on every path, so the first error wins
and panics become errors.

## Limitations

- A demo contains only what the server sent to the recording player.
- Health and inventory are known only for the recorder.
- Voice audio is not decoded, and effects are not rendered.
- Unverified against a game source: entity and message field numbers, RPC method IDs, packet
  types 159 and 160, and the manifest's `schemaRevision`.

## Code map

| Path | Role |
| --- | --- |
| `crates/core/src/demo/` | Container: magic, header, frames, in-memory scan, streaming reader |
| `crates/core/src/wire.rs` | Bounded protobuf reader |
| `crates/core/src/decode/` | Packet decoders and coverage |
| `crates/core/src/state/` | Normalizer, world state, activity log |
| `crates/core/src/replay/export/` | Export pipeline and archive writer |
| `crates/core/src/limits.rs` | All size and count limits |
| `crates/core/src/trim.rs` | `trim` |
