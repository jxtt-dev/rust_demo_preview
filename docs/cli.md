# Command-Line Tool (`rdp-cli`)

You can run the parser directly from a terminal. For a source build, run
`cargo build --release -p demo_parser_cli`. This creates `target\release\rdp-cli.exe`. The
release zip holds the same program. The examples below use the source-build path. All time values
are decimal seconds.

| Task | Command Example |
| :--- | :--- |
| **Convert a demo for storage** | `.\target\release\rdp-cli.exe export demos\input.dem -o output\out.rustpack --cache-dir maps --allow-download` |
| **Get the `.dem` file back** | `.\target\release\rdp-cli.exe restore output\out.rustpack -o demos` |
| **Check stored files** | `.\target\release\rdp-cli.exe verify output\*.rustpack` |
| **Convert for sharing, without the original** | `.\target\release\rdp-cli.exe export demos\input.dem -o output --contents replay --cache-dir maps` |
| **Build the replay of a stored file again** | `.\target\release\rdp-cli.exe export output\out.rustpack -o output\out.rustpack --overwrite --cache-dir maps` |
| **Export a `.rustreplay` archive** | `.\target\release\rdp-cli.exe export demos\input.dem -o output\out.rustreplay --cache-dir maps --allow-download` |
| **Convert several demos at once** | `.\target\release\rdp-cli.exe export demos\*.dem -o output --jobs 4 --cache-dir maps --allow-download` |
| **Export using a specific map file** | `.\target\release\rdp-cli.exe export demos\input.dem -o output\out.rustreplay --map maps\custom.map` |
| **Write decoded voice payloads** | `.\target\release\rdp-cli.exe export demos\input.dem -o output\out.rustreplay --cache-dir maps --allow-download --export-voice output\voice` |
| **Export with your own map folder** | `.\target\release\rdp-cli.exe export demos\input.dem -o output\out.rustreplay --cache-dir maps --maps-dir D:\rust-maps` |
| **Find the map of a demo** | `.\target\release\rdp-cli.exe map demos\input.dem --cache-dir maps` |
| **Use the demos and maps of a Rust folder** | `.\target\release\rdp-cli.exe export *.dem -o output --rust-dir D:\SteamLibrary\steamapps\common\Rust` |
| **Show what a Rust folder supplies** | `.\target\release\rdp-cli.exe assets client D:\SteamLibrary\steamapps\common\Rust` |
| **Download 3D viewer assets** | `.\target\release\rdp-cli.exe assets fetch --out demo_viewer\public\assets` |
| **Verify or refresh the pinned metadata snapshots** (maintainer) | `.\target\release\rdp-cli.exe assets verify-metadata` |
| **Export player list** | `.\target\release\rdp-cli.exe players demos\input.dem -o output\players.json` |
| **Export the player list at a replay time** | `.\target\release\rdp-cli.exe players output\out.rustreplay --at 60 -o output\players.json` |
| **Export chat log** | `.\target\release\rdp-cli.exe chat demos\input.dem -o output\chat.jsonl` |
| **Export chat for a time range** | `.\target\release\rdp-cli.exe chat output\out.rustreplay --from 60 --to 120 -o output\chat.jsonl` |
| **Include the record at the recording end** | `.\target\release\rdp-cli.exe chat output\out.rustreplay --include-end -o output\chat.jsonl` |
| **Export world state at a timestamp** | `.\target\release\rdp-cli.exe snapshot output\out.rustreplay --at 60 -o output\snapshot.json` |
| **Trim a `.dem` file** | `.\target\release\rdp-cli.exe trim demos\input.dem -o output\trimmed.dem --start 30 --end 180 --style synthetic` |
| **Trim with an empty starting scene** | `.\target\release\rdp-cli.exe trim demos\input.dem -o output\trimmed.dem --start 30 --end 180 --style simple` |
| **Check a `.rustreplay` file** | `.\target\release\rdp-cli.exe inspect output\out.rustreplay` |

## Voice export

`--export-voice <dir>` writes the complete body of every voice record to `<dir>\<speaker>.bin`
and appends one JSON object to `<dir>\index.jsonl` for each record:

```text
{"ordinal":N,"tMs":N,"speakerId":N,"file":"<speaker>.bin","offset":N,"length":N}
```

