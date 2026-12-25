//! Map identity: the checksum that ties a `.map` file to a demo header.
//!
//! The demo header carries a checksum that the game computes over the placed
//! objects of the map. Reading it back from a map file proves that the file is
//! the map of the demo, whatever the file is called and wherever it came from.
//!
//! The objects sit at the end of the file, after about 170 MiB of layer data.
//! The reader walks the block table and decompresses only the blocks that hold
//! a field key or an object, so one map costs a few milliseconds.

use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;

use crate::limits::{
    MAX_MAP_BLOCK_BYTES, MAX_MAP_BYTES, MAX_MAP_DECODED_BYTES, MAX_MAP_PREFAB_ENTRIES,
    MAX_WORLD_SIZE,
};
use crate::md5::Md5;
use crate::wire::{WireReader, WireType, encode_varint};

use super::map_file::{
    BLOCK_KNOWN_FLAGS, BLOCK_LZ4_FLAG, FILE_HEADER_LEN, MapError, PrefabPlacement, body_offset, io,
    read_placement,
};

/// Largest block header: a flag varint and two length varints.
const BLOCK_HEADER_MAX: usize = 15;
/// Largest accepted block count.
const MAX_BLOCKS: usize = 25_000;
/// Largest accepted top-level field count next to the prefab placements.
const MAX_OTHER_FIELDS: usize = 100_000;
/// Largest accepted encoded prefab placement.
const MAX_PLACEMENT_BYTES: u64 = 4096;

/// Facts that identify a `.map` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapIdentity {
    /// World size in metres.
    pub world_size: u32,
    /// Checksum over the placed objects as lower-case hex, in the form that
    /// the demo header uses.
    pub checksum: String,
    /// Placed object count. A map without objects has a checksum that proves
    /// nothing.
    pub placements: usize,
}

impl MapIdentity {
    /// True when the checksum equals the header checksum and covers at least
    /// one object.
    #[must_use]
    pub fn matches_checksum(&self, header_checksum: &str) -> bool {
        self.placements > 0 && self.checksum.eq_ignore_ascii_case(header_checksum.trim())
    }
}

/// One stored block of the map body.
#[derive(Debug, Clone, Copy)]
struct Block {
    /// Position of the first decoded byte in the decoded body.
    start: u64,
    /// Decoded length.
    len: u32,
    /// File offset of the stored bytes.
    offset: u64,
    /// Stored length.
    stored: u32,
    /// True when the stored bytes are LZ4-compressed.
    compressed: bool,
}

/// Read cursor over the decoded body that decompresses blocks on demand.
struct BodyReader<'a> {
    file: File,
    path: &'a Path,
    blocks: Vec<Block>,
    len: u64,
    pos: u64,
    /// Index and decoded bytes of the block that was read last.
    current: Option<(usize, Vec<u8>)>,
}

/// Read one LEB128 `u32` from `bytes` at `pos`.
fn header_varint(bytes: &[u8], pos: &mut usize) -> Result<u32, MapError> {
    let mut value = 0_u64;
    for shift in (0..35).step_by(7) {
        let byte = *bytes
            .get(*pos)
            .ok_or(MapError::Format("truncated LZ4 block header"))?;
        *pos += 1;
        value |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return u32::try_from(value)
                .map_err(|_| MapError::Format("LZ4 block length is out of range"));
        }
    }
    Err(MapError::Format("LZ4 block length is out of range"))
}

impl<'a> BodyReader<'a> {
    fn open(path: &'a Path) -> Result<Self, MapError> {
        let mut file = File::open(path).map_err(|error| io(path, &error))?;
        let metadata = file.metadata().map_err(|error| io(path, &error))?;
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
        let mut version = [0_u8; 4];
        file.read_exact(&mut version)
            .map_err(|error| io(path, &error))?;
        let body_start = body_offset(u32::from_le_bytes(version))?;
        let (blocks, len) = read_block_table(&mut file, path, body_start as u64, size)?;
        Ok(Self {
            file,
            path,
            blocks,
            len,
            pos: 0,
            current: None,
        })
    }

