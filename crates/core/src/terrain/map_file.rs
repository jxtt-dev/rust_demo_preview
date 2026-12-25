//! `.map` body decode: layer bytes and prefab placements.
//!
//! The file layout is a fixed header, then chained LZ4 blocks that inflate to
//! one protobuf world message. See `docs/map-format.md` for the accepted subset.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::contract::F32;
use crate::limits::{
    MAX_MAP_BLOCK_BYTES, MAX_MAP_BYTES, MAX_MAP_DECODED_BYTES, MAX_MAP_PREFAB_ENTRIES,
    MAX_WORLD_SIZE,
};
use crate::wire::{WireError, WireReader, WireType};

/// Current map version.
pub(crate) const MAP_VERSION: u32 = 10;
/// Older map version that is still common for training and arena maps. Its
/// header has no creation time; the body is the same.
pub(crate) const MAP_VERSION_NO_TIME: u32 = 9;

/// Known world layer names, in the order `docs/map-format.md` lists them.
const LAYERS: [&str; 6] = ["height", "water", "topology", "alpha", "splat", "biome"];

/// Fixed file header: `u32` version plus the `i64` creation time in
/// milliseconds since the Unix epoch.
pub(super) const FILE_HEADER_LEN: usize = 12;
/// Bytes of the fixed file header that hold the version.
const FILE_VERSION_LEN: usize = 4;
/// Maximum byte length of a layer name or a prefab category name.
const MAX_NAME_BYTES: usize = 128;

/// Block flag bit set when the block is LZ4-compressed and has a compressed length field.
pub(super) const BLOCK_LZ4_FLAG: u32 = 1;
/// Block flag bits this reader accepts. Bit 1 has no recorded meaning; a block
/// without bit 0 is read as stored bytes of the declared length.
pub(super) const BLOCK_KNOWN_FLAGS: u32 = 3;
/// Wire work budget for one compressed body, bounding the block loop on hostile input.
const BODY_WORK_BUDGET: u32 = 100_000;
/// Wire work budget for one decoded world message.
const WORLD_WORK_BUDGET: u32 = 50_000_000;

/// Map failures, grouped by cause.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum MapError {
    /// The map source is missing, refused, or not a regular file.
    #[error("{0}")]
    Source(&'static str),
    /// A measured size or count is above its fixed limit.
    #[error("{what} is {value}; the limit is {limit}")]
    Limit {
        /// Measured item, for example `map file size`.
        what: &'static str,
        /// Measured value.
        value: u64,
        /// Fixed limit for the item.
        limit: u64,
    },
    /// The bytes do not follow the map layout this reader accepts.
    #[error("malformed map data: {0}")]
    Format(&'static str),
    /// The map format version is not the supported version.
    #[error("unsupported map version {found}; expected {expected}")]
    Version {
        /// Version read from the file.
        found: u32,
        /// Version this reader supports.
        expected: u32,
    },
    /// The world size is zero or above the supported maximum.
    #[error("world size {size} is outside 1..={max}")]
    WorldSize {
        /// World size read from the map.
        size: u32,
        /// Largest accepted world size.
        max: u32,
    },
    /// An LZ4 block cannot be decompressed.
    #[error("invalid LZ4 map block: {0}")]
    Lz4(String),
    /// The decoded map cannot produce terrain.
    #[error("map cannot produce terrain: {0}")]
    Terrain(&'static str),
    /// A known layer is not a valid grid for its kind.
    #[error("map layer {layer}: {reason}")]
    Layer {
        /// Layer name.
        layer: &'static str,
        /// Why the layer is rejected.
        reason: &'static str,
    },
    /// The map world size does not match the demo level size.
    #[error("map world size {map} does not match demo level size {demo}")]
    SizeMismatch {
        /// World size declared by the map.
        map: u32,
        /// Level size declared by the demo header.
        demo: u32,
    },
    /// The recording cannot be read for an approximate terrain.
    #[error("cannot rebuild terrain from the recording: {0}")]
    Recording(String),
    /// Underlying wire failure.
    #[error("cannot decode map")]
    Wire(#[from] WireError),
    /// Underlying IO failure.
    #[error("i/o error")]
    Io(#[from] Arc<std::io::Error>),
}

impl From<std::io::Error> for MapError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(Arc::new(error))
    }
}

/// Attach the failing path to an I/O error.
pub(super) fn io(path: &Path, error: &std::io::Error) -> MapError {
    MapError::Io(Arc::new(std::io::Error::new(
        error.kind(),
        format!("{}: {error}", path.display()),
    )))
}

/// One static map prefab placement in native metres and euler degrees.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrefabPlacement {
    /// Prefab identifier.
    pub(crate) prefab_id: u32,
    /// Native metres position.
    pub(crate) position: [F32; 3],
    /// Euler-degrees rotation.
    pub(crate) rotation: [F32; 3],
    /// Scale vector.
    pub(crate) scale: [F32; 3],
}

/// Raw layer bytes keyed by the known world layer names.
#[derive(Debug, Clone, Default)]
pub(crate) struct Layers {
    inner: FxHashMap<&'static str, Vec<u8>>,
}

impl Layers {
    /// Insert a layer, or return `false` when the name is already present.
    pub(crate) fn insert(&mut self, name: &'static str, data: Vec<u8>) -> bool {
        if self.inner.contains_key(name) {
            return false;
        }
        self.inner.insert(name, data);
        true
    }

    /// Borrow one layer's raw bytes.
    pub(crate) fn get(&self, name: &str) -> Option<&[u8]> {
        self.inner.get(name).map(Vec::as_slice)
    }

    /// Take one layer's raw bytes, so the caller can free them early.
    pub(crate) fn take(&mut self, name: &str) -> Option<Vec<u8>> {
        self.inner.remove(name)
    }
}

/// Decoded world size, layers, and placements.
#[derive(Debug, Clone)]
pub(crate) struct MapData {
    /// World size in metres.
    pub(crate) size: u32,
    /// Raw layer bytes by name.
    pub(crate) layers: Layers,
    /// Prefab placements.
    pub(crate) placements: Vec<PrefabPlacement>,
}

/// Map a decoded layer name to the known name, or `None` for other layer names.
fn known_layer(name: &str) -> Option<&'static str> {
    LAYERS.iter().copied().find(|known| *known == name)
}

