# Command-Line Tool (`rdp-cli`)

You can run the parser directly from a terminal. For a source build, run
`cargo build --release -p demo_parser_cli`. This creates `target\release\rdp-cli.exe`. The
release zip holds the same program. The examples below use the source-build path. All time values
are decimal seconds.

| Task | Command Example |
| :--- | :--- |
| **Export a demo to a replay** | `.\target\release\rdp-cli.exe export demos\input.dem -o output\out.rustreplay --cache-dir maps --allow-download` |
| **Export several demos at once** | `.\target\release\rdp-cli.exe export demos\*.dem -o output --jobs 4 --cache-dir maps --allow-download` |
| **Export using a specific map file** | `.\target\release\rdp-cli.exe export demos\input.dem -o output\out.rustreplay --map maps\custom.map` |
| **Write decoded voice payloads** | `.\target\release\rdp-cli.exe export demos\input.dem -o output\out.rustreplay --cache-dir maps --allow-download --export-voice output\voice` |
| **Show the cached map entry for a demo** | `.\target\release\rdp-cli.exe map demos\input.dem --cache-dir maps` |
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
| `export` | Not allowed (`-o` is required) | That archive | A folder; writes `<stem>.rustreplay` per input | One input: the file named `-`. Several inputs: a folder named `-` |
| `players` | One input: the player document on standard output. Several inputs: `-o` is required | That file | A folder; writes `<stem>-players.json` per input | One input: standard output. Several inputs: a folder named `-` |
| `chat` | One input: JSON Lines on standard output. Several inputs: `-o` is required | That file | A folder; writes `<stem>-chat.jsonl` per input | One input: standard output. Several inputs: a folder named `-` |
| `snapshot` | The state document on standard output | That file | Not batch | Standard output |
| `inspect` | The description on standard output | That file | Not batch | Standard output |
| `trim` | `<input stem>-trim-<start>s-<end>s-<style>.dem` next to the input | That file | A folder; uses the default name inside it | The file named `-` |
| `map` | The map document on standard output | Not applicable | Not applicable | Not applicable |
| `assets fetch` | `demo_viewer\public\assets` | Not applicable | Not applicable | Not applicable |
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
  `{"input":...,"output":...,"index":N,"durationMs":N,"eventCount":N}`.
- `players`: one document, `{"players":[...]}`.
- `chat`: JSON Lines, one record per line.
- `players` and `chat` with `-o <file>` or a folder: one summary line per input,
  `{"input":...,"output":...,"records":N}`. When the output goes to standard output, there is
  no summary line.
- `map`: `{"map":...,"path":...,"present":...}`. `present` is true when the cached map matches
  its `.sha256` sidecar, whether this run downloaded it or not.
- `trim`: `{"output":...,"inputDurationMs":N,"durationMs":N,"startMs":N,"endMs":N,"style":...,"records":N,"sizeBytes":N}`.
- `assets fetch`: `{"models":N,"downloaded":N,"skipped":N,"bytes":N}`.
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
  the viewer opens only `.rustreplay`, so run `export` on the trimmed file (or put it in
  `demos\` for the launcher). The export writes the baseline into the replay. The trim
  reports the baseline convar, packet, and byte counts. It never drops state to meet a size limit, because a partial world
  would be wrong.
- `map` needs `--cache-dir`.
- `export` needs a valid map: `--map`, or a valid map in `--cache-dir`. Add `--allow-download`
  to download a missing or invalid map. The launcher passes both automatically.
- Map bytes are untrusted. A map download rejects loopback, private, link-local, and
  unspecified hosts. It checks the byte count against `Content-Length` and stores a
  `<map file>.sha256` sidecar. A cached map needs a matching sidecar. Delete the map and its
  sidecar to force a new download.
- `assets verify-metadata` is a hidden maintainer command that verifies or re-downloads the
  pinned snapshots in `crates\core\data\`. Use `--out` to write to another folder.
- Prepared viewer assets belong in `demo_viewer\public\assets`. Models live in
  `assets\models\<12-hex commit>\`. A new pinned commit needs a new asset fetch.