    /// Load the block that holds the cursor and return the unread part of it.
    fn window(&mut self) -> Result<&[u8], MapError> {
        let pos = self.pos;
        let held = self.current.as_ref().is_some_and(|(index, _)| {
            let block = self.blocks[*index];
            pos >= block.start && pos < block.start + u64::from(block.len)
        });
        if !held {
            let index = self
                .blocks
                .partition_point(|block| block.start + u64::from(block.len) <= pos);
            let block = *self
                .blocks
                .get(index)
                .ok_or(MapError::Format("map data ends inside a field"))?;
            let bytes = self.load(block)?;
            self.current = Some((index, bytes));
        }
        let (index, bytes) = self.current.as_ref().expect("a block was loaded above");
        let skip = usize::try_from(pos - self.blocks[*index].start)
            .expect("an offset inside a block fits in usize");
        Ok(&bytes[skip..])
    }

    fn load(&mut self, block: Block) -> Result<Vec<u8>, MapError> {
        let mut stored = vec![0_u8; usize::try_from(block.stored).expect("u32 fits in usize")];
        self.file
            .seek(SeekFrom::Start(block.offset))
            .and_then(|_| self.file.read_exact(&mut stored))
            .map_err(|error| io(self.path, &error))?;
        if !block.compressed {
            return Ok(stored);
        }
        let expected = i32::try_from(block.len).expect("LZ4 block size is capped below i32::MAX");
        let decoded = lz4::block::decompress(&stored, Some(expected))
            .map_err(|error| MapError::Lz4(error.to_string()))?;
        if decoded.len() as u64 != u64::from(block.len) {
            return Err(MapError::Lz4(
                "decompressed length does not match the block header".to_owned(),
            ));
        }
        Ok(decoded)
    }

    fn read_varint(&mut self) -> Result<u64, MapError> {
        let mut value = 0_u64;
        for shift in (0..64).step_by(7) {
            let byte = self.window()?[0];
            self.pos += 1;
            value |= u64::from(byte & 127) << shift;
            if byte < 128 {
                return Ok(value);
            }
        }
        Err(MapError::Format("map varint is out of range"))
    }

    fn skip(&mut self, count: u64) -> Result<(), MapError> {
        self.pos = self
            .pos
            .checked_add(count)
            .filter(|end| *end <= self.len)
            .ok_or(MapError::Format("map field is longer than the map"))?;
        Ok(())
    }

    /// Append `count` bytes to `out`.
    fn read_into(&mut self, count: u64, out: &mut Vec<u8>) -> Result<(), MapError> {
        let mut left = usize::try_from(count).expect("the caller caps the count");
        while left > 0 {
            let window = self.window()?;
            let take = window.len().min(left);
            out.extend_from_slice(&window[..take]);
            self.pos += take as u64;
            left -= take;
        }
        Ok(())
    }
}

/// Walk the block headers without reading the block data.
fn read_block_table(
    file: &mut File,
    path: &Path,
    body_start: u64,
    size: u64,
) -> Result<(Vec<Block>, u64), MapError> {
    let mut blocks = Vec::new();
    let mut offset = body_start;
    let mut start = 0_u64;
    while offset < size {
        if blocks.len() >= MAX_BLOCKS {
            return Err(MapError::Format("too many LZ4 blocks"));
        }
        let mut header = [0_u8; BLOCK_HEADER_MAX];
        let available = usize::try_from((size - offset).min(BLOCK_HEADER_MAX as u64))
            .expect("the header length is small");
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.read_exact(&mut header[..available]))
            .map_err(|error| io(path, &error))?;
        let header = &header[..available];
        let mut used = 0;
        let flags = header_varint(header, &mut used)?;
        if flags & !BLOCK_KNOWN_FLAGS != 0 {
            return Err(MapError::Format("unknown LZ4 block flags"));
        }
        let len = header_varint(header, &mut used)?;
        let compressed = flags & BLOCK_LZ4_FLAG == BLOCK_LZ4_FLAG;
        let stored = if compressed {
            header_varint(header, &mut used)?
        } else {
            len
        };
        if len == 0 || stored == 0 {
            return Err(MapError::Format("empty LZ4 block"));
        }
        if len.max(stored) as usize > MAX_MAP_BLOCK_BYTES {
            return Err(MapError::Limit {
                what: "LZ4 block size",
                value: u64::from(len.max(stored)),
                limit: MAX_MAP_BLOCK_BYTES as u64,
            });
        }
        let data = offset + used as u64;
        offset = data + u64::from(stored);
        if offset > size {
            return Err(MapError::Format("map file is truncated"));
        }
        blocks.push(Block {
            start,
            len,
            offset: data,
            stored,
            compressed,
        });
        start += u64::from(len);
        if start > MAX_MAP_DECODED_BYTES as u64 {
            return Err(MapError::Limit {
                what: "decompressed map size",
                value: start,
                limit: MAX_MAP_DECODED_BYTES as u64,
            });
        }
    }
    Ok((blocks, start))
}

