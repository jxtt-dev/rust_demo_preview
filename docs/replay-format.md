# The `.rustreplay` format

A `.rustreplay` file is the output of `rdp-cli export` and the input of the browser viewer.
It holds everything that the viewer needs to play a recording: what happened, when it happened,
who was there, and what the ground looked like. This document describes version 1.

A `.rustreplay` file is a ZIP archive. Inside it are JSON files, a few compressed binary
files, and one index file, `manifest.json`, that lists all the others. You can open one with
any ZIP tool and read most of it in a text editor.

Three places in the code define the format exactly. When this document and the code disagree,
the code wins:

- `crates/core/src/contract/`: the Rust types for every event, component, and manifest field.
- `crates/core/src/limits.rs`: the size and count limits.
- `demo_viewer/src/replay/limits.ts`: the same limits for the viewer.

A reader must reject an archive that breaks a rule of the container, the file layout, the
encoding, or the index. [How the writer works](#how-the-writer-works) describes behavior that
a reader does not check.

## How it fits together

A replay is a **timeline of events**. Each event is one change: an entity appears, an entity
moves, a player writes in chat. To show the world at a time `t`, a reader starts from an empty
world and applies every event up to `t` in order.

Applying 20 minutes of events to jump to minute 20 is slow, so the archive also stores
**checkpoints**. A checkpoint is a full copy of the world at a fixed time, every 30 seconds.
To jump to minute 20 and 10 seconds, a reader loads the checkpoint at minute 20 and applies
only the events from the next 10 seconds. A video file uses keyframes in the same way.

The rest of the archive supports the timeline:

- **Side logs** for chat, stats, and player activity, so a reader can show a chat list without
  reading every event.
- **The player catalog**, which maps each Steam ID to the names and entities that it had.
- **Terrain**: a height grid and a color image of the map.
- **The manifest**, which indexes all of the above and records where the data came from and
  how complete it is.

## Files in the archive

```text
manifest.json
events/000000.jsonl
events/000001.jsonl
checkpoints/000001/000000.jsonl
checkpoints/000002/000000.jsonl
aux/players.json
aux/chat/000000.jsonl
aux/stats/000000.jsonl
aux/activity/000000.jsonl
terrain/metadata.json
terrain/heights.bin
terrain/surface.png
```

| Path | What it holds |
| --- | --- |
| `manifest.json` | The index. Always present |
| `events/NNNNNN.jsonl` | The timeline, cut into chunks. Present when the timeline has events |
| `checkpoints/NNNNNN/NNNNNN.jsonl` | One folder per checkpoint, with the world cut into shards |
| `aux/players.json` | The player catalog. Always present |
| `aux/chat/`, `aux/stats/`, `aux/activity/` | The side logs. Each one appears only when it has records |
| `terrain/*` | The terrain. Appears only when the export found a map |

The rules for paths:

- Each number in a path has six digits with leading zeros.
- Event, chat, stat, and activity chunk numbers start at `000000` and go up in time order.
- Shard numbers start again at `000000` in each checkpoint folder.
- The first checkpoint (number `000000`, at time 0) has no files. That is why the example has no
  `checkpoints/000000/` folder.
- `manifest.json` lists every other file. The archive must not hold a file that the manifest
  does not list. Every listed file must exist and must have the size that the manifest gives.

## The ZIP container

A `.rustreplay` file is a standard ZIP (PKZIP) archive, with these restrictions:

- It has no folder entries. Every entry is a regular file.
- A path uses only lower-case ASCII letters, digits, `.`, `_`, `/`, and `-`, and is at most
  128 bytes.
- A path has no empty, `.`, or `..` segment, and does not start with `/`, `\`, or a drive
  letter.
- An entry is STORED (method 0) or DEFLATE (method 8). A reader rejects other methods.
- The writer writes the entries in path order.
- The writer uses ZIP64 only when it must. It adds a ZIP64 extra field to the central directory
  record of an entry whose local header offset reaches `u32::MAX` (4 GiB - 1). It writes the
  ZIP64 end records when the central directory size or offset reaches `u32::MAX`, or when the
  entry count reaches `u16::MAX`. The extra field holds only the fields whose 32-bit slot is
  `0xFFFFFFFF`, in the order that the ZIP specification gives. One entry is at most 64 MiB, so
  an entry size never needs ZIP64.

Before a reader hands the file to a ZIP library, it scans the raw central directory itself. This
scan rejects these things before the library allocates its entry table: too many entries,
duplicate names, folder, symbolic link, and encrypted entries, entry comments, extra fields
other than the ZIP64 local header offset, a nonzero start disk, and a ZIP version above 4.5.

## JSON rules

`manifest.json` and `aux/players.json` each hold one compact JSON value. The event chunks, the
side log chunks, and the checkpoint shards are [JSON Lines](https://jsonlines.org/) (JSONL):
one JSON value per line, and every line ends with LF (`\n`). `terrain/heights.bin` is binary and
`terrain/surface.png` is a PNG image.

All JSON follows these rules:

- The text is valid UTF-8, with no byte order mark.
- One JSONL line is at most 16 MiB, not counting the LF. `aux/players.json` is at most 64 MiB.
- Containers (objects and arrays) nest at most 32 levels deep. The outer container is level 1.
  A plain value such as a number adds no level.
- One object or array has at most 100,000 members.
- An object never repeats a key.
- A JSONL file has no empty lines, and its last line ends with LF.

### How values are written

| Value | How it is written |
| --- | --- |
| Time in milliseconds (`tMs`) | Integer, 0 through 2,700,000, and not more than `durationMs` |
| Event sequence (`seq`) | Integer, 0 through 9,007,199,254,740,991 |
| Activity sequence (`seq`) | Integer, 0 through 9,007,199,254,740,991, with no gaps in one log |
| Other counters and offsets | Integer, 0 through 9,007,199,254,740,991 |
| 64-bit ID (Steam ID, item UID, network ID, skin ID, model ID) | Decimal string with no leading zeros: `"0"` or `[1-9][0-9]*` |
| Signed 64-bit ID | Decimal string with an optional `-` and no leading zeros |
| Entity key | String `"network:generation"`. Network is `[1-9][0-9]*`. Generation is `0` or `[1-9][0-9]*`, at most 9,007,199,254,740,991 |
| Float | A finite JSON number that rounds to a finite float32. `3.4028235e38` is valid |
| Text | UTF-8 string of at most 65,536 bytes |
| Unknown or unverified value | `null` |

The largest integer here, 9,007,199,254,740,991, is `2^53 - 1`. It is the largest integer that a
JavaScript number holds exactly. That is also why 64-bit IDs are strings: a Steam ID such as
`76561190000000001` is larger than `2^53` and would lose digits as a JSON number.

**Entity key generations.** The server can use the same network ID again after it removes an
entity. The generation tells the lives of one network ID apart:

- The first spawn of a network ID in the archive uses generation `0`.
- Each later spawn of the same network ID uses the previous generation plus one.
- After a checkpoint with `afterSeq >= 0`, a network ID that is new since that checkpoint can
  start at any generation, because the checkpoint does not show its earlier lives.
- A checkpoint record can hold any generation. The rules apply to the spawn events that follow
  the checkpoint.

A stat `number` value is a string that holds JSON number text, and the text must parse to a
value that rounds to a finite float32.

## Events

Each line of an `events/` chunk is one event: a JSON object with a `kind` tag. Every event has
these fields:

| Field | Type | Meaning |
| --- | --- | --- |
| `kind` | string | The event kind, from the table below |
| `tMs` | integer | Time in milliseconds since the start of the recording |
| `seq` | integer | Sequence number. Starts at 0 and goes up by 1 for each event, with no gaps |
| `source` | object | Optional. The demo record that made the event: `record`, `offset`, `rawType`, and `subEvent` |

The other fields depend on the kind:

| `kind` | Required fields | Fields that are always present but can be `null` |
| --- | --- | --- |
| `entity.spawn` | `entity`, `components` | |
| `entity.patch` | `entity`, `set`, `clear` | |
| `entity.remove` | `entity`, `rawMode`, `reason` | |
| `chat.message` | `channel`, `sender`, `text` | |
| `stat.event` | `name`, `subject`, `value` | |
| `fx.event` | `pooledStringId` | `pooledStringName`, `effectType`, `number`, `targetId`, `origin`, `normal`, `scale`, `bone`, `sourceSteamId`, `distanceOverride`, `sourceEntityId` |
| `convar.event` | `values` | |
| `flags.event` | `targetId`, `flags` | |
| `sync.event` | `targetId`, `syncKind`, `value` | `secondaryId` |
| `group.event` | `targetId`, `token` | |
| `token.event` | `token` | |
| `voice.event` | `speakerId`, `bytes` | `file`, `offset` |

A key in the third column is in every event of that kind. Its value can be `null`, but the key
itself must be there. A missing key breaks the format.

Here is a short example of three events:

```json
{"kind":"entity.spawn","tMs":1200,"seq":0,"entity":"51234:0","components":{"network":{"prefabId":42,"group":0}}}
{"kind":"chat.message","tMs":1500,"seq":1,"channel":0,"sender":{"steamId":"76561190000000001","name":"Player"},"text":"hello"}
{"kind":"entity.remove","tMs":2000,"seq":2,"entity":"51234:0","rawMode":0,"reason":"unknown"}
```

Notes on some kinds:

- **`entity.remove`:** `reason` is always `"unknown"` in version 1.
- **`fx.event`:** the pooled string name comes from `pooled_strings.json`, whose source is not
  recorded. See [Known limits and approximations](#known-limits-and-approximations).
- **`voice.event`:** counts the voice bytes and never stores audio. `speakerId` is a decimal
  string of an unsigned 32-bit number. It is not checked to be a Steam ID.
- **`sync.event`:** `syncKind` is the kind from the packet, unchanged. The decoder checks the kind
  for the 16-byte short form and the named form, but not for the 20-byte paired form.
- **`chat.message` and `stat.event`:** each one is also copied to `aux/chat/` or `aux/stats/`.
  The main timeline still holds one copy of every event.

A `sync.event` value is an object with a `type` tag and a `value` key. The `value` is never
`null`:

| `type` | `value` |
| --- | --- |
| `float` | A JSON number that rounds to a finite float32. The writer uses it for sync kind 2 |
| `raw` | An unsigned 32-bit integer. The writer uses it for every other kind |

A raw sync word is never read as the bits of a float. The pairing of type and kind above
describes what the writer produces; a reader does not reject other pairings.

A `stat.event` value has a `type` tag and a `value` key that can be `null`:

| `type` | `value` |
| --- | --- |
| `number` | JSON number text that rounds to a finite float32 |
| `text` | Text |
| `i64` | Signed decimal text |
| `u64` | Unsigned decimal text |
| `none` | `null` |

### Voice export files

`export --export-voice <dir>` is a debugging aid. It is not part of the archive. It writes the
full body of every voice record to `<dir>/<speaker>.bin` and adds one line to
`<dir>/index.jsonl` for each record:

```text
{"ordinal":N,"tMs":N,"speakerId":N,"file":"<speaker>.bin","offset":N,"length":N}
```

`file` is the speaker file name, and `offset` is where the body starts in that file. `length`
and the `bytes` field of `voice.event` count the full body, including its 12-byte header. The
length field inside the packet counts only the payload after that header. When `export` gets
several inputs, each input writes to `<dir>/<stem>/`. The archive does not record `<dir>`, so a
reader must use the folder that was given to the exporter.

## Entities and components

An entity's state is a set of **components**. Each component is one part of the state, such as
`transform` (position and rotation), `player` (Steam ID and name), or `inventory`.

- `entity.spawn` carries `components`: every component that the entity has.
- `entity.patch` carries `set`, the components that are replaced in full, and `clear`, the names
  of the components that are removed.

A spawn must include `network`. A patch never clears `network`.

These are all the component keys. No other key is allowed:

```text
network  transform  parent  flags  skin  building  player  affiliation  combat  inventory
metabolism  modelState  heldItem  equipment  progression  misc  lock  io  resource
heldEntity  baseProjectile  dudExplosive  baseVehicle  helicopter  motorBoat
hotAirBalloon  samSite  miniCopter  horse  modularVehicle  modularCar  engineStorage
vehicleModule  trainEngine  baseTrain  submarine  snowmobile  attackHeli  attackHeliTurret
attackHeliRockets  baseBoat  dieselEngine  bike  smallEngine  playerBoat  steeringWheel
mountedWeapon  cargoPlane  mlrs  vehicleLift  catapult  ballista  ballistaGun  batteringRam
sleepingBagCamper  camperModule  diverPropulsionVehicle  gunWeaponMod  baseMelee
timedExplosive  baseMountable
```

The fields of each component are defined by the Rust types in `crates/core/src/contract/component/`.

### Absent, null, and zero

The replay is careful not to invent data:

- A field that the game packet did not carry is `null` inside its component.
- A component that the packet did not carry is left out of a spawn, or listed in `clear` in a
  patch.
- The parser never writes `0`, `false`, `[0, 0, 0]`, or `"0"` for a value that the packet left
  out. When the packet carried a zero, the replay writes the zero.

So `null` inside a component means "unknown or unverified", and a missing component means
"unknown".

A component key is either missing or holds an object. A `null` component is rejected.

There are two exceptions to these rules:

- **Vector axes.** The game leaves out a vector axis whose value is zero, and reads a missing
  axis as zero. So when a packet supplied only some axes of a vector, the parser writes `0` for
  the missing axes, for example `[1.0, 0.0, 2.0]`. The game also leaves out a whole
  `BaseEntity` position or rotation when it is zero, so these are `[0.0, 0.0, 0.0]`, for
  example for a child at its parent's origin. Other vectors that the packet did not carry are
  still `null`.
- **Writer fields.** `transform.space`, `transform.segment`, and `transform.discontinuity` are
  worked out by the writer, so they are always present and never `null`.

### Which packets write which components

The writer treats an Entities packet (demo packet type 145) as a full snapshot of the entity.
On real demos the set of top-level components is stable. The only top-level fields that
disappear are `parent` and `baseMountable`, and those are a real unparent and a real dismount. A
component can also disappear when its field is left out and its default is empty, such as a
zero flag mask or skin. So:

- A component that the Entities packet can carry, and that is missing from the packet, is
  cleared. A missing value or sub-message inside a present component is `null` or the default,
  not "unchanged". The game sends unchanged values again in every packet. This includes the
  `BasePlayer` identity values (held item, clan, team, player flags), the inventory, the
  metabolism, and the model state. A present but empty sub-message clears its component.
- `transform` is never cleared by an Entities packet. Position packets (`150`) and player ticks
  (`155`) own the current position and can change it between Entities packets.
- Other packets write state on their own. A position packet writes `transform`, and `parent`
  when it has one. A tick writes `transform`, `modelState`, and `parent`. The inventory RPC
  (`149`) writes `inventory`. Flags (`163`) and sync (`168`) packets write `flags.event` and
  `sync.event` events, not components. Their absence from an Entities packet does not mean
  "unchanged".
- A tick is a full model state: a value that it leaves out is the default, and it replaces the
  known model state. Lists such as IO slots, mount points, and horse modifiers are always
  replaced as a whole.

A patch still uses `set` for a supplied component and `clear` for a removed one. A reader must
apply `clear`. It must not treat a key that is missing from `set` as "unchanged".

### Players and links

`player.steamId` is `null` while the identity is not known yet. A later packet can supply the
Steam ID.

Some components point to other entities. They hold the raw ID from the packet and a resolved
entity key. A `null` link key, such as a `null` `baseVehicle.mountPoints[].index`, points to
nothing.

`baseVehicle.mountPoints[].index` is `null` or at least 0, and each index appears at most once
in one component. A resolved `mountableEntity` needs an index that is not `null`.

### Component rules

- `transform.position` and `transform.positionSource` are both `null` or both set. The same rule
  applies to `transform.rotation` and `transform.rotationSource`.
- An item UID appears only once across `inventory.main`, `inventory.belt`, and `inventory.wear`.
  A slot number appears only once in each container.
- `io.inputs` and `io.outputs` are sorted by `slot`, and no slot repeats. A resolved link that is
  not `null`, such as `connectedEntity`, needs a raw ID, such as `connectedId`, that equals the
  network ID of the linked entity. A `null` resolved link points to nothing, and a raw ID
  without a resolved key is allowed.
- Every other pair of raw ID and resolved key follows the same rule.

## Checkpoints

A checkpoint is the full world at one time. Each line of a shard in `checkpoints/NNNNNN/` is one
live entity:

```json
{"entity": "1234:0", "components": {"network": {"prefabId": 42, "group": 0}}}
```

The lines in a shard are sorted by the entity key as ASCII text. A large world is cut into
several shards.

To show the world at time `t`, a reader:

1. picks the last checkpoint at or before `t`,
2. loads its records into an empty world,
3. applies the events with `seq` greater than the checkpoint's `afterSeq` and `tMs` up to `t`.

The [index rules](#index-rules) give the exact meaning of `afterSeq`.

## Player catalog

`aux/players.json` is one compact JSON object with a `players` array, at most 64 MiB:

```json
{"players": [{"steamId": "76561190000000001", "observations": [{"tMs": 0, "seq": 0, "entity": "1:0", "name": "Player"}]}]}
```

- Each entry has a `steamId` and an `observations` array.
- An observation has `tMs`, `seq`, `entity`, and `name`. `entity` and `name` are always present
  and can be `null`.
- Entries are sorted by Steam ID, and no Steam ID repeats.
- Inside one entry, the `seq` values of the observations go up strictly.
- `entity` is `null` for an identity that appears only in chat or stats.
- An entity whose `player.steamId` is `null` stays out of the catalog until its Steam ID
  arrives. Then the catalog writes the observation.

## Activity log

Each line of `aux/activity/NNNNNN.jsonl` is one player activity:

```json
{"tMs": 1000, "seq": 5, "kind": "died", "steamId": "76561190000000001", "name": "Player", "clanId": null}
```

`kind` is `died`, `disconnected`, or `left`. The activity log has its own `seq`: the first line
has `seq` 0 and each next line adds 1. It is not the event `seq`.

The writer finds these moments from player flags and combat state, with the constants
`PLAYER_CONNECTED_FLAG` and `COMBAT_STATE_DEAD`. The rows are a best guess; see
[Known limits and approximations](#known-limits-and-approximations). When a player reconnects,
or leaves the dead state, the writer forgets the earlier disconnect or death, so a later one is
reported again.

## Terrain

The terrain files appear when the export found a map or rebuilt approximate terrain. The map document
(`map-format.md`, section "How the parser bakes the terrain") explains how they are made. The
shape and the colors are approximate.

| Path | Format |
| --- | --- |
| `terrain/metadata.json` | One JSON object. Its `records` count is 1 |
| `terrain/heights.bin` | A grid of little-endian float32 heights in metres. Rows go along Z and columns along X. DEFLATE in the ZIP |
| `terrain/surface.png` | A color image of the map from above. STORED (not compressed) in the ZIP |

The fields of `terrain/metadata.json`:

| Field | Type | Notes |
| --- | --- | --- |
| `version` | number | Always 1 |
| `width`, `height` | number | Height grid size in samples, 2 through 4,096 |
| `origin` | number[3] | World position of the first sample, in metres |
| `stepX` | number[3] | World distance from one column to the next, in metres |
| `stepZ` | number[3] | World distance from one row to the next, in metres |
| `heightEncoding` | string | Always `"float32-le-metres"` |
| `heightOrder` | string | Always `"row-z-column-x"` |
| `surfaceWidth`, `surfaceHeight` | number | Image size in pixels, 1 through 8,192 |
| `surfaceOrder` | string | Always `"row-z-column-x"` |

The sample at row `r` and column `c` is at `origin + c * stepX + r * stepZ`, and its height is
the float32 at byte offset `(r * width + c) * 4` in `heights.bin`.

- `terrain/metadata.json` is at most 16 MiB.
- `terrain/heights.bin` and `terrain/surface.png` have a `records` count of 0.
- `terrain/heights.bin` holds exactly `width * height` float32 values, and every value is finite.
- `terrain/surface.png` is an 8-bit RGB or RGBA PNG with no interlacing.

## The manifest

`manifest.json` is the index of the archive. It is compact JSON and at most 4 MiB.

| Field | Type | Notes |
| --- | --- | --- |
| `format` | string | Always `"rustreplay"` |
| `version` | number | Always `1` |
| `producer` | object | The program that wrote the archive. See below |
| `inputBytes` | integer | Size of the input `.dem` file, 0 through 2,500,000,000 |
| `durationMs` | integer | Length of the recording, 0 through 2,700,000 |
| `timing` | object | Always `{"method": "recorded-packet-ms", "addedDelayMs": 0, "gameDelay": "unverified"}` |
| `coordinates` | object | The coordinate system. See below |
| `demo` | object | Facts from the demo header. See below |
| `map` | object | The map identity. See below |
| `events` | array | The timeline index: one `TimelineEntry` per chunk |
| `checkpoints` | array | The checkpoint index: one `Checkpoint` per checkpoint |
| `aux` | object | `players` (an `ArchiveEntry`), and `chat`, `stats`, and `activity` (each an array of `TimelineEntry`) |
| `terrain` | object or null | The key is required. An object holds `metadata`, `heights`, and `surface` (each an `ArchiveEntry`) |
| `requiredAssets` | array | The models that the viewer needs: `prefabId`, `grade`, `skinId`, and `modelId` |
| `coverage` | object | How complete the decode is. See below |
| `decor` | array | Static map objects: `prefabId`, `position[3]`, `rotation[3]`, and `scale[3]` |

`producer`:

| Field | Type | Notes |
| --- | --- | --- |
| `version` | string | Version of the program |
| `schemaRevision` | string | Revision text of the decoder tables. Not checked against a game source |
| `prefabCatalogRevision` | string or null | Revision of the prefab catalog, when known |
| `itemCatalogRevision` | string or null | Revision of the item catalog, when known |

`demo`:

| Field | Type | Notes |
| --- | --- | --- |
| `version` | number | The demo container version. Always 3 |
| `recorderId` | string or null | Steam ID of the player who recorded the demo, when known |
| `recordedAtRaw` | string or null | The raw recording time from the header, as text |
| `recordedAtIso` | string or null | A decoded date. Needs `recordedAtRaw`. The current writer always writes `null` |

`map`:

| Field | Type | Notes |
| --- | --- | --- |
| `name` | string or null | Map name, when known |
| `sizeMetres` | number or null | Map size in metres, when known |
| `seed` | number or null | Map seed, when known |
| `checksum` | string or null | `algorithm:hex`, when known |

`checksum` is `null` or `algorithm:hex`. The algorithm uses `[a-z0-9-]` and the hex digits are
lower-case `[0-9a-f]`. When the header holds plain hex with no algorithm, the writer uses the
algorithm name `unverified` and adds a warning.

`coordinates` is always:

```json
{"space": "unity-native", "units": "metres", "axes": "x-right-y-up-z-forward", "handedness": "left", "rotationRepresentation": "native-xyz", "rotationUnits": "unverified", "rotationOrder": "unverified"}
```

This is the coordinate system of the game engine (Unity): Y points up, and positions are in
metres.

`decor[].rotation` is an Euler rotation in degrees, applied in YXZ order. The map file does not
record an order, so the order is not verified. When the manifest would grow past 4 MiB, the
writer drops decor placements and says how many in `coverage.warnings`.

### Coverage

`coverage` tells a reader what the parser could not decode. It holds `packets`,
`unknownPrefabIds`, `unsupportedFields`, `gaps`, and `warnings`. A complete decode is not
possible in version 1, because some features stay unverified. `warnings` and
`unsupportedFields` name them.

`coverage.packets` has one entry per demo packet type:

| Field | Type | Notes |
| --- | --- | --- |
| `rawType` | number | The packet type byte |
| `count` | number | How many packets of this type the demo holds, at most 9,007,199,254,740,991 |
| `status` | string | `supported` (every field reaches the replay), `partial` (some fields are dropped), or `unknown` (the type is not decoded) |

`coverage.gaps` has one entry per kind of gap:

| Field | Type | Notes |
| --- | --- | --- |
| `kind` | string | The gap kind, from the table below |
| `fromMs` | number | Time of the first gap of this kind, in milliseconds |
| `toMs` | number | Time of the last gap of this kind, in milliseconds |
| `detail` | string | A description of the gap |

`fromMs` and `toMs` mark the first and last time the gap was seen. They do not mean the gap
lasted for that whole range.

| Gap kind | Meaning |
| --- | --- |
| `healthSentinel` | A health value of positive infinity, which means the health is unknown |
| `parentLocalSpace` | It is not verified that a parented position is relative to the parent |
| `metabolism` | The meaning of the metabolism change mask is not verified |
| `tickParent` | A player tick could not be given to a player, because no recorder was known yet |
| `positionWithParent` | A position packet with a parent has an unverified coordinate space |
| `ownershipMissing` | An item ownership value had no reason or user name, so it is not a stat |
| `recorderBinding` | The recorder's Steam ID matched more than one live entity |
| `inventoryBinding` | An inventory container ID did not match exactly one player container |
| `inventoryConflict` | An item UID was still in another container, and the old copy was removed |
| `decodeFailure` | A damaged packet body was skipped |

For each `decodeFailure`, the writer also adds a warning that names the packet type, the record
offset, the offset of the failure, and the reason. The export keeps going. `trim` is stricter:
it stops at a damaged packet.

### Index entry types

| Type | Fields |
| --- | --- |
| `ArchiveEntry` | `path`, `bytes` (size after decompression, including every LF of a JSONL file), and `records` |
| `TimelineEntry` | The `ArchiveEntry` fields, plus `firstTMs`, `lastTMs`, `firstSeq`, and `lastSeq` |
| `Checkpoint` | `tMs`, `afterSeq`, `entities`, and `entries` (an array of `ArchiveEntry`) |

`aux/players.json` and the binary terrain files have no LF at the end, and their `bytes` counts
no LF.

`records` means:

- for event, checkpoint, chat, stat, and activity files: the number of lines;
- for `aux/players.json`: the number of players;
- for `terrain/metadata.json`: 1;
- for `terrain/heights.bin` and `terrain/surface.png`: 0.

## Index rules

The writer always follows these rules, and a reader must check them.

**Timeline chunks** (`events`, `aux/chat`, `aux/stats`, `aux/activity`):

- Chunks do not overlap in time: each chunk's `firstTMs` is at least the previous chunk's
  `lastTMs`. So `firstTMs` never goes down from one chunk to the next.
- `lastTMs` is at least `firstTMs` and at most `durationMs`.
- `lastTMs - firstTMs` is at most 5,000 ms.
- `firstSeq` is greater than the `lastSeq` of every earlier chunk.
- In `events` and `aux/activity` the sequences have no gaps: the first chunk starts at 0, each
  next chunk starts at the previous `lastSeq + 1`, and `records == lastSeq - firstSeq + 1`.
  `aux/chat` and `aux/stats` have gaps, because they hold only some of the events.
- A chunk with one record has `firstTMs == lastTMs` and `firstSeq == lastSeq`.
- `aux/chat` and `aux/stats` end at or before the last event sequence.
- `bytes` is at least 1 and at most 8 MiB. A chunk with exactly one record can reach 16 MiB plus
  one LF byte.
- `records` is at least 1 and at most 100,000.

Inside a chunk, time never goes down, and the sequence goes up strictly from line to line.

**Checkpoints:**

- There are exactly `floor(durationMs / 30000) + 1` checkpoints, at `tMs = i * 30000`.
- `afterSeq` never goes down from one checkpoint to the next. The checkpoint holds the world
  right after the event whose `seq` equals `afterSeq`, or the world before the first event when
  `afterSeq` is -1.
- `afterSeq` is at least the `lastSeq` of every event chunk that ends at or before `tMs`, and
  less than the `firstSeq` of every chunk that starts after `tMs`.
- `afterSeq` can point into the middle of a chunk that spans `tMs`
  (`firstTMs <= tMs < lastTMs`). Then `firstSeq <= afterSeq < lastSeq`, and the checkpoint
  includes the events of that chunk up to and including `afterSeq`.
- `entities` is the sum of the `records` of its shards, and is at most 300,000. `entities` is 0
  only when `entries` is empty.
- The first checkpoint has `afterSeq = -1`, `entities = 0`, and no entries. A later checkpoint
  with `afterSeq = -1` also has `entities = 0`.

**Other rules:**

- The player catalog is sorted by Steam ID and has no duplicates. The observations of one player
  are sorted by `seq`.
- The manifest lists each path once.
- `requiredAssets` has no duplicate combination, and `coverage.unknownPrefabIds` has no
  duplicate ID.
- `coverage.packets` is sorted by `rawType`, and each type appears once.
- The sizes of all files add up to at most 64 GiB. This sum includes `manifest.json` at its size
  after decompression. The archive has at most 16,384 files, including the manifest.
- `terrain` is a required key. When it is `null`, `coverage.warnings` is not empty.

## How the writer works

The writer gives the same bytes for the same input every time:

- It sorts every file by path before it writes, `manifest.json` included.
- It closes a timeline chunk at a fixed size and time limit.
- It uses DEFLATE level 1 for every JSON and JSONL file (including `manifest.json`,
  `aux/players.json`, and `terrain/metadata.json`) and for `terrain/heights.bin`. It STORES
  `terrain/surface.png`, because a PNG is already compressed.
- It builds the manifest index after all chunks are closed.

## How a reader checks an archive

The Rust reader has two levels. `ReplayArchive::open` checks the container and the manifest.
`ReplayArchive::validate` also replays the whole timeline and compares it with the checkpoints,
the side logs, the player catalog, and the terrain. `rdp-cli inspect` runs both.

A reader rejects an archive when any of these is true:

- The file is not a regular file, or it is larger than 16 GiB.
- The ZIP has no entries, more than 16,384 entries, or a folder, symbolic link, or encrypted
  entry.
- The ZIP is not laid out the way the writer lays it out: it has more than one end of central
  directory record, bytes after the end record's comment, an entry whose local header starts at
  or after the central directory, or a ZIP64 record or extra field that the writer does not make.
- Two entries have the same path.
- A path breaks the path rules.
- An entry uses a compression method other than STORED or DEFLATE.
- An entry declares zero bytes or more than 64 MiB, or the total size after decompression is
  more than 64 GiB.
- The manifest is missing, is larger than 4 MiB, breaks the JSON rules, or breaks the manifest
  rules.
- A file that the manifest lists is missing or has a different size, or the ZIP holds a file
  that the manifest does not list.
- A JSONL line is larger than 16 MiB or is empty, the file does not end with LF, or the line
  count does not match the index.
- The events are out of order: time goes down, or the sequence does not go up strictly.
- A spawn breaks the [generation rules](#how-values-are-written).
- The player catalog is larger than 64 MiB.

## Limits

These limits come from `crates/core/src/limits.rs`. The viewer has the same values in
`demo_viewer/src/replay/limits.ts`. A reader rejects input that goes past a limit.

| Constant | Value | What it limits |
| --- | --- | --- |
| `MAX_ARCHIVE_BYTES` | 16 GiB | The `.rustreplay` file. A larger file is rejected before parsing |
| `MAX_ENTRIES` | 16,384 | Files in the archive |
| `MAX_ENTRY_BYTES` | 64 MiB | One file after decompression |
| `MAX_PLAYER_CATALOG_BYTES` | 64 MiB | `aux/players.json` |
| `MAX_TOTAL_ENTRY_BYTES` | 64 GiB | All files after decompression, `manifest.json` included |
| `MAX_MANIFEST_BYTES` | 4 MiB | `manifest.json` |
| `MAX_RECORD_BYTES` | 16 MiB | One JSON value or JSONL line, not counting the LF |
| `MAX_COLLECTION` | 100,000 | Members of one object or array, and lines in one JSONL file |
| `MAX_ACTIVE_ENTITIES` | 300,000 | Live entities in one checkpoint |
| `MAX_STRING_BYTES` | 65,536 | One text value, such as a chat message or a name |
| `MAX_DEPTH` | 32 | JSON container nesting. The outer container is level 1 |
| `CHUNK_TARGET_BYTES` | 8 MiB | The writer closes an event or checkpoint chunk before it grows past this |
| `CHUNK_SPAN_MS` | 5,000 | The time span of one chunk |
| `CHECKPOINT_INTERVAL_MS` | 30,000 | The time between checkpoints |
| `MAX_INPUT_BYTES` | 2,500,000,000 | The input `.dem` file, and the `inputBytes` value |
| `MAX_DURATION_MS` | 2,700,000 | The recording length, and every event time |
| `MAX_SAFE_INTEGER` | 9,007,199,254,740,991 | Sequence numbers, record numbers, and other counters |
| `MAX_TERRAIN_SURFACE` | 8,192 | Width and height of `terrain/surface.png` |
| `MAX_TERRAIN_HEIGHT_SIDE` | 4,096 | Width and height of the height grid. The minimum is 2 |
| `MAX_ENTRY_PATH_BYTES` | 128 | One path in the archive |

The ZIP64 limits live in `crates/core/src/replay/zip.rs`: a size or offset reaches the limit at
`u32::MAX` (4 GiB - 1), and the entry count at `u16::MAX`. The writer puts at most one ZIP64
extra field in a central directory record. Because one file is at most 64 MiB, only the local
header offset can need it.

The limits for the input `.dem` file are in `dem-format.md`, section "Records".

## Known limits and approximations

The format above comes from the parser's own contract. The values that the parser takes from
the game are reverse-engineered and are not checked against a game source:

- The entity and message field numbers, the RPC method IDs, packet types 159 and 160, and the
  `schemaRevision` value.
- The activity constants `PLAYER_CONNECTED_FLAG` and `COMBAT_STATE_DEAD`. The activity rows are
  a best guess.
- The pooled string names from `pooled_strings.json`. The source of that file is not recorded.
- The `-p10-1` suffix of the asset revision. It is a local schema tag, not a game version.
- The terrain and its constants. See `map-format.md`,
  section "Known limits and approximations".