fn decompress_body(data: &[u8]) -> Result<Vec<u8>, MapError> {
    let mut out: Vec<u8> = Vec::new();
    let mut stream = WireReader::new(data).with_max_work(BODY_WORK_BUDGET);
    while stream.remaining() > 0 {
        let flags = stream.read_uint32()?;
        let original = stream.read_uint32()?;
        if flags & !BLOCK_KNOWN_FLAGS != 0 {
            return Err(MapError::Format("unknown LZ4 block flags"));
        }
        let compressed = if flags & BLOCK_LZ4_FLAG == BLOCK_LZ4_FLAG {
            stream.read_uint32()?
        } else {
            original
        };
        if original == 0 || compressed == 0 {
            return Err(MapError::Format("empty LZ4 block"));
        }
        let block_limit = |what: &'static str, size: u32| {
            let value = u64::from(size);
            if value > MAX_MAP_BLOCK_BYTES as u64 {
                return Err(MapError::Limit {
                    what,
                    value,
                    limit: MAX_MAP_BLOCK_BYTES as u64,
                });
            }
            usize::try_from(size).map_err(|_| MapError::Format("LZ4 block length is out of range"))
        };
        let original_len = block_limit("LZ4 block size", original)?;
        let compressed_len = block_limit("LZ4 block size", compressed)?;
        let decoded_total = out.len().saturating_add(original_len);
        if decoded_total > MAX_MAP_DECODED_BYTES {
            return Err(MapError::Limit {
                what: "decompressed map size",
                value: decoded_total as u64,
                limit: MAX_MAP_DECODED_BYTES as u64,
            });
        }
        let block = stream.read_raw(compressed_len)?;
        let decoded = if flags & BLOCK_LZ4_FLAG == BLOCK_LZ4_FLAG {
            let uncompressed_size =
                i32::try_from(original).expect("LZ4 block size is capped below i32::MAX");
            lz4::block::decompress(&block, Some(uncompressed_size))
                .map_err(|error| MapError::Lz4(error.to_string()))?
        } else {
            block
        };
        if decoded.len() != original_len {
            return Err(MapError::Lz4(
                "decompressed length does not match the block header".to_owned(),
            ));
        }
        out.extend_from_slice(&decoded);
    }
    Ok(out)
}

/// File offset of the first block for a map version.
pub(super) fn body_offset(version: u32) -> Result<usize, MapError> {
    match version {
        MAP_VERSION => Ok(FILE_HEADER_LEN),
        MAP_VERSION_NO_TIME => Ok(FILE_VERSION_LEN),
        found => Err(MapError::Version {
            found,
            expected: MAP_VERSION,
        }),
    }
}