/// Add one placement to the checksum.
///
/// The game adds the whole prefab ID, then the three high bytes of every
/// position, rotation, and scale component, so tiny float differences in the
/// low byte do not change the checksum.
fn add_placement(digest: &mut Md5, placement: &PrefabPlacement) {
    let mut bytes = [0_u8; 4 + 9 * 3];
    let (id, rest) = bytes.split_at_mut(4);
    id.copy_from_slice(&placement.prefab_id.to_le_bytes());
    let values = placement
        .position
        .iter()
        .chain(&placement.rotation)
        .chain(&placement.scale);
    for (out, value) in rest.as_chunks_mut::<3>().0.iter_mut().zip(values) {
        let [_, low, mid, high] = value.to_le_bytes();
        *out = [low, mid, high];
    }
    digest.update(&bytes);
}

/// Read the identity of one `.map` file without decoding its layers.
///
/// # Errors
///
/// Returns [`MapError`] when the file cannot be read or is not a map that
/// `prepare` accepts.
pub fn read_map_identity(path: &Path) -> Result<MapIdentity, MapError> {
    let mut body = BodyReader::open(path)?;
    let mut world_size = None;
    let mut placements = 0_usize;
    let mut others = 0_usize;
    let mut digest = Md5::new();
    let mut message = Vec::new();
    while body.pos < body.len {
        let key = body.read_varint()?;
        let wire = u8::try_from(key & 7).expect("three bits fit in u8");
        match (key >> 3, WireType::try_from(wire)) {
            (0, _) | (_, Err(_)) => return Err(MapError::Format("invalid map field key")),
            (1, Ok(WireType::Varint)) => {
                world_size = u32::try_from(body.read_varint()?).ok();
            }
            (3, Ok(WireType::LengthDelimited)) => {
                let length = body.read_varint()?;
                if length > MAX_PLACEMENT_BYTES {
                    return Err(MapError::Limit {
                        what: "prefab entry size",
                        value: length,
                        limit: MAX_PLACEMENT_BYTES,
                    });
                }
                if placements >= MAX_MAP_PREFAB_ENTRIES {
                    return Err(MapError::Limit {
                        what: "prefab entry count",
                        value: placements as u64 + 1,
                        limit: MAX_MAP_PREFAB_ENTRIES as u64,
                    });
                }
                message.clear();
                message.extend(encode_varint(length));
                body.read_into(length, &mut message)?;
                add_placement(
                    &mut digest,
                    &read_placement(&mut WireReader::new(&message))?,
                );
                placements += 1;
            }
            (_, Ok(wire)) => {
                others += 1;
                if others > MAX_OTHER_FIELDS {
                    return Err(MapError::Format("too many map fields"));
                }
                match wire {
                    WireType::Varint => {
                        body.read_varint()?;
                    }
                    WireType::Fixed64 => body.skip(8)?,
                    WireType::Fixed32 => body.skip(4)?,
                    WireType::LengthDelimited => {
                        let length = body.read_varint()?;
                        body.skip(length)?;
                    }
                }
            }
        }
    }
    let Some(world_size) = world_size else {
        return Err(MapError::Format("world size field is missing"));
    };
    if world_size == 0 || world_size > MAX_WORLD_SIZE {
        return Err(MapError::WorldSize {
            size: world_size,
            max: MAX_WORLD_SIZE,
        });
    }
    Ok(MapIdentity {
        world_size,
        checksum: digest.finish_hex(),
        placements,
    })
}

#[cfg(test)]
mod tests;
