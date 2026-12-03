# Rust map files

A Rust server builds its world from a `.map` file. The file holds the shape of the ground, the
paint on it (grass, sand, snow, roads, water), and the position of every fixed object, such as
rocks, monuments, and cliffs. A game client downloads the map from the server before it joins.

A `.dem` recording does not contain the map. It only names it. To draw the ground under a
replay, the parser finds the same `.map` file, reads it, and bakes two things into the
`.rustreplay` archive: a height grid and a color image. It also copies the positions of some
map objects so that the viewer can draw them.

Only `export` needs the map. The `chat` and `players` commands work without it.

This document covers:

1. [How the parser finds the map](#how-the-parser-finds-the-map) for a demo.
2. [The `.map` file format](#the-map-file-format), as far as the parser reads it.
3. [How the parser bakes the terrain](#how-the-parser-bakes-the-terrain) from the map.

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

The parser writes the sidecar after a download. It accepts a cached map only when the file
matches its sidecar. When the size and the modified time match, it trusts the file. When only the
modified time changed, it hashes the file again and compares the hash. A map without a sidecar
is not used. To force a new download, delete both files.

`rdp-cli map <demo> --cache-dir maps` prints the key, the path, and whether a valid cached
copy is present.

### Where the map comes from

The parser looks for the map in this order (`crates/assets/src/map.rs`):

1. **`--map <file>`:** the file that you give. The parser uses it as it is and does not check a
   sidecar.
2. **The cache:** `<cache dir>\<key>.map`, when it matches its sidecar.
3. **A download:** only with `--allow-download`. The parser downloads the URL from the demo header
   into the cache folder. The launcher always passes `--cache-dir` and `--allow-download`.

When none of these works, the export fails with an error that says which step is missing.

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

The map size in the `.map` file must equal the map size in the demo header. Otherwise the export
fails.

## The `.map` file format

A `.map` file is a short header, followed by blocks of data that are usually LZ4-compressed.
Joined together, the blocks form one protobuf message.

Fixed-size integers are little-endian. Varints are unsigned LEB128. The parser rejects a file
that breaks any rule below.

### Header

```text
u32     version         always 10
u64     world seed      not verified; the parser ignores these 8 bytes
block   ...
```

- A file of 12 bytes or less is rejected.
- A version other than 10 is rejected.
- The parser assumes that the 8 bytes after the version hold the world seed, but no source
  confirms it, and the parser does not use them.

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
- A position axis can be missing, and then it is zero. A scale needs all three axes.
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

## Known limits and approximations

These parts are reverse-engineered and not checked against a game source:

- The terrain constants and colors: `HEIGHT_SCALE`, `HEIGHT_OFFSET`, `WATER_DEPTH`, the splat
  colors, the biome tints, the topology bits, and the line and water colors. The bake density
  and thresholds are project choices, not game values. The terrain in the viewer is an
  approximation of the game's terrain, not a copy.
- Block flag bit 1 and the 8 header bytes after the version. The parser accepts them, but no
  source records their meaning.
- The order of the Euler angles of prefab placements. The map does not record it.
