//! Version-1 archive manifest and index types.

use serde::{Deserialize, Serialize};

use crate::contract::{F32, F64InF32Range, Req, SteamId, U64Str};

/// Archive format marker, always `rustreplay` in version 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ManifestFormat {
    /// Version-1 archive format marker.
    #[serde(rename = "rustreplay")]
    RustReplay,
}

/// Producer build and schema revisions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ProducerInfo {
    /// Producer version text.
    pub(crate) version: String,
    /// Replay schema revision text.
    pub(crate) schema_revision: String,
    /// Prefab catalog revision when known.
    pub(crate) prefab_catalog_revision: Req<String>,
    /// Item catalog revision when known.
    pub(crate) item_catalog_revision: Req<String>,
}

/// Clock provenance; the added delay is always zero.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct TimingInfo {
    /// Clock method, always recorded packet milliseconds.
    pub(crate) method: TimingMethod,
    /// Added delay, always zero.
    pub(crate) added_delay_ms: u64,
    /// Game delay claim, always unverified.
    pub(crate) game_delay: GameDelay,
}

/// Clock method marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum TimingMethod {
    /// Recorded packet milliseconds.
    #[serde(rename = "recorded-packet-ms")]
    RecordedPacketMs,
}

/// Game delay marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum GameDelay {
    /// Game delay is unverified.
    #[serde(rename = "unverified")]
    Unverified,
}

/// Coordinate basis declaration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct CoordinatesInfo {
    /// Coordinate space marker.
    pub(crate) space: CoordinateSpace,
    /// Unit marker.
    pub(crate) units: CoordinateUnits,
    /// Axis order marker.
    pub(crate) axes: CoordinateAxes,
    /// Handedness marker.
    pub(crate) handedness: Handedness,
    /// Rotation representation marker.
    pub(crate) rotation_representation: RotationRepresentation,
    /// Rotation unit marker.
    pub(crate) rotation_units: RotationUnits,
    /// Rotation order marker.
    pub(crate) rotation_order: RotationOrder,
}

/// Coordinate space marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CoordinateSpace {
    /// Unity native space.
    #[serde(rename = "unity-native")]
    UnityNative,
}

/// Unit marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CoordinateUnits {
    /// Metres.
    #[serde(rename = "metres")]
    Metres,
}

/// Axis order marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CoordinateAxes {
    /// X right, Y up, Z forward.
    #[serde(rename = "x-right-y-up-z-forward")]
    XRightYUpZForward,
}

/// Handedness marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Handedness {
    /// Left-handed basis.
    #[serde(rename = "left")]
    Left,
}

/// Rotation representation marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum RotationRepresentation {
    /// Native XYZ triple.
    #[serde(rename = "native-xyz")]
    NativeXyz,
}

/// Rotation unit marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum RotationUnits {
    /// Rotation units are unverified.
    #[serde(rename = "unverified")]
    Unverified,
}

/// Rotation order marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum RotationOrder {
    /// Rotation order is unverified.
    #[serde(rename = "unverified")]
    Unverified,
}

/// Demo header facts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct DemoInfo {
    /// Demo header version, always 3.
    pub(crate) version: u32,
    /// Recorder client ID when resolved.
    pub(crate) recorder_id: Req<SteamId>,
    /// Raw recorded-at text when known.
    pub(crate) recorded_at_raw: Req<String>,
    /// Decoded ISO date; only when the raw encoding is verified, and never
    /// without `recordedAtRaw`.
    pub(crate) recorded_at_iso: Req<String>,
}

/// Map header facts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct MapInfo {
    /// Map name when known.
    pub(crate) name: Req<String>,
    /// Map size in metres when known.
    pub(crate) size_metres: Req<u32>,
    /// Map seed when known.
    pub(crate) seed: Req<u32>,
    /// Checksum as `algorithm:hex` when known; the hex digits use lower case.
    pub(crate) checksum: Req<String>,
}

/// Archive entry facts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ArchiveEntry {
    /// Lower-case ASCII archive path.
    pub(crate) path: String,
    /// Uncompressed size in bytes. A JSONL entry counts every LF; the player
    /// catalog and the binary terrain entries have no trailing LF.
    pub(crate) bytes: u64,
    /// Record count; JSONL line count for JSONL entries, player count for
    /// `aux/players.json`, 1 for `terrain/metadata.json`, and 0 for a binary
    /// terrain entry.
    pub(crate) records: u64,
}

