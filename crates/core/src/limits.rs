//! Shared resource bounds for demos, maps, records, and archives.
//!
//! Each bound states what it bounds. A bound that rejects input names the
//! rejection, and a bound from a spec names the section. A bound chosen by the
//! code states that choice and gives its measured maximum and headroom when a
//! measurement exists.
//! The archive bounds are listed again in `docs/replay-format.md` ("Limits").
//! Modules keep their own buffer capacities. The assets crate reads
//! [`MAX_MAP_BYTES`] from here for its download cap.

/// Largest accepted input demo size in bytes.
///
/// Bounds one recorded session (2.5 GB). Rejects larger `.dem` inputs and an
/// `inputBytes` value that claims more.
/// The largest demo in `demos/` measures 383,868,645 bytes, so this bound keeps
/// about 6.5 times headroom over the measured input.
pub const MAX_INPUT_BYTES: u64 = 2_500_000_000;

/// Largest accepted replay duration in milliseconds, inclusive.
///
/// Bounds one recording (45 minutes). Rejects larger header durations and
/// out-of-range event times. Source: code choice, not measured.
pub const MAX_DURATION_MS: u64 = 2_700_000;

/// Largest integer exactly representable in an `f64` (`2^53 - 1`).
///
/// Rejects larger sequence, record, and sub-event ordinals, which JSON cannot
/// round-trip. Source: IEEE 754 binary64 integer precision, not a code choice.
pub(crate) const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// Largest accepted size of one JSON or JSONL record, excluding LF.
///
/// Bounds one compact event, checkpoint, or log record (16 MiB). Rejects a
/// longer line. Source: `docs/replay-format.md` ("Limits"); code choice, not measured.
pub(crate) const MAX_RECORD_BYTES: usize = 16 * 1024 * 1024;

/// Largest accepted decoded size of one archive entry.
///
/// Bounds any decoded entry (64 MiB). Rejects larger entry bytes during
/// archive reads. Source: `docs/replay-format.md` ("Limits"); code choice, not
/// measured.
pub const MAX_ENTRY_BYTES: usize = 64 * 1024 * 1024;

/// Largest accepted terrain surface side in pixels.
///
/// Bounds the terrain surface dimensions (8192 px; the code accepts this side to
/// bound allocation). Rejects a larger baked color surface. Source: code
/// choice, not measured.
pub(crate) const MAX_TERRAIN_SURFACE: u32 = 8192;

/// Largest accepted compact size of `manifest.json`.
///
/// Bounds the manifest document (4 MiB). Rejects a larger manifest. Source:
/// `docs/replay-format.md` ("Limits"); code choice, not measured.
pub(crate) const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;

/// Largest accepted compressed replay file size.
///
/// Bounds the compressed `.rustreplay` file (16 GiB). Rejects a larger file
/// before parsing. Source: `docs/replay-format.md` ("Limits"); code choice, not
/// measured.
pub(crate) const MAX_ARCHIVE_BYTES: u64 = 16 * 1024 * 1024 * 1024;

/// Largest accepted sum of decoded entry bytes.
///
/// Bounds the sum of all decoded entries (64 GiB). Rejects an archive whose
/// entries total more decoded bytes. Source: `docs/replay-format.md` ("Limits");
/// code choice, not measured.
pub(crate) const MAX_TOTAL_ENTRY_BYTES: u64 = 64 * 1024 * 1024 * 1024;

/// Largest accepted archive entry count, including the manifest.
///
/// Bounds the archive entries (16,384). Rejects an archive with more entries.
/// Source: `docs/replay-format.md` ("Limits"); code choice, not measured.
pub(crate) const MAX_ENTRIES: usize = 16_384;

/// Largest accepted members of one JSON object or array.
///
/// Bounds the members of any object or array (100,000). Rejects larger objects,
/// arrays, and JSONL record counts. Source: `docs/replay-format.md` ("Limits"); code
/// choice, not measured.
pub(crate) const MAX_COLLECTION: usize = 100_000;

/// Largest accepted UTF-8 byte length of one text value.
///
/// Bounds a `text` value (65,536 UTF-8 bytes). Rejects longer chat, name, and
/// other text strings. Source: `docs/replay-format.md` ("Limits"); code choice, not
/// measured.
pub(crate) const MAX_STRING_BYTES: usize = 65_536;

/// Largest accepted JSON container nesting depth.
///
/// Bounds JSON container depth (32 levels; the root container is depth 1).
/// Rejects deeper JSON values without recursive parsing. Source:
/// `docs/replay-format.md` ("Limits"); code choice, not measured.
pub(crate) const MAX_DEPTH: usize = 32;