/// Read and inflate the block stream after the fixed file header.
fn read_map_body(path: &Path) -> Result<Vec<u8>, MapError> {
    let mut source = File::open(path).map_err(|error| io(path, &error))?;
    let metadata = source.metadata().map_err(|error| io(path, &error))?;
    if !metadata.is_file() {
        return Err(MapError::Source("map input must be a regular file"));
    }
    let size = metadata.len();
    if size <= FILE_HEADER_LEN as u64 {
        return Err(MapError::Format("map file is shorter than its header"));
    }
    if size > MAX_MAP_BYTES {
        return Err(MapError::Limit {
            what: "map file size",
            value: size,
            limit: MAX_MAP_BYTES,
        });
    }
    let mut header = [0_u8; FILE_HEADER_LEN];
    source
        .read_exact(&mut header)
        .map_err(|error| io(path, &error))?;
    let version_bytes = header
        .get(..FILE_VERSION_LEN)
        .and_then(<[u8]>::first_chunk)
        .expect("file header holds the version");
    let body_start = body_offset(u32::from_le_bytes(*version_bytes))?;
    let mut rest = header[body_start..].to_vec();
    source
        .take(MAX_MAP_BYTES + 1)
        .read_to_end(&mut rest)
        .map_err(|error| io(path, &error))?;
    let total = (rest.len() as u64).saturating_add(body_start as u64);
    if total > MAX_MAP_BYTES {
        return Err(MapError::Limit {
            what: "map file size",
            value: total,
            limit: MAX_MAP_BYTES,
        });
    }
    if total != size {
        return Err(MapError::Format("map file is truncated"));
    }
    decompress_body(&rest)
}

fn read_layer(world: &mut WireReader<'_>, layers: &mut Layers) -> Result<(), MapError> {
    let mut child = world.submessage(false).map_err(MapError::from)?;
    let mut name: Option<&str> = None;
    let mut content: Option<Vec<u8>> = None;
    let mut borrowed: Option<&[u8]> = None;
    let mut data_seen = false;
    while let Some(field) = child.read_key().map_err(MapError::from)? {
        if field == (1, WireType::LengthDelimited) && name.is_none() {
            let text = child.read_str_ref().map_err(MapError::from)?;
            if text.len() > MAX_NAME_BYTES {
                return Err(MapError::Limit {
                    what: "map layer name length",
                    value: text.len() as u64,
                    limit: MAX_NAME_BYTES as u64,
                });
            }
            name = Some(text);
        } else if field == (2, WireType::LengthDelimited) && !data_seen {
            data_seen = true;
            match name {
                Some(layer) if known_layer(layer).is_some() => {
                    content = Some(child.read_bytes().map_err(MapError::from)?);
                }
                Some(_) => {
                    let length = child.read_uint32().map_err(MapError::from)?;
                    let length = usize::try_from(length).expect("a u32 length fits in usize");
                    child.read_slice(length).map_err(MapError::from)?;
                }
                None => {
                    let length = child.read_uint32().map_err(MapError::from)?;
                    let length = usize::try_from(length).expect("a u32 length fits in usize");
                    borrowed = Some(child.read_slice(length).map_err(MapError::from)?);
                }
            }
        } else if field.0 == 1 || field.0 == 2 {
            return Err(MapError::Format("duplicate or mistyped map layer field"));
        } else {
            child.skip(field.1).map_err(MapError::from)?;
        }
    }
    let Some(layer_name) = name else {
        return Err(MapError::Format("map layer needs a name and data"));
    };
    let Some(known) = known_layer(layer_name) else {
        return Ok(());
    };
    // An unknown layer is never copied. A known layer that wrote data before
    // its name is copied only now.
    let data = match (content, borrowed) {
        (Some(data), _) => data,
        (None, Some(data)) => data.to_vec(),
        (None, None) => return Err(MapError::Format("map layer needs a name and data")),
    };
    if !layers.insert(known, data) {
        return Err(MapError::Format("duplicate map layer"));
    }
    Ok(())
}

