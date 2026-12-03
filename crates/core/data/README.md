# Embedded catalog snapshots

The parser embeds three JSON snapshots with `include_str!` in
`crates/core/src/catalog.rs`. Each file carries a `revision` string. At load time the code
compares that string with a pinned constant. The first use of a snapshot panics when the string
does not match. The revision check does not hash the file, so the `sources` digests in
`prefabs.json` and `items.json` are the real record of the upstream bytes that came in.

| File | Revision constant | Records |
| --- | --- | --- |
| `prefabs.json` | `CATALOG_REVISION` = `carbon-aa4ff7e893e0-ec76023b1442` | Game prefabs: id, name, asset path, components |
| `items.json` | `ITEM_CATALOG_REVISION` = `carbon-items-ef6720ef` | Items: id, short name, display name |
| `pooled_strings.json` | `POOLED_STRINGS_REVISION` = `pooled-rust-2026-10` | Pooled string id to effect prefab asset path |

All three files use pretty JSON with a two-space indent, one trailing newline, and LF line
endings. `rdp-cli assets verify-metadata` writes LF, so a refresh changes content lines only.
The repository `.gitattributes` stores text files with LF line endings, so a Windows checkout
keeps the same bytes in Git. Keep the format when you edit a file by hand.

## Provenance

### `prefabs.json`

- Endpoints: `https://api.carbonmod.gg/meta/rust/prefabs.json` and
  `https://api.carbonmod.gg/meta/rust/entities.json`.
- Revision: `carbon-aa4ff7e893e0-ec76023b1442`. It joins the first 12 hex digits of the two
  source digests: `aa4ff7e893e0` (entities) and `ec76023b1442` (prefabs).
- Source records, with the SHA-256 digest of each response, are in the `sources` array of the
  file.
- Snapshot date: not recorded in the file. The digests pin the exact upstream content.

### `items.json`

- Endpoint: `https://api.carbonmod.gg/meta/rust/items.json`.
- Revision: `carbon-items-ef6720ef`. The suffix `ef6720ef` is the first 8 hex digits of the
  source digest.
- The `sources` array of the file holds the URL and the SHA-256 digest.
- Snapshot date: not recorded in the file. The digest pins the exact upstream content.
- Item icons follow `https://cdn.carbonmod.gg/items/<shortname>.png`.

### `pooled_strings.json`

- Source: not recorded. No upstream URL is stored.
- Revision: `pooled-rust-2026-10`.
- Snapshot date: the revision text marks the snapshot as October 2026.
- SHA-256 digest of the checked-in file:
  `ae0f7588286cc6e8e5817fbb6b7e8977f6f4dcf165258852d48870b09b044ebb`. The digest
  records the bytes in this repository, not the upstream bytes. The file is 15,635 bytes.

## Verify or rewrite the snapshots

`rdp-cli assets verify-metadata` downloads the Carbon snapshots. It checks each response
against its pinned SHA-256 digest, and then rewrites `prefabs.json` and `items.json` in this
directory. The command is for maintainers. It fails when an upstream snapshot changed, because a
changed upstream needs a pin update (see below). It does not write `pooled_strings.json`.

Carbon owns the Carbon API and its data. Use these snapshots as reference data. This project's
MIT license does not cover these snapshots or the game content that they describe.

## Updating pins

### Asset commit change

1. Set `ASSET_COMMIT` in `crates/assets/src/pins.rs` to the new commit.
2. Set `ASSET_REVISION` in the same file to `rustrelay-<commit>-p10-1`. Keep the `p10-1` schema
   tag when only the commit changes.
3. Change the `p10-1` schema tag in `ASSET_REVISION` only when the catalog schema or its
   `version` field changes. A new schema needs a new tag, because the launcher caches the
   asset check result by the pinned strings.
4. Set `OFFICIAL_REVISION` in `demo_viewer/src/scene/assets.ts` to the same commit.
5. Run `rdp-cli assets fetch`. The models go into a new `models/<commit-prefix>/`
   generation, and `catalog.json` is written last, so an interrupted fetch keeps the old set.
6. Run `cargo test -p demo_parser_assets`. The tests check the commit copies, the alias and
   building tables, the decor list, and the classified component names.
7. Run the viewer checks because the pinned revision changed.

### Metadata change

1. Download the three snapshots and note their SHA-256 digests:

   ```powershell
   Invoke-WebRequest https://api.carbonmod.gg/meta/rust/prefabs.json -OutFile prefabs.json
   (Get-FileHash prefabs.json -Algorithm SHA256).Hash.ToLower()
   ```

   Do this for `entities.json` and `items.json` as well.
2. Set `PREFABS_SHA256`, `ENTITIES_SHA256`, and `ITEMS_SHA256` in `crates/assets/src/pins.rs`.
3. Set `CATALOG_REVISION` in `crates/core/src/catalog.rs` to
   `carbon-<entities digest prefix>-<prefabs digest prefix>` (first 12 hex digits of each), and
   `ITEM_CATALOG_REVISION` to `carbon-items-<items digest prefix>` (first 8 hex digits).
4. Update the revision strings in this file.
5. Run `rdp-cli assets verify-metadata`. It checks the new digests and writes both files.
6. Raise `METADATA_LIMIT` or `ITEMS_LIMIT` in `crates/assets/src/pins.rs` when a snapshot grew
   past its cap.
7. Run `cargo test --workspace`. The embedded catalogs must load, and the asset tables must
   match the new snapshot.

Core is the only source of the catalog revision constants; the assets crate imports them. The
other pinned values live in `crates/assets/src/pins.rs` (`ASSET_COMMIT`, `ENTITIES_SHA256`,
`PREFABS_SHA256`, and `ITEMS_SHA256`) and in `demo_viewer/src/scene/assets.ts`
(`OFFICIAL_REVISION`).