/// Target decoded size of one timeline chunk.
///
/// Chunk invariant: close a chunk before its decoded size exceeds 8 MiB. Splits
/// event and checkpoint indexes at this size. Source: `docs/replay-format.md`
/// ("Index rules"); code choice, not measured.
pub(crate) const CHUNK_TARGET_BYTES: usize = 8 * 1024 * 1024;

/// Largest accepted time span of one timeline chunk in milliseconds.
///
/// Chunk invariant: a chunk spans at most 5,000 ms. Rejects an index entry that
/// spans more time. Source: `docs/replay-format.md` ("Index rules"); code choice, not
/// measured.
pub(crate) const CHUNK_SPAN_MS: u64 = 5_000;

/// Interval between periodic checkpoints in milliseconds.
///
/// Checkpoints sit on 30,000 ms multiples. Places periodic checkpoint
/// boundaries on this grid. Source: `docs/replay-format.md` ("Index rules"); code choice,
/// not measured.
pub(crate) const CHECKPOINT_INTERVAL_MS: u64 = 30_000;

/// Largest accepted protobuf header payload in bytes.
///
/// Bounds the demo container header payload after the `MAGIC` prefix and the
/// `uint32` header length (1 MiB). Rejects a larger header payload before
/// parsing. Source: code choice, not measured.
pub(crate) const MAX_HEADER_BYTES: usize = 1024 * 1024;

/// Largest accepted packet `size` field value in bytes.
///
/// Bounds one zero-delimited record: the packet `size` counts the type byte and
/// the body (64 MiB). Rejects a larger packet before parsing. Source: code
/// choice, not measured.
pub(crate) const MAX_PACKET_BYTES: usize = 64 * 1024 * 1024;

/// Largest accepted record count in one `.dem` container.
///
/// Bounds the records of one demo. The measured peak across the test demos is
/// about 4.6 million records, so this bound keeps more than eight times
/// headroom over measured input. Rejects the next record in the scan and in the
/// stream reader.
pub(crate) const MAX_RECORDS: usize = 40_000_000;

/// Largest submessage nesting depth for one wire reader.
///
/// Bounds nested protobuf submessages (64). Distinct from [`MAX_DEPTH`], which
/// bounds JSON containers. Rejects a packet that nests deeper. Source: code
/// choice, not measured.
pub(crate) const MAX_SUBMESSAGE_DEPTH: usize = 64;

/// Largest accepted entry path length in bytes.
///
/// Bounds an archive entry path (128 bytes). Rejects a longer path. Source:
/// `docs/replay-format.md` ("Limits"); code choice, not measured.
pub(crate) const MAX_ENTRY_PATH_BYTES: usize = 128;

/// Buffer capacity for the canonical `network:generation` ASCII entity key.
///
/// The longest key is 37 bytes (20-digit network, colon, 16-digit generation);
/// this capacity leaves spare room. Sizes the fixed buffers for key ordering
/// and display. Source: derived from the two decimal bounds, not measured.
pub(crate) const ENTITY_KEY_ASCII_BYTES: usize = 42;

/// Largest accepted `.map` file size in bytes.
///
/// Bounds the `.map` file (256 MiB). Rejects a larger download and a larger
/// input file. Source: code choice, not measured.
pub const MAX_MAP_BYTES: u64 = 256 * 1024 * 1024;

/// Largest accepted decompressed `.map` body in bytes.
///
/// Bounds the `.map` body after decompression (512 MiB). Rejects a body that
/// decompresses past this size. Source: code choice, not measured.
pub(crate) const MAX_MAP_DECODED_BYTES: usize = 512 * 1024 * 1024;

/// Largest accepted bytes of one `.map` LZ4 block.
///
/// Bounds one LZ4 block (64 MiB). Rejects a larger compressed or decompressed
/// map block. Source: code choice, not measured.
pub(crate) const MAX_MAP_BLOCK_BYTES: usize = 64 * 1024 * 1024;

/// Largest accepted prefab placements in one `.map`.
///
/// Bounds the `.map` prefab section (200,000 placements). Rejects a map with
/// more placements. Source: code choice, not measured.
pub(crate) const MAX_MAP_PREFAB_ENTRIES: usize = 200_000;

/// Largest accepted source grid side in a `.map` height or water layer.
///
/// Bounds the square source grid side (8193). Rejects a non-square layer grid
/// or a larger side. Source: code choice, not measured.
pub(crate) const MAX_SOURCE_RES: usize = 8193;