/// Read one vector. The game leaves out a zero axis, so a missing axis is zero.
fn prefab_float3(entry: &mut WireReader<'_>) -> Result<[F32; 3], MapError> {
    let mut child = entry.submessage(false).map_err(MapError::from)?;
    let mut values = [F32::ZERO; 3];
    let mut seen = [false; 3];
    while let Some(field) = child.read_key().map_err(MapError::from)? {
        if field.1 != WireType::Fixed32 {
            return Err(MapError::Format("invalid prefab vector"));
        }
        let index = match field.0 {
            1 => 0,
            2 => 1,
            3 => 2,
            _ => return Err(MapError::Format("invalid prefab vector")),
        };
        if std::mem::replace(&mut seen[index], true) {
            return Err(MapError::Format("invalid prefab vector"));
        }
        let value = child.read_float32().map_err(MapError::from)?;
        values[index] = F32::new(value).expect("read_float32 rejects non-finite values");
    }
    Ok(values)
}

pub(super) fn read_placement(world: &mut WireReader<'_>) -> Result<PrefabPlacement, MapError> {
    let mut entry = world.submessage(false).map_err(MapError::from)?;
    let mut has_category = false;
    let mut prefab_id: Option<u32> = None;
    let mut position: Option<[F32; 3]> = None;
    let mut rotation = [F32::ZERO; 3];
    let mut seen_rotation = false;
    let mut scale: Option<[F32; 3]> = None;
    while let Some(field) = entry.read_key().map_err(MapError::from)? {
        if field == (1, WireType::LengthDelimited) && !has_category {
            let text = entry.read_str_ref().map_err(MapError::from)?;
            if text.len() > MAX_NAME_BYTES {
                return Err(MapError::Limit {
                    what: "prefab category length",
                    value: text.len() as u64,
                    limit: MAX_NAME_BYTES as u64,
                });
            }
            has_category = true;
        } else if field == (2, WireType::Varint) && prefab_id.is_none() {
            prefab_id = Some(entry.read_uint32().map_err(MapError::from)?);
        } else if field == (3, WireType::LengthDelimited) && position.is_none() {
            position = Some(prefab_float3(&mut entry)?);
        } else if field == (4, WireType::LengthDelimited) && !seen_rotation {
            rotation = prefab_float3(&mut entry)?;
            seen_rotation = true;
        } else if field == (5, WireType::LengthDelimited) && scale.is_none() {
            scale = Some(prefab_float3(&mut entry)?);
        } else if field.0 >= 1 && field.0 <= 5 {
            return Err(MapError::Format("duplicate or mistyped prefab field"));
        } else {
            entry.skip(field.1).map_err(MapError::from)?;
        }
    }
    match (has_category, prefab_id, position, scale) {
        (true, Some(prefab_id), Some(position), Some(scale)) => Ok(PrefabPlacement {
            prefab_id,
            position,
            rotation,
            scale,
        }),
        _ => Err(MapError::Format(
            "prefab entry needs a category, id, position, and scale",
        )),
    }
}

/// Decode world size, terrain layers, and prefab placements in one pass.
pub(crate) fn decode_map(path: &Path) -> Result<MapData, MapError> {
    let body = read_map_body(path)?;
    let mut world = WireReader::new(&body).with_max_work(WORLD_WORK_BUDGET);
    let mut size: Option<u32> = None;
    let mut layers = Layers::default();
    let mut placements: Vec<PrefabPlacement> = Vec::new();
    loop {
        let key = world.read_key()?;
        let Some((field, wire)) = key else { break };
        if (field, wire) == (1, WireType::Varint) {
            if size.is_some() {
                return Err(MapError::Format("duplicate world size field"));
            }
            size = Some(world.read_uint32()?);
        } else if (field, wire) == (2, WireType::LengthDelimited) {
            read_layer(&mut world, &mut layers)?;
        } else if (field, wire) == (3, WireType::LengthDelimited) {
            if placements.len() >= MAX_MAP_PREFAB_ENTRIES {
                return Err(MapError::Limit {
                    what: "prefab entry count",
                    value: (placements.len() + 1) as u64,
                    limit: MAX_MAP_PREFAB_ENTRIES as u64,
                });
            }
            placements.push(read_placement(&mut world)?);
        } else if field == 1 || field == 2 || field == 3 {
            return Err(MapError::Format("mistyped map field"));
        } else {
            world.skip(wire)?;
        }
    }
    let Some(size) = size else {
        return Err(MapError::Format("world size field is missing"));
    };
    if size == 0 || size > MAX_WORLD_SIZE {
        return Err(MapError::WorldSize {
            size,
            max: MAX_WORLD_SIZE,
        });
    }
    if layers.get("height").is_none() {
        return Err(MapError::Terrain("height layer is missing"));
    }
    Ok(MapData {
        size,
        layers,
        placements,
    })
}

#[cfg(test)]
mod tests;
