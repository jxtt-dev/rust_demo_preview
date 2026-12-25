//! Textures (`FGTX` version 1): compressed blocks that go to the graphics card
//! without a change.

use crate::bytes::{Section, array, u8_at, u16_at, u32_at, u64_at};
use crate::error::{GameFilesError, Result};
use crate::material::TextureUse;
use crate::store::{Entry, Guid, Kind, Store, hex};

const VERSION: u16 = 1;
const MIP_BYTES: usize = 24;
/// Bytes that hold the header and the mip table.
const HEAD_BYTES: u64 = 1024;
/// Magic of the texture files that the viewer loads.
const OUTPUT_MAGIC: [u8; 4] = *b"RDPT";
const OUTPUT_VERSION: u32 = 1;

/// Block formats, by the game's numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Format {
    Bc1 = 1,
    Bc4 = 4,
    Bc5 = 5,
    Bc7 = 7,
    Rgba8 = 8,
}

impl Format {
    fn from_id(id: u8) -> Option<Self> {
        Some(match id {
            1 => Self::Bc1,
            4 => Self::Bc4,
            5 => Self::Bc5,
            7 => Self::Bc7,
            8 => Self::Rgba8,
            _ => return None,
        })
    }

    /// Bytes of one image.
    fn bytes(self, width: u32, height: u32) -> u64 {
        let blocks = u64::from(width.div_ceil(4)) * u64::from(height.div_ceil(4));
        match self {
            Self::Bc1 | Self::Bc4 => blocks * 8,
            Self::Bc5 | Self::Bc7 => blocks * 16,
            Self::Rgba8 => u64::from(width) * u64::from(height) * 4,
        }
    }
}

struct Mip {
    width: u32,
    height: u32,
    offset: u64,
    size: u64,
}

/// A texture that exists in the game files.
pub(crate) struct Texture {
    entry: Entry,
    format: Format,
    swizzle: [u8; 4],
    /// Largest first.
    mips: Vec<Mip>,
}

impl Texture {
    /// Find a texture. `None` when the game has none with this GUID.
    pub(crate) fn find(store: &Store, guid: &Guid) -> Result<Option<Self>> {
        let Some(entry) = store.find_kind(guid, Kind::Texture)? else {
            return Ok(None);
        };
        let head = store.read_part(&entry, 0, HEAD_BYTES)?;
        if head.get(..4) != Some(b"FGTX".as_slice()) {
            return Err(GameFilesError::Damaged("a texture has another type"));
        }
        let version = u16_at(&head, 4).unwrap_or_default();
        if version != VERSION {
            return Err(GameFilesError::Unsupported {
                what: "texture",
                version,
            });
        }
        Self::fields(entry, &head)
            .map(Some)
            .ok_or(GameFilesError::Damaged("a texture header"))
    }

    fn fields(entry: Entry, head: &[u8]) -> Option<Self> {
        let format = Format::from_id(u8_at(head, 0x3c)?)?;
        let table = Section::read(head, 0x60, MIP_BYTES)?;
        let mut mips = Vec::new();
        for index in 0..table.count {
            let at = table.record(index, MIP_BYTES)?;
            let mip = Mip {
                width: u32_at(head, at)?,
                height: u32_at(head, at + 4)?,
                offset: u64_at(head, at + 8)?,
                size: u64_at(head, at + 16)?,
            };
            let fits = mip.offset.checked_add(mip.size)? <= entry.size;
            if !fits || mip.width == 0 || mip.size != format.bytes(mip.width, mip.height) {
                return None;
            }
            mips.push(mip);
        }
        mips.sort_by_key(|mip| std::cmp::Reverse(u64::from(mip.width) * u64::from(mip.height)));
        (!mips.is_empty()).then_some(Self {
            entry,
            format,
            swizzle: array(head, 0x3d)?,
            mips,
        })
    }