/// Largest accepted side of a `.map` color or topology layer grid.
///
/// Source: `docs/map-format.md` ("Layer data": alpha, topology, splat, and biome
/// side range).
/// Effect: rejects a source layer, and a resampled surface, wider than this.
pub(crate) const MAX_LAYER_SIDE: usize = 8192;

/// Largest accepted `.map` world size in metres.
///
/// Source: `docs/map-format.md` ("World message": world size field range).
/// Effect: rejects a world size field outside `1..=MAX_WORLD_SIZE`.
pub(crate) const MAX_WORLD_SIZE: u32 = 100_000;

/// Baked color surface side cap.
///
/// Caps the baked surface side at 2048 px, below [`MAX_TERRAIN_SURFACE`].
/// Source: code choice, not measured.
pub(crate) const MAX_BAKE_SIDE: usize = 2048;

/// Height mesh side cap.
///
/// Caps the heightfield mesh side at 1025 points for surface baking. Source:
/// code choice, not measured.
pub(crate) const MAX_MESH_RES: usize = 1025;

/// Largest accepted decoded size of the player catalog (`aux/players.json`).
///
/// Bounds the catalog document (64 MiB). Rejects a larger catalog in the
/// writer, the reader, and the viewer. Source: `docs/replay-format.md` ("Limits");
/// code choice, not measured.
pub(crate) const MAX_PLAYER_CATALOG_BYTES: usize = 64 * 1024 * 1024;

/// Largest accepted heightfield side in terrain metadata.
///
/// Bounds the heightfield width and height (2 through 4,096 samples). Rejects a
/// larger heightfield. Source: `docs/replay-format.md` ("Limits"); code choice, not
/// measured.
pub(crate) const MAX_TERRAIN_HEIGHT_SIDE: u32 = 4096;

/// Largest accepted console string in bytes.
///
/// Bounds one console print record (1 MiB). Rejects a larger console payload
/// before decoding. Source: code choice, not measured.
pub(crate) const MAX_CONSOLE_BYTES: usize = 1024 * 1024;

/// Largest retained unsupported field names per decode run.
///
/// Caps the coverage field list at 128 names. Further names are counted only.
/// Source: code choice, not measured.
pub(crate) const MAX_DIAGNOSTIC_FIELDS: usize = 128;

/// Largest retained distinct unknown prefab IDs per decode run.
///
/// Caps the coverage prefab list at 4096 IDs. Further IDs are counted only.
/// Source: code choice, not measured.
pub(crate) const MAX_UNKNOWN_PREFABS: usize = 4096;

/// Largest live entities held at once.
///
/// Bounds the live entity table (300,000). Rejects a spawn that would exceed
/// this many live entities. The measured peak across 21 demos is 132,742 live
/// entities, so this bound keeps about 2.2 times headroom. Source: code choice,
/// measured on those demos.
pub(crate) const MAX_ACTIVE_ENTITIES: usize = 300_000;

/// Largest distinct network identities ever seen in one stream.
///
/// Bounds the network identity table (2,000,000). Rejects a new network ID past
/// this many identities. Every entity that appears during the recording adds
/// one, so the count grows with the recording length and with every shot and
/// drop. The measured maximum on the same demos is 149,024 identities in 32
/// minutes. One identity needs about 20 bytes, so the full table stays near
/// 70 MB. Source: code choice, measured on those demos.
pub(crate) const MAX_NETWORK_IDENTITIES: usize = 2_000_000;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{ComponentMap, EntityKey, Event, NetworkComponent, Req, SpawnEvent};
    use crate::state::World;

    /// Peak counts of a large 32 minute raid
    /// recording that the former limit of 141,000 identities rejected.
    const MEASURED_LIVE: u64 = 132_742;
    const MEASURED_IDENTITIES: u64 = 149_024;

    fn spawn(world: &mut World, seq: u64) {
        let event = Event::Spawn(SpawnEvent {
            t_ms: 0,
            seq,
            source: None,
            entity: EntityKey::new(seq + 1, 0).expect("key"),
            components: ComponentMap {
                network: Some(NetworkComponent {
                    prefab_id: Req(Some(1)),
                    group: Req(Some(0)),
                }),
                ..ComponentMap::default()
            },
        });
        world
            .apply(&event, MAX_DURATION_MS)
            .unwrap_or_else(|error| panic!("spawn {seq}: {error}"));
    }

    #[test]
    fn world_holds_the_largest_measured_recording() {
        assert!(MEASURED_LIVE < MAX_ACTIVE_ENTITIES as u64);
        let mut world = World::new();
        for seq in 0..MEASURED_IDENTITIES {
            spawn(&mut world, seq);
        }
        assert_eq!(world.generations().len() as u64, MEASURED_IDENTITIES);
    }
}
