# Asset files of the installed game

The viewer can take its models and textures straight from an installed Rust client. This document
describes the files that `crates/gamefiles` reads, the files that it gives to the page, and the
choices behind the picture.

Facepunch does not publish these formats. Everything here was worked out from the files on disk
(client of 2026-12-18/19). Nothing was encrypted. Every blob has a version number, and the reader
refuses a version that it does not know, so a game update leads to an error and not to a wrong
picture. The older Unity client (`Bundles\`), such as RustStaging, is not supported.

1. [How the tool uses the files](#how-the-tool-uses-the-files)
2. [Files of the page](#files-of-the-page)
3. [Materials](#materials)
4. [Detail levels](#detail-levels), and what to do after a game update
5. [The formats of the game](#the-formats-of-the-game)

## How the tool uses the files

- The launcher opens the store for shared reading when the viewer starts, builds each model when the
  page asks for it, and copies nothing to disk. Answers carry `Cache-Control: no-store`.
- The state of the store is the length and write time of `client.fpack`. It is compared after every
  answer. When the game was updated meanwhile, the store is opened again and the request repeated,
  up to three times.
- `/local/catalog.json` names the local models, with the selection rules of the downloaded set.
  Prefabs without anything to show are left out, or a variant takes their place.
- `/local/model/<prefab path without .prefab>?level=N` gives a model without the levels finer than N,
  and `/local/texture/<name>?limit=N` a texture without the mips above N pixels.
- The page uses, for each model: the local one, else the downloaded one, else a placeholder. It needs
  a GPU with BC1, BC4/BC5, and BC7 textures; without them it uses only the downloaded models.
- The corrections for the downloaded models (`modelFixes.ts`) do not touch local ones.

## Files of the page

Both are little endian and start with a magic and `u32` version 1.

**Model, `RDPM`:** magic, version, length of the JSON text, a zero word, the text padded to four
bytes, then vertex and index data. Offsets in the text count from the start of that data. The text
has the bounds, `levels` (error in metres and triangles), `materials`, and `parts`. A part is one draw
call: material, vertex count, offsets of position (3 f32), normal, uv, optional second uv, colour and
paint, index offset, `wide` (u32 indices), and first index and count for each level.

**Texture, `RDPT`:** magic, version, block format, sRGB flag, number of mips, three zero words, then
width, height, offset, and size of each mip from the largest on, then the blocks of the game
unchanged. Rows run from bottom to top. The name is the GUID with `s` (sRGB) or `l` (linear).

## Materials

- **Colour space.** The game stores no flag. Normal maps and textures with one or two channels are
  linear, everything else is sRGB. Colour properties are sRGB; the colour in the header and HDR values
  above 1 are linear.
- **Blend layers** 1, 2, and 3 are scaled by the red, green, and blue vertex colour, the detail blend
  by alpha: `saturate(pow(mask * vertex * factor, falloff))`. `_BlendLayerN_UVSet` and `_UVSec` above 0
  mean the second uv set. A mesh painted this way does not use its vertex colours as a tint.
- `_ApplyVertexColor` = 1 tints, `_ApplyVertexAlpha` = 1 makes see-through.
- The keyword `_SPECGLOSSMAP` can be left over. The specular workflow counts only when the shader name
  has "Specular" or `_MATERIALTYPE_SPECULAR_COLOR` is set.
- `_OFFSETEMISSIONONLY_ON`: the offset of the base texture is for emission only.
- Foliage takes `_BaseColor`, not the leftover `_Color`. `Cliff.shader` takes `_RockAlbedo` as shades of
  gray with its own tiling, and a constant ground tint with `_BIOMELAYER_ON`.
- Hidden: effect and deferred decal shaders, and meshes that only game code shows, such as the blur
  of a turning rotor. The triangular armored hatch is stored open and is closed by constants.
- Texture slots of kind 4 name a texture that the game does not ship.
- Not drawn as in the game: reflections, the detail layers of terrain-blended rocks (they look a
  little darker), wetness, snow, and rust. Lamps always show their lit look.

## Detail levels

The game keeps reduced meshes with the distance between their surface and the original. That number
says nothing about parts that vanish or about a level that carries another picture. So
`tools/levels/measure.mjs` draws each level next to the full model at falling sizes, from three sides,
and notes the error from which on both pictures agree. `crates/gamefiles/data/levels.txt` holds these
numbers and nothing else: prefab, triangles of each level, and the error in metres of each level after
the first, or `-` for a level that never passes. The limits, for a picture of `n` pixels: at most
20 % + 200/n of the pixels change by more than 8 of 255 and 3 % + 40/n by more than 32; the mean colour
moves by at most 4; the covered area changes by at most 5 % + 60/n; and in no small block does the
tint move by more than 6. No side shows a model from below, so a ceiling that loses its relief passes;
`LEVEL_RULES` in `demo_viewer/src/scene/detailLevels.ts` holds such exceptions.

**After a game update**, a model keeps its measured levels as long as the triangles of its levels stay
the same. A changed or new model uses four times the error that the game notes, which is enough for
three of four levels. To measure those models:

```powershell
node tools/levels/measure.mjs "D:\SteamLibrary\steamapps\common\Rust"
```

It needs Cargo, the packages of `demo_viewer`, and Chrome, prints how many models changed, and measures
only those: about 20 seconds for 40 models, about 20 minutes for all. Then build the tool again. A
change of textures alone is not noticed; empty `levels.txt` first to measure everything.

## The formats of the game

Offsets are bytes from the start of the blob unless noted. All values are little endian. A "section"
is a pair `u64 offset, u64 count`. Marks: **[V]** verified (how is stated), **[I]** inferred from values
that fit, **[?]** unknown.

### Store

| File | Content |
|---|---|
| `client.fpack` (85 MB) | index: 350 476 entries, path strings, shard table |
| `store/<type>/<shard:04>.fblk` | blobs back to back; an entry gives shard, offset, size |
| `store/blobs/XX/<key hex>` | large blobs as single files (`shard == 0xFFFFFFFF`), named after their SHA-256 |

#### Index, `FPAK` version 6, header 0x90 bytes

| Offset | Field |
|---|---|
| 0x00 | `FPAK`, u16 version 6, u16 flags 2, u32 28 [?], u32 header size, u64 file size at 0x10 |
| 0x20 | entries (120 B each), sorted by GUID (as two u64) [V: whole table] |
| 0x30 | path hash table, 16 B: u64 hash, u32 entry, u32 0. Hash algorithm unknown [?]; not needed |
| 0x40 / 0x50 | string offsets (u32) / string blob; string *i* is the path of entry *i* [V] |
| 0x60 | 4 string ids: cook version text (`ferrite-cook/3 cooked-format/1 ...`), commit, "data-only", type table |
| 0x80 | shards, 24 B: u32 type, u32 shard, u64 size, u64 hash |

Entry: `guid[16]`, `i64 sub` (Unity file id or a derived id), `key[32]` = SHA-256 of the blob [V on 3 blobs],
`hash[32]` [?], `u64 offset`, `u64 size`, `u32 type` (low 16 bits; high bits are flags [?]), `u32 index`, `u32 shard`, `u32 0`.

The prefab id used in demos is the first u32 of `md5(lowercase path)` [V: 500 of 500 against catalog.json].

#### Types

| Id | Type | Entries | MB | Magic, version |
|---|---|---|---|---|
| 1 | prefab | 17 588 | 1 835 | FCAB 3 |
| 2 | scene | 353 | 2 360 | FCAB 3 |
| 3 | data (ScriptableObjects, materials as Unity objects) | 21 826 | 1 102 | FCAB 3 |
| 4 | string-pool | 1 | 4 | FCAB 1 |
| 5 | model | 15 404 | 243 | FCAB 3 |
| 6 | mesh | 60 583 | 1 547 | FMSH 2 |
| 7, 21, 22 | convex mesh, triangle BVH | 8 610 | 261 | FCOL 2 |
| 9 | clip | 4 623 | 292 | FCLP 2 |
| 11 | texture (CPU side) | 1 005 | 855 | FTEX 1 |
| 13 | render-mesh | 140 582 | 2 843 | FRMS 5 |
| 14 | gpu-texture | 19 372 | 35 813 | FGTX 1 |
| 15 | render-material | 8 927 | 61 | FMTL 2 |
| 16, 23 | audio, video | 11 526 | 1 403 | FACL 1, FVCL 1 |
| 18 | terrain-data | 17 | 77 | FTRD 1 |
| 26 | lod-chain | 39 893 | 14 | FCAB 1 |

Also present once each: script-index 8, asset-index 10, lod-meshes 17, prefab-attributes 20; 162 text blobs (12).
All blobs start with magic, `u16 version`, `u16 type`. FCAB version 1 blobs are **not** object graphs; each has its own layout.

### Prefab, scene, data, model: `FCAB` version 3

A flattened Unity object graph that still has the serialized field names. Nested prefabs are already resolved.
Nine sections from 0x18:

0. objects, 64 B: `i64 file id, i64 [?], u32 class id, u32 class name (string), u32 flags [?], i32 owner GameObject, i32 parent
   GameObject, u32 first+count components, u32 first+count children, u32 first node, u32 node count, i32 script`
1. link list (u32 object indices); component and child ranges point into this list
2. nodes, 12 B: `u8 kind, u8 sub, u16, u32 a, u32 b`
3. u32 key (string id) per node, 4. string offsets, 5. string blob
6. external references, 16 B: `i64 file id, u32 guid index, u32 type`; 7. GUIDs; 8. sorted id table

Node kinds: 1 scalar (sub 1 int in b, 3/4 float bits in b, otherwise string a), 2 map (a first child, b count), 3 sequence,
4 external reference, 5 local reference (a = object index), 6 null.
[V: all 17 588 prefabs parse; owner/parent links checked on the metal door, 73 of 73]

Some viewmodels hold orphaned renderers with owner -1 (67 prefabs); they have no GameObject and are skipped.

**What to draw** (this gives the bounds of the downloaded models): active in the hierarchy, `m_Enabled`,
`m_CastShadows != 3`, and level 0 of a `LODGroup` (`m_LODs[].renderers[]`) or of a MonoBehaviour with
`States[] {distance, renderer | mesh}`. The root's own position and rotation are ignored, its scale is kept.
Some renderers are only switched by game code, e.g. the rotor blur discs of helicopters (enabled in the prefab).

### Render mesh: `FRMS` version 5

`guid` 0x18, `i64 Unity mesh file id` 0x28, u32 vertices 0x30, triangles 0x34, meshlets 0x38, *stored* vertices 0x3c,
u8 level 0x44 (0 or 0xFF base, 1.. generated), bounds centre 0x50, half extent 0x5c, radius 0x68. Sections from 0x78:

0. streams, 48 B: `u8 semantic, u8 format, u8 components, u8 bytes per component, u32 stride, u64 file offset, f32x4 bias, f32x4 scale`
1. submeshes, **56 B**: `u32 first index, u32 index count, u32 first meshlet, u32 meshlet count`, bounds
2. meshlets, 64 B: sphere and cone, `u32 vertex offset` 0x30, `u32 triangle byte offset` 0x34, `u32` 0x38 (another, tighter offset [?]),
   `u8 vertices` 0x3c, `u8 triangles` 0x3d, `u8 submesh` 0x3e
3. meshlet vertex list (u16), 4. local triangle indices (u8), 6. vertex data, 7. name, 8. bones (64 B: 3x4 row-major bind pose, sphere)

There is no classic index buffer: index = `vertexList[meshlet.vertexOffset + local]`.
Stored vertices = 0 means a generated level: it only has meshlets and uses the vertices of the base mesh with the same GUID and file id.

Semantics: 0 position, 1 normal, 3 colour, 4.. UV0.., 12 weights, 13 bone indices, 14 [?].
Formats: 0 f32, 2 unorm8, 4 unorm16, 8 **u16** (`v * scale + bias`, raw for bone indices), 9 octahedral normal, 2 x snorm16.

[V: positions of one wall mesh against its FMSH float copy, max. error 2.8e-5; all prefabs export without an index out of range.
Not checked: meshes above 65 535 vertices are read as u32 lists by size only]

Unity's built-in primitives (GUID all zero except the last byte; ids 10202 cube, 10206 cylinder, 10207 sphere, 10209 plane, 10210 quad)
are not in the pack and must be generated.

`FMSH` 2 (type 6) is a plain float mesh, mostly positions only for collision. Not needed for drawing.

### Chain of detail levels (type 26, `FCAB` version 1)

Section at 0x38: levels, 40 B: `guid, i64 mesh id` 16, `f32 error` 24, `u32 triangles` 28, `u16 first
material` 32, `u16 material count` 34, `u8 level of the artist` 36, `u8 reduction` 37, `u16` 38 [?].
Section at 0x48: materials, 24 B: `guid, i64 file id`. Each level has its own range of them. Section at
0x58: an `FLD1` blob [?].
[V: of 10 490 renderers, 10 313 have a chain and its level 0 is always their own mesh. 177 name a chain
that does not exist; they stay at full detail. Skinned meshes have no chain.]
The error is in metres before the scale of the renderer. The switch distances of the artists
correspond to about 0.85 pixels at 1080p.

### Texture: `FGTX` version 1

`guid` 0x18, u32 width, height, mips 0x30, u8 format 0x3c, u8x4 swizzle 0x3d, then wrap/filter/anisotropy [I],
mip table (offset, count) 0x60, data 0x70, name 0x80. Mip record, 24 B: `u32 width, u32 height, u64 offset, u64 size`.
**Mip offsets count from the start of the file** and the smallest mip comes first, so "all mips up to N" is one contiguous read.

Formats: 1 BC1, 4 BC4, 5 BC5, 7 BC7, 8 RGBA8. Swizzle values: 0 same channel, 1 zero, 2 one, 3 R.
Usual pairs: occlusion BC4 `R R R 1`, metallic/smoothness BC4 `0 0 0 R`, normal BC5 (z rebuilt in the shader).
There is no sRGB flag that I found; the material slot decides (base colour, specular colour and emission are sRGB).
[V: 3 823 textures of the current model set convert to KTX2 with untouched blocks; the ones in the sample upload in WebGL without errors]

### Material: `FMTL` version 2

Shader GUID 0x18; state 0x60: `u8 class` (0 opaque, 1 cutout, 2 transparent, 3 UI/refraction [?]), `u8` [?],
`u8 cull` (0 off, 1 front, 2 back), `u8 0`; queue 0x64; linear base colour 0x6c; base texture scale/offset 0x7c;
index of the base texture slot 0x8c and normal slot 0x90 (0xFFFFFFFF = none); effective alpha cutoff 0x94.
Sections from 0xb0: textures (72 B: name, kind, GUID, id, GUID, id, scale/offset; kind 0 not set, 1 a flat texture, 4 not shipped), properties
(24 B: name, type 0 float / 2 vector, f32x4), keywords, tags, disabled passes, string offsets, string blob.
String 0 is the material name, string 1 the Unity shader path.

[V: all 8 927 parse; class and cull agree with `_ALPHATEST_ON`, `_Mode`, `_Cull`. For foliage the cutoff at 0x94 differs from `_Cutoff`]

So the class, cull mode, and cutoff that the engine itself uses can be read directly.

### Shaders

* No shader code in the pack. The only shader asset is `Shaders.shadervariants` (a list of Unity keywords).
* `RustClient.exe` contains 372 SPIR-V modules (59 MB) and a JSON description for each of 7 surface materials:
  `opaque_lit, alpha_tested, transparent, transparent_kinds, unlit, impostor, impostor_card` (Slang, SPIR-V 1.6, Vulkan 1.3). No DXBC or DXIL.
* All Unity shaders are mapped onto one record, `FerriteMaterial` (384 B): colour, scale/offset, flags, base, normal, surface, occlusion and
  emission texture, specular, emission, detail maps, rust, wetness, shore, 3 blend layers.
* `fossilize.*.foz` in the game folder is a Fossilize pipeline cache; 92 entries (6.5 MB) look like shader modules [I, by the tag number and size].

**Not usable in a browser:** 359 of 372 modules read their data through raw GPU addresses (`PhysicalStorageBufferAddresses`), and the material
modules index one array of 65 536 textures. WebGL2 and WebGPU have neither. They are also the game's own code and should not be copied.
What is useful is the material data (section 5). The look of layered shaders has to be rebuilt by hand.


### Coordinates

Unity space, left-handed. For glTF: negate x of positions and normals, flip the triangle order, mirror matrices as `S * M * S`.
UVs need no flip. Skinned meshes: `sum(weight * bone world * bind pose)`. [V: bounds and pictures]

### Still open

Path hash; second hash in the entries; entry flag bits; stream semantic 14; material state byte 1 and class 3; `FLD1`; `FTRD`, `FCLP`, `FCOL`;
which of the pack's formats change with a game update (every blob has a version number, so a reader can refuse an unknown one).
