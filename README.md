# Rust Demo Preview

Rust Demo Preview is a desktop tool to watch Rust `.dem` recordings in a 3D browser viewer,
extract chat and player data, and trim demo files.

**Demo video:** Click the thumbnail below to watch

[![Watch the Rust Demo Preview trailer](https://img.youtube.com/vi/yda7WwpxJXA/maxresdefault.jpg)](https://www.youtube.com/watch?v=yda7WwpxJXA)

## Quick Start

1. **Download the release:** Get the latest `RustDemoPreview-*.zip` from the
   [GitHub Releases page](https://github.com/jxtt-dev/rust_demo_preview/releases) and extract it
   to a folder.
2. **Open the launcher:** Double-click `RustDemoPreview.exe`.
3. **Check the Rust folder:** The launcher finds an installed Rust client and says what it can use
   from it. See [Rust Folder](#rust-folder).
4. **Without Rust on this PC:** Copy your `.dem` files into the `demos\` folder (or choose another
   folder), and click **Fetch Assets** on the right panel once to download the 3D models.
5. **Watch a demo:** Click **Watch** next to a demo. The browser opens and the demo plays right
   away, without an export. The launcher finds the map by itself; see [Maps](#maps).

You can also click **Start Viewer** and **Open in Browser**, and then drop a `.dem` or
`.rustpack` file into the page or click **OPEN DEMO OR REPLAY**.

**Converting** is optional. **Convert Selected** and **Convert All** store demos as `.rustpack` files in
the `output\` folder. Such a file opens faster, plays without a decode, and holds the original demo in
compressed form, so **Restore** gives you the same `.dem` file again. Choose **Replay only** for a smaller
file to share; it cannot be turned back into a `.dem`. The launcher never changes or deletes your demos.

A `.dem` file plays only while the launcher runs, because the launcher decodes it. A `.rustpack` also
opens without it.

The launcher also includes two other tabs:

- **Data extraction:** Export chat logs and player lists straight from `.dem` files.
- **Demo trimming:** Cut a `.dem` file down to a shorter start and end time.

## Rust Folder

One folder supplies everything: demos from `Demos\`, maps from `maps\`, and models and textures from
the files of the game. Choose the folder that holds `RustClient.exe`, one inside it, or one that
contains it. The launcher only reads there. The **Demo Folder** and **Maps Folder** fields replace the
folders of the game when you fill them in.

Models come from the game files while you watch, so nothing is downloaded or copied. If the game lacks
a model, the viewer takes the downloaded one, then a placeholder. This needs the client of December
2026 or later. An older client with a `Bundles\` folder, such as RustStaging, still supplies demos and
maps, but needs **Fetch Assets** for the models. [docs/game-files.md](docs/game-files.md) has the
details.

## Maps

A demo names its map but does not contain it. The **Map** column shows whether the launcher found
the map file and where. It looks in its own map cache, in the **Maps Folder** that you can set, and
in the `maps` folder of every installed Rust client, where the game keeps the maps of the servers
you joined. It recognizes a map by its checksum, so the file name does not matter, and it never
changes those folders.

If there is no local file, the launcher downloads the map from the URL in the demo. Many old URLs no
longer work. Then the demo gets approximate terrain, which is rebuilt from the trees, objects, and
player positions in this and other demos of the same map. Hills, coast, and biomes are about right,
but roads, rivers, and most monuments are missing. The viewer marks such a replay with
**Terrain: approximate**.

**Keep a copy of used maps** (on by default) copies the map of each demo that you watch or export
from the Rust folder into the map cache, so it is still there when the game deletes it. That takes
about 60 MB per map; the launcher shows the folder and its size.

> **Windows only.** Currently the project has only been tested on Windows 10/11.

## Demo Limits and Resource Usage

- **File limits:** Supports `.dem` files up to **2.5 GB** and recordings up to **45 minutes** long.
- **Memory (RAM):** Exporting a demo uses a large amount of RAM, roughly **6 to 7 times** the size
  of the `.dem` file. For example, a 350 MB demo can use more than 2 GB of RAM, and a maximum-size
  2.5 GB demo can require up to 16 GB. Exporting several demos at once multiplies memory usage, so
  export large demos one at a time if your PC has limited RAM.
- **Memory while you watch a demo:** The launcher keeps the decoded demo in memory until you close
  the viewer tab. A 330 MB demo needs about 1.5 GB at the start and less afterwards. At most two
  demos can be open.
- **Disk space:** The 3D models require about **260 MB** of disk space when you download them, and none
  when they come from the Rust folder. A `.rustpack` file with the original demo takes a quarter to a half
  of the size of a large `.dem`. A demo of a few megabytes can get larger, because the file also holds the
  terrain. The older `.rustreplay` files still open; see [docs/cli.md](docs/cli.md) to write them.

## Building from Source

**Toolchain:** Windows (MSVC), Rust `1.100` (`rust-toolchain.toml`), Node.js `>=22.13`, MSVC C++
build tools, CMake (`libz-ng-sys` / `zlib-ng`), and the WebView2 runtime (included in Windows 10/11).

**Build:**

```powershell
cd demo_viewer
npm ci
npm run build
cd ..
cargo build --release --locked -p demo_parser_launcher -p demo_parser_cli
```

**Runtime layout:** Outputs `target\release\RustDemoPreview.exe` and `target\release\rdp-cli.exe`.
`RustDemoPreview.exe` locates its project root from its own directory or up to two parent
directories containing `demo_viewer\`, serves `demo_viewer\dist\`, and reads fetched models from
`demo_viewer\public\assets\`. For a portable folder, place `RustDemoPreview.exe` alongside
`demo_viewer\dist\`.

**Release package:** `cargo xtask dist` builds the viewer and release binaries and packages
`target\package\RustDemoPreview-<version>.zip`. Remove `demo_viewer\public\assets` first; Vite
copies `public\` into `dist\`, and the packager rejects any `.glb` files.

Check [/docs](docs/) for more documentation, and see [CONTRIBUTING.md](CONTRIBUTING.md) to contribute.

## Planned Features + Changes
- [ ] Add monument 3D models
- [ ] Improve baked map textures
- [ ] Add oceans and rivers to viewer
- Plus much more

## Third-party content

The viewer uses three.js, React, and zip.js. The programs use the Rust crates listed in
`Cargo.lock`. Each keeps its own license. `rdp-cli` and the launcher contain Zstandard (`zstd-sys`),
Copyright (c) Meta Platforms, Inc. and affiliates, under the BSD 3-Clause License.

This project is not affiliated with, sponsored by, or endorsed by Facepunch Studios. "Rust"
and all game assets are the property of Facepunch Studios.