/// Timeline index entry with inclusive first/last record facts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct TimelineEntry {
    /// Lower-case ASCII archive path.
    pub(crate) path: String,
    /// Uncompressed size in bytes, including every LF.
    pub(crate) bytes: u64,
    /// Parsed record count.
    pub(crate) records: u64,
    /// Inclusive first record time in milliseconds.
    pub(crate) first_t_ms: u64,
    /// Inclusive last record time in milliseconds.
    pub(crate) last_t_ms: u64,
    /// Inclusive first record sequence.
    pub(crate) first_seq: u64,
    /// Inclusive last record sequence.
    pub(crate) last_seq: u64,
}

/// Checkpoint index entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Checkpoint {
    /// Checkpoint boundary in milliseconds, a multiple of 30,000.
    pub(crate) t_ms: u64,
    /// Last event sequence at or before `tMs`, or -1 before the first event.
    pub(crate) after_seq: i64,
    /// Visible entity count at `tMs`; equal to the sum of the shard records and
    /// at most 136,000.
    pub(crate) entities: u64,
    /// Checkpoint shard entries.
    pub(crate) entries: Vec<ArchiveEntry>,
}

/// Auxiliary log indexes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AuxIndex {
    /// Whole-demo player catalog entry.
    pub(crate) players: ArchiveEntry,
    /// Chat log chunk index.
    pub(crate) chat: Vec<TimelineEntry>,
    /// Stat log chunk index.
    pub(crate) stats: Vec<TimelineEntry>,
    /// Activity log chunk index; sequences are contiguous like the events.
    pub(crate) activity: Vec<TimelineEntry>,
}

/// Terrain entry index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TerrainIndex {
    /// Terrain metadata entry.
    pub(crate) metadata: ArchiveEntry,
    /// Terrain height entry.
    pub(crate) heights: ArchiveEntry,
    /// Terrain surface entry.
    pub(crate) surface: ArchiveEntry,
}

/// Terrain metadata facts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TerrainMetadata {
    /// Terrain metadata version, always 1.
    pub(crate) version: u32,
    /// Heightfield width in samples; 2 through 4,096.
    pub(crate) width: u32,
    /// Heightfield height in samples; 2 through 4,096.
    pub(crate) height: u32,
    /// Map origin in native metres.
    pub(crate) origin: [F64InF32Range; 3],
    /// Column basis vector in native metres.
    pub(crate) step_x: [F64InF32Range; 3],
    /// Row basis vector in native metres.
    pub(crate) step_z: [F64InF32Range; 3],
    /// Height encoding marker.
    pub(crate) height_encoding: HeightEncoding,
    /// Height order marker.
    pub(crate) height_order: GridOrder,
    /// Surface width in pixels; 1 through 8,192.
    pub(crate) surface_width: u32,
    /// Surface height in pixels; 1 through 8,192.
    pub(crate) surface_height: u32,
    /// Surface order marker.
    pub(crate) surface_order: GridOrder,
}

/// Height encoding marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum HeightEncoding {
    /// Little-endian float32 heights in metres.
    #[serde(rename = "float32-le-metres")]
    Float32LeMetres,
}

/// Grid order of heights and of the baked surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum GridOrder {
    /// Row along Z, column along X.
    #[serde(rename = "row-z-column-x")]
    RowZColumnX,
}

/// One required asset combination: prefab, grade, skin, and model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct RequiredAsset {
    /// Prefab ID.
    pub(crate) prefab_id: u32,
    /// Building grade when known.
    pub(crate) grade: Req<i32>,
    /// Skin ID when known.
    pub(crate) skin_id: Req<U64Str>,
    /// Model ID when known.
    pub(crate) model_id: Req<U64Str>,
}

/// Packet status marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PacketStatus {
    /// Fully supported packet.
    Supported,
    /// Partially supported packet.
    Partial,
    /// Unknown well-framed packet.
    Unknown,
}

/// Per-packet coverage facts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct PacketCoverage {
    /// Raw packet type.
    pub(crate) raw_type: u8,
    /// Framed packet count.
    pub(crate) count: u64,
    /// Coverage status.
    pub(crate) status: PacketStatus,
}

