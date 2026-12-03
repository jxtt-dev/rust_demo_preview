//! Archive entry paths, defined once for the writer and the reader.

/// Manifest entry.
pub(crate) const MANIFEST: &str = "manifest.json";
/// Player catalog entry.
pub(crate) const PLAYERS: &str = "aux/players.json";
/// Terrain metadata entry.
pub(crate) const TERRAIN_METADATA: &str = "terrain/metadata.json";
/// Terrain height entry.
pub(crate) const TERRAIN_HEIGHTS: &str = "terrain/heights.bin";
/// Terrain surface entry.
pub(crate) const TERRAIN_SURFACE: &str = "terrain/surface.png";
/// Timeline shard prefix; the shard index follows in `{:06}` form.
pub(crate) const EVENTS: &str = "events";
/// Chat shard prefix; the shard index follows in `{:06}` form.
pub(crate) const CHAT: &str = "aux/chat";
/// Stat shard prefix; the shard index follows in `{:06}` form.
pub(crate) const STATS: &str = "aux/stats";
/// Activity shard prefix; the shard index follows in `{:06}` form.
pub(crate) const ACTIVITY: &str = "aux/activity";
/// Checkpoint shard prefix; the checkpoint and shard indexes follow in `{:06}`
/// form.
pub(crate) const CHECKPOINTS: &str = "checkpoints";
