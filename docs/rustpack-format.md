# Rustpack file format (`.rustpack`)

One demo as a fast replay, as the recorded `.dem` file, or both. It takes the place of `.rustreplay`
for storage and sharing, and it is optional: `.dem` files play without a conversion.

| Contents | `--contents` | Use |
|---|---|---|
| Replay and original demo | `full` (default) | Storage. The `.dem` comes back byte for byte |
| Replay only | `replay` | Sharing. Smaller, but there is no way back to a `.dem` |
| Original demo only | `demo` | Command line only. The launcher decodes it each time, and it needs the map |

The launcher offers the first two. The third leaves out the replay and plays like a `.dem`.

- Writer and Rust reader: `crates/core/src/replay/pack.rs` and the folder `pack`, with the view
  section in `crates/core/src/replay/export/pipeline/live/view_file.rs`.
- Browser reader: `demo_viewer/src/replay/packedFile.ts`.

## Safety

- A conversion never changes or deletes a `.dem` file. It writes a temporary file, reads all of it
  back, compares the checksums, and only then renames it.
- A file made from the same demo (size and modification time) is kept. Any other file with the same
  name stops the conversion unless `--overwrite` is given.
- Restore checks the size and the SHA-256, sets the recorded modification time, and never replaces a
  different file.
- A demo that cannot be decoded completely is stored without a replay, and the program says so.
- Every length and count in a file is untrusted. The readers check it before they use memory for it.

## Layout

All numbers are little-endian. The blocks of the sections can be in any order.

| Part | Content |
|---|---|
| Header | `RUSTPACK`, then the layout version, 1 (4 bytes) |
| Blocks | Compressed parts of both sections |
| Index | JSON, gzip |
| Footer | Offset of the index (8 bytes), its stored and decoded length (4 bytes each), `RUSTPACK` |

A block in the index is `[offset, stored bytes, decoded bytes]`. The index holds:

- `source`: size and modification time (nanoseconds since 1970) of the demo.
- `view`: the view section with its own `version`, or `null`. A program that does not know the
  version decodes the original demo instead.
- `original`: file name, size, SHA-256, codec, and segments of the demo, or `null`.

A reader of one section never reads the other.

## View section

The blocks are gzip, which a browser decodes itself. The gzip checksum covers each block.
[live-playback.md](live-playback.md) describes the packed rows and the update lines.

| Field | Content |
|---|---|
| `updates` | The update lines of a finished live session: manifest, chat, activity, checkpoints, players |
| `versions` | JSON: versions that start at each checkpoint, the end of each version, and its entity |
| `states` | Entity versions as packed rows, 512 in each block |
| `events` | One block for each event chunk, as columns |
| `terrain` | Metadata (JSON), heights, and surface (PNG); `null` for a demo without terrain |

### Entity versions

Each state of an entity is stored once. A version is alive from the checkpoint that first holds it
to the first one that does not, so checkpoint `c` is every version with `start <= c < end`. A jump
from checkpoint `a` to `c` reads the versions that are alive at `c` but not at `a`. Versions are
ordered by start and then by falling end, which puts the rows of a jump next to each other.

### Event columns

A block starts with the row count, first time, first sequence number, column count, and column
lengths (4 bytes each). Values are variable-length integers; signed ones are zigzag coded.

| Column | Content |
|---|---|
| 0 | Row kind: 0 movement, 1 stat, 2 other |
| 1 | Milliseconds since the row before |
| 2, 5 | Entity number in this block, and the name of each new entity |
| 3, 6 | Number of the space, sources, and flags, and the values of each new combination |
| 4 | Segment, as a difference from the entity's last one |
| 7 to 12 | Power of ten of each position and rotation number; -100 stands for -0 |
| 13 to 18 | Digits of those numbers, as a difference from the entity's last one |
| 19 to 23 | Stat name, subject number, value type, value, and the names of each new subject |
| 24 | A packed chunk with the other rows; its string table serves every column |

A row goes to the columns only when all of its fields fit. The digits are those of the shortest
decimal text, so a number reads back exactly. When the power of ten changes, both sides scale the
last digits by one exact power of ten, round halves up, and use zero from 2^40 on.

### Heights

A `u32` number of different heights, a `u32` grid width, the heights as `f32`, then the low bytes and
the high bytes of one 16-bit number per cell. This number is the zigzag coded difference between the
cell's position in the list of heights and `left + up - corner`. When the first number is zero, the
plain heights follow.

### Difference from a `.rustreplay`

Events, states, players, chat, activity, terrain, and coverage are equal. Missing are the `source`
field of event rows other than chat, the copy of the stat events in `aux/stats`, and the
`requiredAssets` list. The viewer reads none of them.

## Original section

The demo is cut into segments of whole records with at least 64 MiB each. A segment holds these
streams, one after the other, in Zstandard blocks of up to 64 MiB (level 9, 64 MiB window):

1. The type of each record, and the time difference to the record before.
2. For each packet type, the body sizes and the bodies.
3. Position packets as columns: entity numbers, and each number as the difference from the last
   packet of the same entity, split into its four bytes.

A part that is not a run of whole records, such as the file header or a damaged end, is stored as
plain bytes. The check after the write builds the whole demo again and compares its SHA-256, so a
file that would not give back the same demo is never kept.

Measured size of the original section (three demos of 114, 332, and 416 MB):

| Level | Segment | 114 MB | 332 MB | 416 MB |
|---|---|---|---|---|
| 3 | 64 MiB | 24.2 MB | 67.2 MB | 65.0 MB |
| 6 | 64 MiB | 23.5 MB | 65.0 MB | 61.6 MB |
| 9 | 32 MiB | 23.4 MB | 64.8 MB | 55.4 MB |
| **9** | **64 MiB** | **23.0 MB** | **63.1 MB** | **52.9 MB** |
| 9 | 128 MiB | 22.7 MB | 62.1 MB | 51.3 MB |
| 15 | 64 MiB | 22.8 MB | 62.2 MB | 51.6 MB |

Larger segments and higher levels save at most 3 percent more, for more memory and time.

## Size of real demos

@@SIZES@@
