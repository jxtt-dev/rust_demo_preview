//! The asset store: one index file (`FPAK`) and the shard files it points into.
//!
//! Files are opened for reading only and read with positioned reads, so many
//! threads can use one store. The index is not kept in memory: its entries are
//! sorted by GUID, and a lookup is a binary search that the system's file cache
//! serves.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use crate::bytes::{array, i64_at, index_at, u16_at, u32_at, u64_at};
use crate::error::{GameFilesError, Result};

/// Identity of one asset.
pub(crate) type Guid = [u8; 16];

const INDEX_FILE: &str = "client.fpack";
const INDEX_VERSION: u16 = 6;
const HEADER_BYTES: usize = 0x90;
const ENTRY_BYTES: usize = 120;
/// Entries read at once by a scan of the whole index.
const SCAN_ENTRIES: usize = 8192;
/// Entries from one guide to the next. Must divide [`SCAN_ENTRIES`].
const GUIDE_STEP: usize = 32;
/// Most entries accepted. A client has about 350,000.
const MAX_ENTRIES: usize = 4_000_000;
/// Largest asset that is read. The largest prefab has 40 MB.
const MAX_ASSET_BYTES: u64 = 256 * 1024 * 1024;
/// Longest accepted text of one scan step.
const MAX_SCAN_TEXT: usize = 64 * 1024 * 1024;
/// Shard number of an asset that has a file of its own.
const OWN_FILE: u32 = u32::MAX;

/// The kinds of asset that this reader uses, with their folder in the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Prefab,
    Data,
    Mesh,
    Texture,
    Material,
    LodChain,
}

impl Kind {
    fn from_id(id: u32) -> Option<Self> {
        // The high half holds flags.
        Some(match id & 0xffff {
            1 => Self::Prefab,
            3 => Self::Data,
            13 => Self::Mesh,
            14 => Self::Texture,
            15 => Self::Material,
            26 => Self::LodChain,
            _ => return None,
        })
    }

    fn folder(self) -> &'static str {
        match self {
            Self::Prefab => "prefab",
            Self::Data => "data",
            Self::Mesh => "render-mesh",
            Self::Texture => "gpu-texture",
            Self::Material => "render-material",
            Self::LodChain => "lod-chain",
        }
    }
}

/// One asset in the index.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Entry {
    pub(crate) guid: Guid,
    /// Number of the asset among those with the same GUID.
    number: i64,
    /// SHA-256 of the asset.
    key: [u8; 32],
    offset: u64,
    pub(crate) size: u64,
    /// `None` for a kind that this reader does not use.
    pub(crate) kind: Option<Kind>,
    shard: u32,
}

impl Entry {
    fn parse(record: &[u8]) -> Option<Self> {
        Some(Self {
            guid: array(record, 0)?,
            number: i64_at(record, 16)?,
            key: array(record, 24)?,
            offset: u64_at(record, 88)?,
            size: u64_at(record, 96)?,
            kind: Kind::from_id(u32_at(record, 104)?),
            shard: u32_at(record, 112)?,
        })
    }
}

/// Everything one pass over the index collects.
pub(crate) struct Scan {
    /// Every prefab with its path in the game's own spelling.
    pub(crate) prefabs: Vec<(String, Entry)>,
    /// Every chain of detail levels by its number.
    pub(crate) chains: HashMap<i64, Entry>,
}

/// An open asset store.
pub(crate) struct Store {
    content: PathBuf,
    index_path: PathBuf,
    index: File,
    entries: usize,
    /// The place in the index order of every [`GUIDE_STEP`]th entry.
    guides: Vec<Place>,
    entries_at: u64,
    text_offsets_at: u64,
    text_at: u64,
    shards: Mutex<HashMap<(Kind, u32), Arc<File>>>,
    stamp: String,
}

/// Fill `buffer` from `offset` without moving a shared file position.
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt as _;
        let mut done = 0;
        while done < buffer.len() {
            let read = file.seek_read(&mut buffer[done..], offset + done as u64)?;
            if read == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            done += read;
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt as _;
        file.read_exact_at(buffer, offset)
    }
}

/// Place of a GUID in the order of the index.
type Place = (Option<u64>, Option<u64>);

/// Place of an entry, which starts with its GUID.
fn order(record: &[u8]) -> Place {
    (u64_at(record, 0), u64_at(record, 8))
}

