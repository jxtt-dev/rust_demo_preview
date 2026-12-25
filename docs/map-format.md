# Rust map files

A Rust server builds its world from a `.map` file. The file holds the shape of the ground, the
paint on it (grass, sand, snow, roads, water), and the position of every fixed object, such as
rocks, monuments, and cliffs. A game client downloads the map from the server before it joins.

A `.dem` recording does not contain the map. It only names it. To draw the ground under a
replay, the parser finds the same `.map` file, reads it, and bakes two things into the
`.rustreplay` archive: a height grid and a color image. It also copies the positions of some
map objects so that the viewer can draw them. When no map file can be found, it rebuilds an
approximate ground from the trees that the recording lists.

Only `export` needs the map. The `chat` and `players` commands work without it.

This document covers:

1. [How the parser finds the map](#how-the-parser-finds-the-map) for a demo.
2. [The `.map` file format](#the-map-file-format), as far as the parser reads it.
3. [How the parser bakes the terrain](#how-the-parser-bakes-the-terrain) from the map.
4. [Approximate terrain](#approximate-terrain) for a demo without a map.

Facepunch does not publish the map format or its tools. This document describes only the part
that the parser in `crates/core/src/terrain/` accepts, and several constants have no recorded
source. See [Known limits and approximations](#known-limits-and-approximations).

## How the parser finds the map

### The map identity

The demo header names the map with five fields: the download URL, the map name, the seed, the
size, and a checksum (see `dem-format.md`, section "Header"). The parser turns
these five values into one cache key, so that each map has one file name in the cache folder.

It writes the values as tuple text in this fixed order, and then takes the SHA-256 hash of the
text as lower-case hex:

```text
(url, name, seed, size, checksum)
```

For example:

```text
('https://example.com/maps/island.map', 'Procedural Map', 1234, 4000, None)
```

Strings are in single quotes, or in double quotes when the value holds a `'` but no `"`. A
missing value is `None`. Inside a string, `\`, the quote character, line breaks, tabs, and other
control characters are escaped with a backslash. The text format is part of the cache layout,
so the same header always gives the same key. The code is in
`crates/core/src/terrain/map_key.rs`.

### The cache folder

The cache folder (`maps\` by default) holds two files per map:

```text
maps\<key>.map           the map file
maps\<key>.map.sha256    a sidecar: "<sha256 hex> <byte count> <modified time in ns>"
```

The parser writes the sidecar after a download or a copy. It accepts a cached map only when the file
matches its sidecar. When the size and the modified time match, it trusts the file. When only the
modified time changed, it hashes the file again and compares the hash. A map without a sidecar
is used only when its map checksum is the one in the demo header; it then gets a sidecar. To
force a new download, delete both files.

The folder also holds `map-index.json`, the index of the map folders (see below), and the folder
`ground` for [approximate terrain](#approximate-terrain). Both can be deleted at any time.

`rdp-cli map <demo> --cache-dir maps` prints the key, the map file, and where it was found.

### The map checksum

The checksum in the demo header can be computed from a `.map` file, so a map is recognized by
its content and not by its name. It is the MD5 of all prefab placements in file order. Each
placement adds 31 bytes:

```text
u32           prefab ID, little-endian
9 x 3 bytes   position x y z, rotation x y z, scale x y z: bytes 1, 2, and 3 of the
              little-endian float32; the lowest byte is left out
```

This was checked against the six maps of 21 recordings from April to December 2026, and all six
match. The checksum does not cover the ground layers. It is not checked for maps that the server generates itself
instead of loading them from a URL, because no such recording was available. The code is in
`crates/core/src/terrain/map_identity.rs`. It reads only the blocks of the file that hold
placements, which takes about 10 to 100 ms per map.

### Where the map comes from

The parser looks for the map in this order (`crates/assets/src/map.rs`):

1. **`--map <file>`:** the file that you give. The parser uses it as it is. A failure to read it
   stops the export.
2. **The cache:** `<cache dir>\<key>.map`. When its map checksum differs from the header, a
   proven map from step 3 or 4 is used instead.
3. **Map folders:** every folder given with `--maps-dir`, and the `maps` folder next to the folder
   of the demo. The launcher passes its **Maps Folder** setting.
4. **Installed Rust clients:** the game keeps each map that it loads from a server in
   `steamapps\common\Rust\maps`. The parser finds all Steam libraries through the registry and
   `libraryfolders.vdf`, and looks at `Rust` and `RustStaging`. `--no-game-maps` turns this and the
   folder next to the demos off.
5. **A download:** only with `--allow-download`. The parser downloads the URL from the demo header
   into the cache folder. The launcher always passes `--cache-dir` and `--allow-download`. Old map
   URLs often stop working, so keep the map files that you need.
6. **[Approximate terrain](#approximate-terrain)** from the recording, or no terrain when the
   recording holds too few ground points. The export prints a warning. `--require-map` makes the
   export fail instead.

Steps 3 and 4 only read. A map that is found there is used in place. A file counts as the map of the
demo when:

- its map checksum and world size equal the ones in the header, or
- the header has no checksum, and the world size and the file name fit. The name is the last part
  of the URL, and the game adds `_<number>` to it; or
- the header names no URL, and the file is called `<level>.<size>.<seed>.*`, as the game names a
  generated map.

The baked terrain has a warning when the map checksum does not match, or when the demo has none.

**Copies of used maps.** The game can clean up its map folder, and old download links stop working.
When the map checksum proves a map from an installed Rust client or from the `maps` folder next to
the demos, the parser copies it into the cache as `<key>.map` with its sidecar, about 60 MB per map.
The copy runs next to the export, or 5 seconds after the terrain of a watched demo is ready, and
uses the disk at most half of the time. It is read back and checked before it gets its name. A
failed copy is only a note. A map that was matched by name, a map from `--maps-dir` or `--map`, and
approximate terrain are never copied. The launcher setting **Keep a copy of used maps** is on by
default. The export copies when `--cache-dir` is given; `--keep-maps=false` turns that off. The empty
file `map-copy.lock` makes sure that only one copy runs at a time.

Subfolders are not searched. The index keeps the checksum of every file by path, size, and
modified time, so only new files are read. A folder of 92 maps takes 2 to 5 seconds the first time
and well under a second after that.

### Download safety

The URL comes from the demo, so the parser treats it as untrusted:

- The URL must use HTTP or HTTPS, must have a host, and must not hold a user name or password.
- The host must not be `localhost`, and none of its addresses can be loopback, private,
  link-local, carrier-grade NAT, multicast, broadcast, or unspecified. IPv6 forms that hide an
  IPv4 address are checked too.
- The parser follows redirects by hand and checks every new host the same way. It connects to
  the address that it checked, so a second DNS answer cannot send it somewhere else.
- The download can be at most 256 MiB, and it must match the `Content-Length` that the server
  sent.
- On a timeout, a connection error, or a status of 403, 408, 429, or 5xx, the parser tries
  again a limited number of times.
- It writes to a temporary file first and renames the file only after the whole download
  succeeds. Then it writes the sidecar.

### When the map loads

The export loads and bakes the map on its own thread, at the same time as it decodes the demo.
The archive writer waits for the terrain only at the end. In a batch export, each map is read
and baked once and then shared by every demo that uses it.

The map size in the `.map` file must equal the map size in the demo header. Otherwise the file is
not used, and a file given with `--map` stops the export.

## The `.map` file format

A `.map` file is a short header, followed by blocks of data that are usually LZ4-compressed.
Joined together, the blocks form one protobuf message.

Fixed-size integers are little-endian. Varints are unsigned LEB128. The parser rejects a file
that breaks any rule below.

### Header

```text
u32     version         9 or 10
i64     creation time   version 10 only; milliseconds since 1970
block   ...
```

- A file of 12 bytes or less is rejected.
- A version other than 9 or 10 is rejected. Version 9 is still common for training and arena maps.
- The parser does not use the creation time. The meaning comes from the values in real files,
  which are all plausible dates.

### Blocks

```text
varint  flags
varint  original length
varint  compressed length     only when bit 0 of flags is set
bytes   data                  compressed length bytes if compressed, else original length bytes
```

- Bit 0 of `flags` means the data is compressed with LZ4 block compression. It must
  decompress to exactly `original length` bytes.
- Bit 1 has no known meaning. The parser accepts it.
- Any other flag bit is rejected.
- Without bit 0, the data is stored as `original length` plain bytes.
- Both lengths are 1 through 67,108,864 bytes (64 MiB, `MAX_MAP_BLOCK_BYTES`). Zero is rejected.
- The file is at most 268,435,456 bytes (256 MiB, `MAX_MAP_BYTES`).
- All blocks together decompress to at most 536,870,912 bytes (512 MiB,
  `MAX_MAP_DECODED_BYTES`).
- Reading the blocks can take at most 100,000 read steps (`BODY_WORK_BUDGET`). A key, a varint,
  a fixed value, a run of bytes, and a nested message each count as one step.

### World message

The joined block data is one protobuf message:

| Field | Wire type | Meaning |
| --- | --- | --- |
| 1 | varint | World size in metres. Required, once, 1 through 100,000 (`MAX_WORLD_SIZE`) |
| 2 | length-delimited | One layer. Repeated |
| 3 | length-delimited | One prefab placement. Repeated |

- Only wire types 0, 1, 2, and 5 are accepted. Field number 0 is rejected.
- Unknown fields are skipped. A known field with the wrong wire type is rejected.
- A `height` layer is required.
- The map can have at most 200,000 prefab placements (`MAX_MAP_PREFAB_ENTRIES`).
- Reading the world message can take at most 50,000,000 read steps (`WORLD_WORK_BUDGET`),
  counted as for the blocks.

### Layer

A layer is one grid of map data, for example the height of the ground.

| Field | Wire type | Meaning |
| --- | --- | --- |
| 1 | length-delimited | Layer name: strict UTF-8, at most 128 bytes |
| 2 | length-delimited | Raw layer data |

- A layer needs a name. A known layer also needs its data.
- A repeated field 1 or 2, or one with the wrong wire type, is rejected. A name that is not valid
  UTF-8 is rejected.
- The parser knows six names: `height`, `water`, `topology`, `alpha`, `splat`, and `biome`. Each
  can appear once. A layer with another name is skipped, even when it has no data.

### Prefab placement

A placement puts one fixed object on the map.

| Field | Wire type | Meaning |
| --- | --- | --- |
| 1 | length-delimited | Category: strict UTF-8, at most 128 bytes |
| 2 | varint | Prefab ID: which object it is |
| 3 | length-delimited | Position: x, y, z in metres |
| 4 | length-delimited | Rotation: Euler angles in degrees. Missing means zero |
| 5 | length-delimited | Scale |

- A placement needs a category, an ID, a position, and a scale. A repeated field 1 to 5, or one
  with the wrong wire type, is rejected. A category that is not valid UTF-8 is rejected.
- A vector is a nested message with fields 1, 2, and 3 for x, y, and z, each a `fixed32` float.
  A repeated axis, another field number, or another wire type is rejected.
- A missing axis is zero. The game leaves a zero axis out, also for the scale of a flat object.
- A float that is not finite is rejected.
- Positions are centered on the middle of the map: X and Z go from about `-size/2` to `size/2`,
  and Y is the height in metres.
- The map does not record the order in which to apply the three rotation angles. The viewer
  applies them in YXZ order, which is not verified.

### Layer data

Each layer is a square grid. Rows go along Z and columns along X.

| Layer | One cell | Side length | Meaning |
| --- | --- | --- | --- |
| `height` | `i16` | 2 to 8,193 (`MAX_SOURCE_RES`) | Ground height |
| `water` | `i16` | 2 to 8,193 | Water surface height |
| `topology` | `u32` | 2 to 8,192 (`MAX_LAYER_SIDE`) | Bit flags such as road, beach, or ocean |
| `alpha` | `u8` | 2 to 8,192 | Ground visibility. The parser uses only its size |
| `splat` | `u8` per channel | 2 to 8,192 | Ground paint weights, up to 8 channels |
| `biome` | `u8` per channel | 2 to 8,192 | Climate zone weights, up to 5 channels |

`splat` and `biome` hold one square plane per channel, one plane after the other. Each channel is
one paint or one biome, and its value says how much of it the cell has.

The file does not store the side length or the channel count of `splat` and `biome`, so the
parser has to work them out from the byte count. That is not always clear: 80,000 bytes fits
both 2 channels of 200 × 200 and 8 channels of 100 × 100. The parser decides like this:

1. It picks an anchor side: the `alpha` side when that layer exists, else the `topology` side.
2. When the anchor side squared divides the byte count, the channel count must be between 1 and
   the number of colors in the palette (8 for `splat`, 5 for `biome`). If it is not, the layer is
   rejected. The parser does not try another side.
3. When the anchor side does not divide the byte count, the parser picks the side nearest to the
   anchor whose plane divides the bytes and whose channel count fits the palette. A tie goes to
   the larger channel count.
4. With no anchor at all, it picks the valid side with the most channels.

The chosen side is at most 8,192.

## How the parser bakes the terrain

The code is in `crates/core/src/terrain/bake.rs` and `surface.rs`. The bake makes the three
terrain files of the archive (see `replay-format.md`, section "Terrain") and the decor
list.

### Heights

A height cell is a signed 16-bit number. The parser turns it into metres like this:

```text
metres = raw * HEIGHT_SCALE + HEIGHT_OFFSET
       = raw * (1000 / 32766) - 500
```

So the range -32,768 to 32,767 maps to about -1,500.06 m to 500.03 m.

To keep the terrain small, the parser resamples the height grid to at most 1,025 × 1,025
points (`MAX_MESH_RES`). It uses bilinear filtering and keeps the first and last
points on the map edges. It writes the result to `terrain/heights.bin` as float32 metres.

The grid covers the whole map. The first point is at `(-size/2, 0, -size/2)`, and the distance
between points is `size / (points - 1)` on both axes. These values go into
`terrain/metadata.json` as `origin`, `stepX`, and `stepZ`.

### The color image

The bake paints a square image of the map from above. It aims for one pixel for every 0.5 m
(`TEXEL_METRES`), or the side of the map's paint layers when that is bigger. The image is never
larger than 2,048 × 2,048 pixels (`MAX_BAKE_SIDE`). On a 4,000 m map, for example, a pixel covers
about 2 m.

Each pixel is painted in these steps. Each step samples the source grids with bilinear
filtering:

1. **Ground paint.** Mix the colors of the splat channels by their weights. A pixel with no
   splat data keeps the default grass color.
2. **Biome.** Multiply the color by the mix of the biome tints.
3. **Water.** A pixel is water when the ocean, river, or lake topology bits cover more than half
   of it (`BAND_THRESHOLD`). It is also water when the water layer is higher than the ground by
   more than `WATER_DEPTH`. With a water layer, the color goes from deep to shallow blue with
   the depth (`WATER_TINT_DEEP_M`, `WATER_TINT_SPAN_M`). Without a water layer, water pixels get
   one flat blue.
4. **Beach.** Pixels that the beach topology bits cover by more than half become sand colored.
5. **Roads.** Pixels that the road bit covers by more than 65% (`ROAD_THRESHOLD`) become a road
   color. The road is gray, and it turns toward a dirt color where the splat layer has dirt or
   sand (`SOIL_FADE_START`, `SOIL_FADE_SPAN`).
6. **Swamp.** Water pixels with the swamp bit get the swamp water color.

The image is painted in bands of 64 rows (`BAND_ROWS`) on all CPU cores, and it is saved as an
8-bit RGB PNG in `terrain/surface.png`.

### Decor

The viewer has models for 64 kinds of small map objects, all under the game folder
`assets/bundled/prefabs/autospawn/decor/`. The bake keeps the placements whose prefab ID is in
that list and puts them in the `decor` list of the manifest. It keeps at most 11,000
placements, so that the manifest stays under its 4 MiB limit. When it drops placements, it adds a
warning. The list of IDs is in `crates/core/src/terrain/decor.rs`. It comes from the pinned
prefab catalog in `crates/core/data/prefabs.json`.

### Color tables

No source is recorded for any value in this section. `crates/core/src/terrain/palette.rs` holds
the values, and a test pins each one.

Splat colors, one per channel:

| Channel | R | G | B |
| --- | --- | --- | --- |
| 0 | 110 | 88 | 62 |
| 1 | 235 | 238 | 240 |
| 2 | 203 | 186 | 143 |
| 3 | 128 | 128 | 132 |
| 4 (default) | 110 | 138 | 76 |
| 5 | 66 | 96 | 52 |
| 6 | 160 | 155 | 145 |
| 7 | 128 | 120 | 108 |

Biome tints, one multiplier per biome:

| Biome | R | G | B |
| --- | --- | --- | --- |
| 0 | 1.18 | 1.02 | 0.72 |
| 1 | 0.92 | 1.02 | 0.82 |
| 2 | 0.98 | 1.00 | 1.05 |
| 3 | 1.25 | 1.28 | 1.32 |
| 4 | 0.68 | 0.95 | 0.62 |

Topology bits by name:

| Name | Bit | Name | Bit |
| --- | --- | --- | --- |
| `cliff` | 1 | `river` | 14 |
| `summit` | 2 | `lake` | 16 |
| `beachside` | 3 | `runway` | 20 |
| `beach` | 4 | `building` | 21 |
| `ocean` | 7 | `cliffside` | 22 |
| `monument` | 10 | `mountain` | 23 |
| `road` | 11 | | |
| `swamp` | 13 | | |

Line and water colors:

| Name | R | G | B |
| --- | --- | --- | --- |
| `RAIL_LINE` | 86 | 86 | 90 |
| `DIRT_LINE` | 139 | 114 | 84 |
| `BEACH` | 210 | 196 | 152 |
| `SHALLOW_WATER` | 88 | 132 | 162 |
| `DEEP_WATER` | 58 | 100 | 134 |
| `FLAT_WATER` | 62 | 104 | 138 |
| `SWAMP_WATER` | 72 | 92 | 74 |

### Bake constants

| Constant | Value | Unit | Source |
| --- | --- | --- | --- |
| `HEIGHT_SCALE` | 1000 / 32766 | Metres per stored height unit | Game value, source not recorded |
| `HEIGHT_OFFSET` | -500 | Metres | Game value, source not recorded |
| `WATER_DEPTH` | 0.15 × `HEIGHT_SCALE` (about 0.0046) | Metres (0.15 stored height units) | Game value, source not recorded |
| `TEXEL_METRES` | 0.5 | Target metres per image pixel | Project choice. `MAX_BAKE_SIDE` caps the image, so a map larger than 1,024 m gets bigger pixels |
| `SOIL_FADE_START`, `SOIL_FADE_SPAN` | 0.2, 0.4 | Splat weight | Project choice: how fast dirt or sand turns a road toward the dirt color |
| `BAND_THRESHOLD` | 0.5 | Share of a pixel | Project choice: how much of a pixel a topology bit must cover |
| `ROAD_THRESHOLD` | 0.65 | Share of a pixel | Project choice: roads are narrow, so they need more cover than other bits |
| `WATER_TINT_DEEP_M`, `WATER_TINT_SPAN_M` | 0.9, 1.4 | Metres | Project choice: the shallow to deep water color ramp |
| `MAX_BAKE_SIDE` | 2,048 | Pixels | Project choice: limits bake memory and time |
| `MAX_MESH_RES` | 1,025 | Points | Project choice: limits the height grid side |
| `BAND_ROWS` | 64 | Image rows per parallel band | Project choice: limits the memory of each band |

`WATER_DEPTH` is compared with the water depth in metres. Its value is 0.15 stored height units,
which is about 4.6 mm, not 0.15 m (15 cm). It is not decided which of the two was intended. A
pixel is water when the depth is strictly greater than this value.

## Approximate terrain

A server sends every client the list of all trees and bushes on the whole map, and the recording
keeps it (see `dem-format.md`, section "149: RPC"). Each entry has a prefab ID and a position, and
plants stand on the ground. That gives 35,000 to 130,000 ground heights per map. The code is in
`crates/core/src/terrain/approx.rs`, and `crates/assets/src/map/ground.rs` combines recordings:

1. **Collect ground points** from these sources:
   - the plant list, whose positions are rounded to about a metre;
   - plants, ores, and collectables near the recorder, with exact positions;
   - objects that lie on the ground, such as road signs, junk piles, and barricades;
   - the feet of standing players, including the recorder: the lowest ones per 2 m square;
   - foundations, which count as 1.15 m above the ground (the median) and have little weight.
2. **Add the points of other recordings** of the same map. Plants grow at other places after a
   server restart, so each recording adds new heights. The parser reads the first 10 seconds of up
   to 32 other demos of the map in the folder of the demo. It keeps all points in
   `<cache dir>\ground\<key>.ground` (1 to 4 MB per map), and later recordings add to them. The
   file can be deleted at any time.
3. **Fit a height grid** of up to 1,025 x 1,025 points, from coarse to fine. Cells next to a point
   follow the point, and all other cells relax to a smooth sheet (a biharmonic surface). Between
   points the ground stays smooth; no detail is made up. A player or object that would lie more
   than 1 m above the ground so far stands on something and is left out.
4. **Add the sea.** Cells more than 120 m away from every point that connect to the map border get
   a sea floor that falls gently to -10 m.
5. **Paint it.** The folder name of a plant prefab names its biome and whether it grows in a
   forest. Each cell takes the biome of the nearest plant. Low ground becomes beach.

The result goes through the same bake as a real map. The manifest gets a coverage warning that
starts with `Approximate terrain:`, and the viewer shows a **Terrain: approximate** row.

Accuracy against the real maps, over all land and within 50 m of the players in the recording. Each
row uses only the demo itself:

| Map | Median error | 90% within | Median near players | 90% near players | Land and sea agree |
| --- | --- | --- | --- | --- | --- |
| 5,000 m, generated | 0.49 m | 3.4 m | 0.15 m | 1.1 m | 97% |
| monthly w54.v1 | 0.55 m | 3.5 m | 0.24 m | 1.2 m | 97% |
| medium w24.v1 | 0.67 m | 4.0 m | 0.24 m | 1.6 m | 97% |
| medium w51.v2 | 0.76 m | 4.5 m | 0.34 m | 1.5 m | 97% |
| medium w28.v2 | 0.76 m | 4.4 m | 0.37 m | 2.2 m | 97% |
| monthly w43.v2 | 0.85 m | 4.6 m | 0.31 m | 1.7 m | 97% |

With the other local demos of the map, w54 improves to 0.34 m and 2.2 m (3 more demos), and w43 to
0.58 m and 3.2 m (10 more demos). The real maps were used only to measure, never to rebuild.

The largest errors are at monuments, rivers, cliffs, and lakes, where no plants grow. Roads,
rivers, rocks, and decor are missing. Players and buildings keep their true positions, so they can
float above the ground or sink into it. About 4% of the standing players are off by more than
0.5 m, and 1% by more than 1 m.

**A trimmed demo** has no plant list. When the cache or another demo in its folder has the points of
the map, it gets the same terrain. Otherwise only the ground near its players is known (a median
error of 0.2 to 1.2 m within 50 m), and the rest is a guess without a sea. The warning says so.
Fewer than 200 ground points give no terrain.

### Monuments with a known place

Only monuments whose exact place follows from the recording are placed. The server sends the map
marker of every vending machine at the start of a recording
(`assets/prefabs/deployable/vendingmachine/vending_mapmarker.prefab`). The machines of these
monuments sit at fixed offsets from their origin (`crates/core/src/terrain/approx/landmarks.rs`):

| Prefab ID | Prefab below `assets/bundled/prefabs/autospawn/monument/` | Markers |
| --- | --- | --- |
| 1,879,405,026 | `medium/compound.prefab` (Outpost) | 16 |
| 1,873,767,918 | `fishing_village/fishing_village_a.prefab` | 3 |
| 3,605,784,707 | `fishing_village/fishing_village_b.prefab` | 3 |
| 179,019,713 | `fishing_village/fishing_village_c.prefab` | 3 |

Every marker must lie within 2 cm of its place, or there is no placement. On the six maps, all 24
monuments were found within 1 mm of the map file, and the markers of players never matched. The
placements go into the decor list of the manifest like the decor of a real map, and a second
warning names them and the markers as their source. The viewer draws a placement only when it has a
model for the prefab, so without one nothing shows. The ground within 85 m of the Outpost is level
at the height of its origin, and the fit uses that. The fishing villages do not change the ground.

## Known limits and approximations

These parts are reverse-engineered and not checked against a game source:

- The terrain constants and colors: `HEIGHT_SCALE`, `HEIGHT_OFFSET`, `WATER_DEPTH`, the splat
  colors, the biome tints, the topology bits, and the line and water colors. The bake density
  and thresholds are project choices, not game values. The terrain in the viewer is an
  approximation of the game's terrain, not a copy.
- Block flag bit 1. The parser accepts it, but no source records its meaning.
- The order of the Euler angles of prefab placements. The map does not record it.