/// Closed set of coverage gap kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum CoverageGapKind {
    /// Health sentinel recorded as unknown.
    HealthSentinel,
    /// Base entity space is unverified.
    ParentLocalSpace,
    /// Metabolism mask rules are unverified.
    Metabolism,
    /// Tick without a bound recorder identity.
    TickParent,
    /// Explicit parent on a position sample.
    PositionWithParent,
    /// Ownership without reason or username.
    OwnershipMissing,
    /// The recorded Steam ID matched more than one live entity.
    RecorderBinding,
    /// A container UID has no unique player-role binding.
    InventoryBinding,
    /// A stale duplicate item UID was removed from an unsupplied role.
    InventoryConflict,
    /// A malformed record body was skipped.
    DecodeFailure,
}

/// Coverage gap times: the first and last occurrence of one gap kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct CoverageGap {
    /// Gap kind.
    pub(crate) kind: CoverageGapKind,
    /// First occurrence of the gap kind, in milliseconds.
    #[serde(rename = "fromMs")]
    pub(crate) from_ms: u64,
    /// Last occurrence of the gap kind, in milliseconds.
    #[serde(rename = "toMs")]
    pub(crate) to_ms: u64,
    /// Gap detail text.
    pub(crate) detail: String,
}

/// Decode coverage facts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Coverage {
    /// Per-packet counts, sorted by increasing `rawType` with no repeats.
    pub(crate) packets: Vec<PacketCoverage>,
    /// Unknown prefab IDs, each at most once.
    pub(crate) unknown_prefab_ids: Vec<u32>,
    /// Names of unsupported payload fields, skipped features, RPC methods, and
    /// required unverified features.
    pub(crate) unsupported_fields: Vec<String>,
    /// Decode gaps.
    pub(crate) gaps: Vec<CoverageGap>,
    /// Decode warnings.
    pub(crate) warnings: Vec<String>,
}

/// Static map decor placement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct DecorPlacement {
    /// Prefab ID.
    pub(crate) prefab_id: u32,
    /// Native metres position.
    pub(crate) position: [F32; 3],
    /// Euler rotation in degrees. The viewer applies YXZ order; the map format
    /// does not record an order, so the order is not verified.
    pub(crate) rotation: [F32; 3],
    /// Scale vector.
    pub(crate) scale: [F32; 3],
}

/// Version-1 archive manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Manifest {
    /// Archive format marker.
    pub(crate) format: ManifestFormat,
    /// Manifest version, always 1.
    pub(crate) version: u32,
    /// Producer build and schema revisions.
    pub(crate) producer: ProducerInfo,
    /// Input demo size in bytes; at most `MAX_INPUT_BYTES`.
    pub(crate) input_bytes: u64,
    /// Header duration in milliseconds; at most `MAX_DURATION_MS`.
    pub(crate) duration_ms: u64,
    /// Clock provenance.
    pub(crate) timing: TimingInfo,
    /// Coordinate basis.
    pub(crate) coordinates: CoordinatesInfo,
    /// Demo header facts.
    pub(crate) demo: DemoInfo,
    /// Map header facts.
    pub(crate) map: MapInfo,
    /// Main event timeline index; sequences are contiguous from zero.
    pub(crate) events: Vec<TimelineEntry>,
    /// Checkpoint index, one entry per 30,000 ms boundary.
    pub(crate) checkpoints: Vec<Checkpoint>,
    /// Auxiliary log indexes.
    pub(crate) aux: AuxIndex,
    /// Terrain index; `null` for an explicitly incomplete artifact, which then
    /// needs at least one coverage warning.
    pub(crate) terrain: Req<TerrainIndex>,
    /// Required asset combinations, each at most once.
    pub(crate) required_assets: Vec<RequiredAsset>,
    /// Decode coverage.
    pub(crate) coverage: Coverage,
    /// Static decor placements.
    pub(crate) decor: Vec<DecorPlacement>,
}

/// True when `checksum` is `algorithm:hex` with a lower-case algorithm of
/// `[a-z0-9-]` and at least one lower-case hexadecimal digit.
pub(crate) fn checksum_valid(checksum: &str) -> bool {
    let Some((algorithm, hex)) = checksum.split_once(':') else {
        return false;
    };
    !algorithm.is_empty()
        && algorithm
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !hex.is_empty()
        && hex
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}