/// Lowercase hexadecimal digits.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(text, "{byte:02x}").expect("writing to a String cannot fail");
    }
    text
}

/// Text that changes when the game replaces its index: length and write time.
fn stamp_of(file: &File) -> std::io::Result<String> {
    let data = file.metadata()?;
    let written = data
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_millis());
    Ok(format!("{:x}-{written:x}", data.len()))
}

impl Store {
    /// Open the store below `content`, the game's `data/content` folder.
    pub(crate) fn open(content: &Path) -> Result<Self> {
        let index_path = content.join(INDEX_FILE);
        let index = File::open(&index_path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                GameFilesError::NoStore(content.to_path_buf())
            } else {
                GameFilesError::io(&index_path, error)
            }
        })?;
        let failed = |error| GameFilesError::io(&index_path, error);
        let length = index.metadata().map_err(failed)?.len();
        let mut head = [0_u8; HEADER_BYTES];
        if length < HEADER_BYTES as u64 {
            return Err(GameFilesError::Damaged("the asset index is too short"));
        }
        read_at(&index, &mut head, 0).map_err(failed)?;
        if head[..4] != *b"FPAK" {
            return Err(GameFilesError::Damaged("the asset index has another type"));
        }
        let version = u16_at(&head, 4).unwrap_or_default();
        if version != INDEX_VERSION {
            return Err(GameFilesError::Unsupported {
                what: "asset index",
                version,
            });
        }
        let stamp = stamp_of(&index).map_err(failed)?;
        let field = |at| u64_at(&head, at).unwrap_or_default();
        let (entries_at, count) = (field(0x20), field(0x28));
        let entries = usize::try_from(count).unwrap_or(usize::MAX);
        if entries > MAX_ENTRIES {
            return Err(GameFilesError::TooLarge("the asset index"));
        }
        let end = entries_at.checked_add(count * ENTRY_BYTES as u64);
        if field(0x10) != length || end != Some(field(0x30)) || field(0x30) > length {
            return Err(GameFilesError::Damaged(
                "the asset index has another layout",
            ));
        }
        Ok(Self {
            content: content.join("store"),
            entries,
            entries_at,
            text_offsets_at: field(0x40),
            text_at: field(0x50),
            index,
            guides: Vec::new(),
            shards: Mutex::new(HashMap::new()),
            stamp,
            index_path,
        })
    }

    /// Text that names this state of the game files.
    pub(crate) fn stamp(&self) -> &str {
        &self.stamp
    }

    /// True while the index on disk is the one that was opened.
    pub(crate) fn is_current(&self) -> bool {
        File::open(&self.index_path)
            .and_then(|file| stamp_of(&file))
            .is_ok_and(|stamp| stamp == self.stamp)
    }

    fn read_index(&self, offset: u64, length: usize) -> Result<Vec<u8>> {
        let mut data = vec![0; length];
        read_at(&self.index, &mut data, offset)
            .map_err(|error| GameFilesError::io(&self.index_path, error))?;
        Ok(data)
    }

    fn entry_offset(&self, index: usize) -> u64 {
        self.entries_at + (index * ENTRY_BYTES) as u64
    }

    /// Every entry with this GUID.
    pub(crate) fn find(&self, guid: &Guid) -> Result<Vec<Entry>> {
        /// Most entries that can share a GUID, one per sub-asset.
        const MAX_SHARED: usize = 100_000;
        const STEP: usize = 32;
        let wanted = order(guid);
        // The guides leave a short run of entries, which one read covers.
        let guide = self.guides.partition_point(|guide| *guide < wanted);
        let start = guide.saturating_sub(1) * GUIDE_STEP;
        let run = GUIDE_STEP.min(self.entries.saturating_sub(start));
        let data = self.read_index(self.entry_offset(start), run * ENTRY_BYTES)?;
        let records = data.as_chunks::<ENTRY_BYTES>().0;
        let mut low = start + records.partition_point(|record| order(record) < wanted);
        let mut found = Vec::new();
        while low < self.entries && found.len() < MAX_SHARED {
            let count = STEP.min(self.entries - low);
            let data = self.read_index(self.entry_offset(low), count * ENTRY_BYTES)?;
            for record in data.as_chunks::<ENTRY_BYTES>().0 {
                let Some(entry) = Entry::parse(record).filter(|entry| entry.guid == *guid) else {
                    return Ok(found);
                };
                found.push(entry);
            }
            low += count;
        }
        Ok(found)
    }

    /// The entry of one kind with this GUID.
    pub(crate) fn find_kind(&self, guid: &Guid, kind: Kind) -> Result<Option<Entry>> {
        Ok(self
            .find(guid)?
            .into_iter()
            .find(|entry| entry.kind == Some(kind)))
    }

    /// Read the whole index once.
    ///
    /// This also collects the guides, without which [`Self::find`] finds nothing.
    pub(crate) fn scan(&mut self) -> Result<Scan> {
        const DAMAGED: GameFilesError = GameFilesError::Damaged("a path in the asset index");
        let mut scan = Scan {
            prefabs: Vec::new(),
            chains: HashMap::new(),
        };
        let mut guides = Vec::with_capacity(self.entries.div_ceil(GUIDE_STEP));
        let mut at = 0;
        while at < self.entries {
            let count = SCAN_ENTRIES.min(self.entries - at);
            let records = self.read_index(self.entry_offset(at), count * ENTRY_BYTES)?;
            let offsets =
                self.read_index(self.text_offsets_at + (at * 4) as u64, (count + 1) * 4)?;
            let first = index_at(&offsets, 0).ok_or(DAMAGED)?;
            let last = index_at(&offsets, count * 4).ok_or(DAMAGED)?;
            let length = last.checked_sub(first).ok_or(DAMAGED)?;
            if length > MAX_SCAN_TEXT {
                return Err(GameFilesError::TooLarge("a path in the asset index"));
            }
            let text = self.read_index(self.text_at + first as u64, length)?;
            let own = records.as_chunks::<ENTRY_BYTES>().0;
            guides.extend(own.iter().step_by(GUIDE_STEP).map(|record| order(record)));
            for (index, record) in own.iter().enumerate() {
                let Some(entry) = Entry::parse(record) else {
                    continue;
                };
                match entry.kind {
                    Some(Kind::LodChain) => drop(scan.chains.insert(entry.number, entry)),
                    Some(Kind::Prefab) => {
                        let from = index_at(&offsets, index * 4).ok_or(DAMAGED)?;
                        let to = index_at(&offsets, index * 4 + 4).ok_or(DAMAGED)?;
                        let path = from
                            .checked_sub(first)
                            .zip(to.checked_sub(first))
                            .and_then(|(from, to)| text.get(from..to))
                            .ok_or(DAMAGED)?;
                        scan.prefabs
                            .push((String::from_utf8_lossy(path).into_owned(), entry));
                    }
                    _ => {}
                }
            }
            at += count;
        }
        self.guides = guides;
        Ok(scan)
    }

    fn shard(&self, kind: Kind, shard: u32) -> Result<Arc<File>> {
        let mut shards = self.shards.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(file) = shards.get(&(kind, shard)) {
            return Ok(Arc::clone(file));
        }
        let path = self
            .content
            .join(kind.folder())
            .join(format!("{shard:04}.fblk"));
        let file = Arc::new(File::open(&path).map_err(|error| GameFilesError::io(&path, error))?);
        shards.insert((kind, shard), Arc::clone(&file));
        Ok(file)
    }

    /// Up to `length` bytes of an asset, from `offset`.
    pub(crate) fn read_part(&self, entry: &Entry, offset: u64, length: u64) -> Result<Vec<u8>> {
        let kind = entry.kind.ok_or(GameFilesError::Missing)?;
        let length = length.min(entry.size.saturating_sub(offset));
        if length > MAX_ASSET_BYTES {
            return Err(GameFilesError::TooLarge("a game asset"));
        }
        let mut data = vec![0; usize::try_from(length).unwrap_or_default()];
        let (file, start) = if entry.shard == OWN_FILE {
            let name = hex(&entry.key);
            let path = self.content.join("blobs").join(&name[..2]).join(&name);
            let file = File::open(&path).map_err(|error| GameFilesError::io(&path, error))?;
            (Arc::new(file), 0)
        } else {
            (self.shard(kind, entry.shard)?, entry.offset)
        };
        let from = start
            .checked_add(offset)
            .ok_or(GameFilesError::Damaged("an asset offset"))?;
        read_at(&file, &mut data, from)
            .map_err(|error| GameFilesError::io(&self.content.join(kind.folder()), error))?;
        Ok(data)
    }

    /// The whole asset.
    pub(crate) fn read(&self, entry: &Entry) -> Result<Vec<u8>> {
        self.read_part(entry, 0, u64::MAX)
    }
}