    /// How a material refers to this texture. `color` is false for vectors.
    ///
    /// The file does not say whether its values are sRGB, and Unity converts any
    /// texture that was imported so, also masks. The import settings of the older
    /// client show the rule: everything with one or two channels is linear, and with
    /// more channels all colours, 95 % of the masks, and 70 % of the other maps are
    /// sRGB.
    pub(crate) fn reference(&self, color: bool) -> TextureUse {
        let srgb = color && !matches!(self.format, Format::Bc4 | Format::Bc5);
        let mut id = hex(&self.entry.guid);
        id.push(if srgb { 's' } else { 'l' });
        let channels = ['r', 'g', 'b', 'a']
            .into_iter()
            .zip(self.swizzle)
            .map(|(own, source)| match source {
                1 => '0',
                2 => '1',
                3 => 'r',
                4 => 'g',
                5 => 'b',
                6 => 'a',
                _ => own,
            })
            .collect();
        TextureUse {
            id,
            channels,
            format: self.format as u8,
        }
    }

    /// The texture file for the viewer, without the mips above `limit` pixels.
    ///
    /// Layout, little endian: magic, version, format, sRGB flag, number of mips,
    /// three zero words, then width, height, offset, and size of each mip from the
    /// largest to the smallest, then the blocks.
    pub(crate) fn encode(&self, store: &Store, srgb: bool, limit: u32) -> Result<Vec<u8>> {
        const HEAD: usize = 32;
        const RECORD: usize = 16;
        let fits = |mip: &&Mip| mip.width.max(mip.height) <= limit;
        let mut mips: Vec<&Mip> = self.mips.iter().filter(fits).collect();
        if mips.is_empty() {
            mips.extend(self.mips.last());
        }
        // The game stores the wanted mips next to each other.
        let from = mips.iter().map(|mip| mip.offset).min().unwrap_or_default();
        let to = mips.iter().map(|mip| mip.offset + mip.size).max();
        let blocks = store.read_part(&self.entry, from, to.unwrap_or(from) - from)?;
        let start = HEAD + RECORD * mips.len();
        let word = |value: u64| u32::try_from(value).unwrap_or(u32::MAX).to_le_bytes();
        let mut out = Vec::with_capacity(start + blocks.len());
        out.extend(OUTPUT_MAGIC);
        out.extend(OUTPUT_VERSION.to_le_bytes());
        out.extend(u32::from(self.format as u8).to_le_bytes());
        out.extend(u32::from(srgb).to_le_bytes());
        out.extend(word(mips.len() as u64));
        out.resize(HEAD, 0);
        for mip in mips {
            out.extend(mip.width.to_le_bytes());
            out.extend(mip.height.to_le_bytes());
            out.extend(word(start as u64 + mip.offset - from));
            out.extend(word(mip.size));
        }
        out.extend(blocks);
        Ok(out)
    }
}

/// Parse the name that [`Texture::reference`] made: GUID and sRGB flag.
pub(crate) fn parse_id(id: &str) -> Option<(Guid, bool)> {
    if id.len() != 33 || !id.is_ascii() {
        return None;
    }
    let mut guid = [0; 16];
    for (index, byte) in guid.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&id[index * 2..index * 2 + 2], 16).ok()?;
    }
    match &id[32..] {
        "s" => Some((guid, true)),
        "l" => Some((guid, false)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_reject_other_text() {
        let id = format!("{}s", "0a".repeat(16));
        assert_eq!(parse_id(&id), Some(([10; 16], true)));
        assert_eq!(parse_id(&format!("{}x", "0a".repeat(16))), None);
        assert_eq!(parse_id("../../etc"), None);
        assert_eq!(parse_id(&format!("{}zzl", "0a".repeat(15))), None);
    }

    #[test]
    fn block_sizes_round_up() {
        assert_eq!(Format::Bc1.bytes(1, 1), 8);
        assert_eq!(Format::Bc7.bytes(8, 5), 64);
        assert_eq!(Format::Rgba8.bytes(3, 2), 24);
    }
}
