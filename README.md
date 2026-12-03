# Rust Demo Preview

Rust Demo Preview is a desktop tool to watch Rust `.dem` recordings in a 3D browser viewer,
extract chat and player data, and trim demo files.

<!--
[![Watch the Rust Demo Preview trailer](https://img.youtube.com/vi/VIDEO_ID/maxresdefault.jpg)](https://www.youtube.com/watch?v=VIDEO_ID) -->
[![Watch the Rust Demo Preview trailer](docs/trailer-placeholder.svg)](https://www.youtube.com/watch?v=VIDEO_ID)

## Quick Start

1. **Download the release:** Get the latest `RustDemoPreview-*.zip` from the
   [GitHub Releases page](https://github.com/jxtt-dev/rust_demo_preview/releases) and extract it
   to a folder.
2. **Add your demos:** Copy your `.dem` files into the `demos\` folder (or choose another folder
   inside the app).
3. **Open the launcher:** Double-click `RustDemoPreview.exe`.
4. **Download 3D models (first time only):** Click **Fetch Assets** on the right panel. This
   downloads the 3D models needed by the viewer.
5. **Export a demo:** Select up to 8 demos in the table and click **Export Selected**. Exported
   `.rustreplay` files are saved to the `output\` folder.
6. **Open the 3D viewer:** Click **Start Viewer**, then click **Open in Browser**.
7. **Load your replay:** Click **OPEN .RUSTREPLAY** in the browser and select a file from the
   `output\` folder.

The launcher also includes two other tabs:

- **Data extraction:** Export chat logs and player lists straight from `.dem` files.
- **Demo trimming:** Cut a `.dem` file down to a shorter start and end time.

> **Windows only.** Currently the project has only been tested on Windows 10/11.

## Demo Limits and Resource Usage

- **File limits:** Supports `.dem` files up to **2.5 GB** and recordings up to **45 minutes** long.
- **Memory (RAM):** Exporting a demo uses a large amount of RAM, roughly **6 to 7 times** the size
  of the `.dem` file. For example, a 350 MB demo can use more than 2 GB of RAM, and a maximum-size
  2.5 GB demo can require up to 16 GB. Exporting several demos at once multiplies memory usage, so
  export large demos one at a time if your PC has limited RAM.
- **Disk space:** The 3D models require about **220MB** of disk space. Exported `.rustreplay` files are often larger than the
  original `.dem` recordings.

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
`Cargo.lock`. Each keeps its own license.

This project is not affiliated with, sponsored by, or endorsed by Facepunch Studios. "Rust"
and all game assets are the property of Facepunch Studios.