`ordinal` is the record number, `tMs` is the record time, and `speakerId` is a number. `file` is
the speaker file name and `offset` is the byte offset of the body in that file. `length` and the
event `bytes` field count the complete body, including its 12-byte header. In batch mode each
input writes to `<dir>\<stem>\`.

## Where each command writes

The `rdp-cli` root command has no `-o` option. The `assets` commands use `--out` instead
of `-o`.

| Command | `-o` omitted | `-o <file>` | `-o <folder>`, or several inputs | `-o -` |
| :--- | :--- | :--- | :--- | :--- |
| `export` | Not allowed (`-o` is required) | That archive | A folder; writes `<stem>.rustpack` per input, `<stem>-replay.rustpack` with `--contents replay`, or `<stem>.rustreplay` with `--format rustreplay` | One input: the file named `-`. Several inputs: a folder named `-` |
| `players` | One input: the player document on standard output. Several inputs: `-o` is required | That file | A folder; writes `<stem>-players.json` per input | One input: standard output. Several inputs: a folder named `-` |
| `chat` | One input: JSON Lines on standard output. Several inputs: `-o` is required | That file | A folder; writes `<stem>-chat.jsonl` per input | One input: standard output. Several inputs: a folder named `-` |
| `snapshot` | The state document on standard output | That file | Not batch | Standard output |
| `inspect` | The description on standard output | That file | Not batch | Standard output |
| `restore` | The recorded file name, next to the input | That file | A folder; uses the recorded names | The file named `-` |
| `verify` | One line per file on standard output | Not applicable | Not applicable | Not applicable |
| `trim` | `<input stem>-trim-<start>s-<end>s-<style>.dem` next to the input | That file | A folder; uses the default name inside it | The file named `-` |
| `map` | The map document on standard output | Not applicable | Not applicable | Not applicable |
| `assets fetch` | `demo_viewer\public\assets` | Not applicable | Not applicable | Not applicable |
| `assets client` | One line per client on standard output | Not applicable | Not applicable | Not applicable |
| `assets verify-metadata` | `crates\core\data` | Not applicable | Not applicable | Not applicable |

For `export`, `players`, and `chat`, a single input with an existing folder as `-o` uses the
batch naming rules; `trim` uses its default trim name, and `snapshot` and `inspect` reject a
folder. When several inputs are given, `-o` is always a folder, so `-o -` names a folder `-`.
With one input, the `-` rule wins over the existing-folder rule, even when a folder named `-`
exists: `players` and `chat` write to standard output, and `export` and `trim` write the file
named `-`. A file and a folder
cannot share the name `-` in the same folder, so an existing folder named `-` blocks the file
named `-` there.

Every command that writes a file rejects an output that resolves to its input. This includes a
hard link, an 8.3 short name, and a Windows case difference. The command then exits with code 2
and does not change the input.

## Standard output

The standard-output shapes are:

- `export`: one line per input,
  `{"input":...,"output":...,"index":N,"durationMs":N,"eventCount":N}`. A `.rustpack` line also has
  `inputBytes`, `outputBytes`, `skipped` (an earlier file was kept), and `noReplay` (why the file has
  no replay, or `null`).
- `restore`: one line per input,
  `{"input":...,"output":...,"index":N,"outputBytes":N,"sha256":...,"skipped":...}`.
- `verify`: one line per intact file, `{"input":...,"index":N,"bytes":N,"replay":...,"demo":...}`. A damaged file
  gives an error and exit code 2, and the other files are still checked.
- `players`: one document, `{"players":[...]}`.
- `chat`: JSON Lines, one record per line.
- `players` and `chat` with `-o <file>` or a folder: one summary line per input,
  `{"input":...,"output":...,"records":N}`. When the output goes to standard output, there is
  no summary line.
- `map`: `{"map":...,"match":...,"path":...,"present":...,"source":...}`. `present` is true when a
  map was found, and `path` is then the map file. `source` is `cache`, `folder`, `game`, or
  `download`. `match` is `checksum` for a proven map, `name`, or `unverified`. Without a map,
  `source` and `match` are `null`, and `path` is the place for a download.
- `trim`: `{"output":...,"inputDurationMs":N,"durationMs":N,"startMs":N,"endMs":N,"style":...,"records":N,"sizeBytes":N}`.
- `assets fetch`: `{"models":N,"downloaded":N,"skipped":N,"bytes":N}`.
- `assets client`: `{"root":...,"demos":...,"maps":...,"assets":...,"models":N}`, one line per
  client. `demos` and `maps` are folders or `null`. `assets` is `store` for files that the viewer
  reads, `unityBundles` for a client of the older engine, or `missing`. `models` counts prefabs.
- `assets verify-metadata`: `{"out":...}`.
- `snapshot` and `inspect`: a pretty JSON document. They print nothing to standard output
  when `-o <file>` is given.

## Standard error

The default text format writes `rdp-cli: <message>` lines. A batch failure adds the input
path, `rdp-cli: <input>: <error>`, unless the error already names that path.

`--progress json` writes one JSON object per line:

```json
{"event":"log","message":"...","file":"...","index":0}
{"event":"progress","fraction":0.25,"file":"...","index":0}
{"event":"error","message":"...","file":"...","index":0}
```

`event` is `log`, `progress`, or `error`. `message` is present on a log or error event.
`fraction` is present on a progress event, is between 0 and 1, and is rounded to at most four
decimal places. `file` and `index` appear for a batch input. `-v` turns on the log and progress
events in both formats. Errors and warnings always print. `--progress json` does not apply to a
clap argument error or to `--help`.

Progress appears about once per second for each input.

## Exit codes

Exit code `0` means success. Exit code `2` means any failure.

## Notes

- `--jobs` sets the worker threads for a batch of inputs. The value must be 1 or more. The
  default is the input count, limited by the available CPU cores.
- `players --at` lists the catalog players that were observed up to that time. It works on a
  replay only.
- `chat --include-end` includes the record exactly at `--to`. Give the flag only when `--to`
  is omitted or equal to the recording duration; any other `--to` fails with exit code 2. When
  `--to` is omitted, the end is already included.
- `trim --start` and `--end` are inclusive. A trim must cut at least one side of the recording.
- `--style` chooses the trim baseline. `synthetic` recreates the entities that are still
  present at the start. For each of them it replays every entity delta and inventory RPC of
  the current lifetime in order, plus the last position, flags, and sync packet. It also
  writes the pre-window convar dumps. The result may not be exact, and a removed entity does
  not come back. `simple` starts with an empty scene and still writes the pre-window convar
  dumps.
- A synthetic baseline is written at `t = 0` and grows with the pre-window delta count. A
  long pre-window can add a large burst to a short trim. The trim writes a `.dem` file, and
  run `export` on the trimmed file to open it without the launcher (or put it in `demos\`). The export writes the baseline into the replay. The trim
  reports the baseline convar, packet, and byte counts. It never drops state to meet a size limit, because a partial world
  would be wrong.
- `export` writes a [`.rustpack`](rustpack-format.md) file unless the output name ends in
  `.rustreplay`, `--format rustreplay` is given, or `--export-voice` asks for voice files. It checks
  the finished file before it takes its final name. A demo that is already converted is skipped, and
  a different file is only replaced with `--overwrite`.
- Several demos convert at the same time as long as their memory fits. `--jobs` limits their number.
- `players`, `chat`, and `inspect` read a `.rustpack`, too. `snapshot` needs a `.rustreplay`.
- `restore` never replaces a different file.
- `map` needs `--cache-dir`.
- `--rust-dir` names a Rust client for `export` and `map`: its own folder, a folder inside it, or a
  Steam library around exactly one client. A relative demo path that does not exist is then read
  from its demo folder, globs included. The client is only read.
- `export` looks for the map in this order: `--map`, `--cache-dir`, every `--maps-dir` (repeat the
  flag for more folders), the maps folder of `--rust-dir`, the `maps` folder next to the demo folder, the map folders of installed
  Rust clients, and with `--allow-download` the URL in the demo. `--no-game-maps` turns the two
  automatic folders off. Local maps are matched by checksum and are only read. With `--cache-dir`,
  the exact map from an automatic folder is also copied into the cache, about 60 MB per map;
  `--keep-maps=false` turns that off. See
  [map-format.md](map-format.md).
- Without a map, `export` prints a warning and uses approximate terrain rebuilt from the
  recording and from other demos of the same map in its folder, or no terrain when they hold too few
  ground points. With `--cache-dir`, the ground points are kept in `<cache dir>\ground`. `--require-map` makes it
  fail with exit code 2 instead. A `--map` file that cannot be read always fails.
- Map bytes are untrusted. A map download rejects loopback, private, link-local, and
  unspecified hosts. It checks the byte count against `Content-Length` and stores a
  `<map file>.sha256` sidecar. A cached map needs a matching sidecar or the map checksum
  of the demo. Delete the map and its
  sidecar to force a new download.
- `assets verify-metadata` is a hidden maintainer command that verifies or re-downloads the
  pinned snapshots in `crates\core\data\`. Use `--out` to write to another folder.
- Prepared viewer assets belong in `demo_viewer\public\assets`. Models live in
  `assets\models\<12-hex commit>\`. A new pinned commit needs a new asset fetch.
