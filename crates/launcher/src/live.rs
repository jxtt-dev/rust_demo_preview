//! Demos that the viewer plays without an export.
//!
//! [`LiveSessions`] owns the decoded demos behind the `/api` requests of the
//! viewer server. A session belongs to the viewer tab that opened it: the tab
//! keeps one update stream open, and the session ends shortly after that
//! stream does. A demo can hold more than a gigabyte, so few stay open. A pack
//! file needs no decode: the viewer reads its blocks through the session.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use demo_parser_assets::map::{
    MapFetchError, MapSettings, Recording, ResolvedMap, rebuild_terrain, resolve,
};
use demo_parser_core::demo::Header;
use demo_parser_core::limits::MAX_ENTRY_BYTES;
use demo_parser_core::replay::{LiveReplay, LiveTerrain, PackFile, is_pack};
use demo_parser_core::terrain::{MapError, PreparedMap, prepare};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
};

use crate::keep::MapKeeper;
use crate::state::find_demo;

/// Demos that can be open at the same time.
const MAX_SESSIONS: usize = 2;

/// Pack files that can be open at the same time. They need little memory, but
/// each one keeps connections open.
const MAX_PACKS: usize = 8;

/// Update streams of one demo. A stream holds a server connection all the time,
/// so this keeps most connections free for files.
const MAX_STREAMS: usize = 8;

/// Time that a session outlives its last update stream.
const GRACE: Duration = Duration::from_secs(5);

/// Bytes of a session id. An id cannot be guessed, so another local program
/// cannot read a session that it did not open.
const ID_BYTES: usize = 16;

/// Reason that a demo did not open.
#[derive(Debug, thiserror::Error)]
pub(crate) enum LiveError {
    #[error("Demo not found: {0}. Check the demo folder in the launcher.")]
    NotFound(String),
    #[error("Too many demos are open. Close another viewer tab first.")]
    TooMany,
    #[error("Cannot open the demo: {0}.")]
    Demo(String),
}

/// A pack file that the viewer reads in ranges.
pub(crate) struct PackSource {
    file: Mutex<File>,
    pub(crate) bytes: u64,
}

impl PackSource {
    /// Bytes from `from` up to `to`. `None` when they lie outside the file, are
    /// more than one block can hold, or cannot be read.
    pub(crate) fn read(&self, from: u64, to: u64) -> Option<Vec<u8>> {
        let length = usize::try_from(to.checked_sub(from)?).ok()?;
        if to > self.bytes || length > MAX_ENTRY_BYTES {
            return None;
        }
        let mut bytes = vec![0; length];
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        file.seek(SeekFrom::Start(from)).ok()?;
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    }
}

/// What a session gives to the viewer.
#[derive(Clone)]
pub(crate) enum Content {
    Demo(Arc<LiveReplay>),
    Pack(Arc<PackSource>),
}

/// One open demo.
struct Session {
    id: String,
    content: Content,
    /// Update streams that are connected.
    streams: usize,
    /// Start of the time without a stream.
    idle_since: Instant,
}

impl Session {
    fn new(id: String, content: Content) -> Self {
        Self {
            id,
            content,
            streams: 0,
            idle_since: Instant::now(),
        }
    }
}

/// Close idle sessions of one kind until fewer than `limit` are open.
///
/// A session without a stream makes way, because its tab has closed or has
/// opened another demo.
fn make_room(
    open: &mut Open,
    limit: usize,
    counts: impl Fn(&Content) -> bool,
) -> Result<(), LiveError> {
    loop {
        let same = || {
            open.sessions
                .iter()
                .enumerate()
                .filter(|(_, session)| counts(&session.content))
        };
        if same().count() < limit {
            return Ok(());
        }
        let oldest = same()
            .filter(|(_, session)| session.streams == 0)
            .min_by_key(|(_, session)| session.idle_since)
            .map(|(index, _)| index)
            .ok_or(LiveError::TooMany)?;
        drop(open.sessions.swap_remove(oldest));
    }
}

#[derive(Default)]
struct Open {
    sessions: Vec<Session>,
    /// Slots of demos that are being received or opened.
    reserved: usize,
}

/// Folders of the launcher that a new session reads.
#[derive(Clone)]
struct Folders {
    demo_dir: PathBuf,
    /// Folder of the converted demos.
    pack_dir: Option<PathBuf>,
    maps: MapSettings,
}

impl Folders {
    /// A session may also download the map, as an export does.
    fn new(demo_dir: PathBuf, maps: MapSettings) -> Self {
        let maps = MapSettings {
            allow_download: true,
            ..maps
        };
        Self {
            demo_dir,
            pack_dir: None,
            maps,
        }
    }

    /// File with this name in one of the folders.
    ///
    /// Only names that a folder listing holds can match, so a name cannot point
    /// to another folder.
    fn find(&self, name: &str) -> Option<PathBuf> {
        let wanted = [Some(&self.demo_dir), self.pack_dir.as_ref()];
        wanted
            .into_iter()
            .flatten()
            .find_map(|folder| find_demo(folder, name))
    }
}

/// Every open demo, and the folders that new ones come from.
pub(crate) struct LiveSessions {
    folders: Mutex<Folders>,
    open: Mutex<Open>,
    keeper: Arc<MapKeeper>,
}

/// Room for one demo. Dropping it without [`Slot::start`] frees the room.
pub(crate) struct Slot {
    owner: Arc<LiveSessions>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.owner.open().reserved -= 1;
    }
}

/// Connected update stream of one session.
pub(crate) struct Stream {
    owner: Arc<LiveSessions>,
    id: String,
    pub(crate) content: Content,
}

impl Drop for Stream {
    fn drop(&mut self) {
        let mut open = self.owner.open();
        if let Some(session) = open.sessions.iter_mut().find(|item| item.id == self.id) {
            session.streams -= 1;
            session.idle_since = Instant::now();
        }
        drop(open);
        self.owner.expire_later();
    }
}

impl LiveSessions {
    pub(crate) fn new(demo_dir: PathBuf, maps: MapSettings) -> Self {
        Self {
            folders: Mutex::new(Folders::new(demo_dir, maps)),
            open: Mutex::default(),
            keeper: Arc::default(),
        }
    }

    fn folders(&self) -> MutexGuard<'_, Folders> {
        self.folders.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Folder of the demos that open by name.
    pub(crate) fn demo_dir(&self) -> PathBuf {
        self.folders().demo_dir.clone()
    }

    /// Follow the folders of the launcher.
    pub(crate) fn set_folders(&self, demo_dir: &Path, maps: MapSettings) {
        let mut folders = self.folders();
        let pack_dir = folders.pack_dir.take();
        *folders = Folders {
            pack_dir,
            ..Folders::new(demo_dir.to_path_buf(), maps)
        };
    }

    /// Also open the pack files of this folder.
    pub(crate) fn set_pack_dir(&self, pack_dir: &Path) {
        self.folders().pack_dir = Some(pack_dir.to_path_buf());
    }

    /// Result of the last map copy, or empty text.
    pub(crate) fn copy_note(&self) -> String {
        self.keeper.note()
    }

    /// End the running map copies.
    pub(crate) fn stop_copies(&self) {
        self.keeper.stop();
    }

    fn open(&self) -> MutexGuard<'_, Open> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Open a demo or a pack file of the launcher's folders by its file name.
    pub(crate) fn open_named(self: &Arc<Self>, name: &str) -> Result<String, LiveError> {
        let path = self
            .folders()
            .find(name)
            .ok_or_else(|| LiveError::NotFound(name.to_owned()))?;
        if !is_pack(&path) {
            return self.reserve()?.open_file(&path);
        }
        let failed = |error: &dyn std::fmt::Display| LiveError::Demo(error.to_string());
        let pack = PackFile::open(&path).map_err(|error| failed(&error))?;
        if pack.is_playable() {
            let file = File::open(&path).map_err(|error| failed(&error))?;
            return self.add_pack(PackSource {
                file: Mutex::new(file),
                bytes: pack.bytes(),
            });
        }
        // The recorded demo inside plays like the .dem file.
        let slot = self.reserve()?;
        let demo = pack.read_demo().map_err(|error| failed(&error))?;
        slot.open_bytes(demo)
    }

    fn add_pack(self: &Arc<Self>, pack: PackSource) -> Result<String, LiveError> {
        let id = random_id().ok_or_else(|| LiveError::Demo("no random numbers".to_owned()))?;
        let mut open = self.open();
        make_room(&mut open, MAX_PACKS, |content| {
            matches!(content, Content::Pack(_))
        })?;
        open.sessions
            .push(Session::new(id.clone(), Content::Pack(Arc::new(pack))));
        drop(open);
        self.expire_later();
        Ok(id)
    }

    /// Take the room for one more demo.
    pub(crate) fn reserve(self: &Arc<Self>) -> Result<Slot, LiveError> {
        let mut open = self.open();
        let room = MAX_SESSIONS.saturating_sub(open.reserved);
        make_room(&mut open, room, |content| {
            matches!(content, Content::Demo(_))
        })?;
        open.reserved += 1;
        Ok(Slot {
            owner: Arc::clone(self),
        })
    }

    /// Session with this id.
    pub(crate) fn find(&self, id: &str) -> Option<Content> {
        let open = self.open();
        let session = open.sessions.iter().find(|session| session.id == id)?;
        Some(session.content.clone())
    }

    /// Connect an update stream, which keeps the session open.
    pub(crate) fn connect(self: &Arc<Self>, id: &str) -> Option<Stream> {
        let mut open = self.open();
        let session = open.sessions.iter_mut().find(|session| session.id == id)?;
        if session.streams >= MAX_STREAMS {
            return None;
        }
        session.streams += 1;
        Some(Stream {
            owner: Arc::clone(self),
            id: id.to_owned(),
            content: session.content.clone(),
        })
    }

    /// Close every session.
    pub(crate) fn clear(&self) {
        let sessions = std::mem::take(&mut self.open().sessions);
        drop(sessions);
    }

    /// Close idle sessions once their grace time is over.
    fn expire_later(self: &Arc<Self>) {
        let sessions: Weak<Self> = Arc::downgrade(self);
        // Without the thread, the next demo still replaces the idle session.
        let _ = std::thread::Builder::new()
            .name("session expiry".to_owned())
            .spawn(move || {
                std::thread::sleep(GRACE);
                if let Some(sessions) = sessions.upgrade() {
                    sessions.expire(GRACE);
                }
            });
    }

    fn expire(&self, grace: Duration) {
        let mut open = self.open();
        let (keep, gone) = std::mem::take(&mut open.sessions)
            .into_iter()
            .partition(|session| session.streams > 0 || session.idle_since.elapsed() < grace);
        open.sessions = keep;
        drop(open);
        // Freeing a demo takes a while, so it happens outside the lock.
        drop::<Vec<Session>>(gone);
    }
}

impl Slot {
    /// Open a `.dem` file.
    fn open_file(self, path: &Path) -> Result<String, LiveError> {
        let maps = self.owner.folders().maps.for_demo(path);
        let keeper = Arc::clone(&self.owner.keeper);
        let file = path.to_path_buf();
        let replay = LiveReplay::open(path, move |header, demo| {
            load_terrain(header, Recording::Memory(demo, Some(&file)), &maps, &keeper)
        });
        self.add(replay)
    }

    /// Open demo bytes that the browser sent.
    pub(crate) fn open_bytes(self, bytes: Vec<u8>) -> Result<String, LiveError> {
        let maps = self.owner.folders().maps.clone();
        let keeper = Arc::clone(&self.owner.keeper);
        let replay = LiveReplay::start(bytes, move |header, demo| {
            load_terrain(header, Recording::Memory(demo, None), &maps, &keeper)
        });
        self.add(replay)
    }

    fn add(self, replay: Result<LiveReplay, impl std::fmt::Display>) -> Result<String, LiveError> {
        let replay = replay.map_err(|error| LiveError::Demo(error.to_string()))?;
        let id = random_id().ok_or_else(|| LiveError::Demo("no random numbers".to_owned()))?;
        self.owner
            .open()
            .sessions
            .push(Session::new(id.clone(), Content::Demo(Arc::new(replay))));
        self.owner.expire_later();
        Ok(id)
    }
}

/// Terrain for one demo from its map, or approximate terrain from recordings.
///
/// This is the only place where a live session looks for a map. When both ways
/// fail, the result is a message, and the demo plays without terrain.
fn load_terrain(
    header: &Header,
    recording: Recording<'_>,
    maps: &MapSettings,
    keeper: &Arc<MapKeeper>,
) -> LiveTerrain {
    let exact: Result<(PreparedMap, ResolvedMap), MapFetchError> =
        resolve(header, maps).and_then(|map| Ok((prepare(header, &map.path)?, map)));
    let prepared = match exact {
        Ok((prepared, map)) => {
            keeper.keep(header, &map, maps);
            prepared
        }
        Err(problem) => rebuild_terrain(header, recording, maps).map_err(|error: MapError| {
            format!("{problem}; no terrain from the recording: {error}")
        })?,
    };
    Ok(Some(Arc::new(prepared)))
}

/// Unguessable session id in lowercase hex.
fn random_id() -> Option<String> {
    use std::fmt::Write as _;

    let mut bytes = [0_u8; ID_BYTES];
    let length = u32::try_from(bytes.len()).ok()?;
    #[expect(
        unsafe_code,
        reason = "std has no interface to the system random numbers"
    )]
    // SAFETY: the buffer is valid for `length` bytes, and this flag needs a
    // null algorithm handle.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            length,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    (status == 0).then(|| {
        bytes.iter().fold(String::new(), |mut id, byte| {
            write!(id, "{byte:02x}").expect("writing to a String cannot fail");
            id
        })
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Smallest valid demo: a header with a duration and no records.
    pub(crate) fn empty_demo() -> Vec<u8> {
        let mut bytes = b"\x10RUST DEMO FORMAT".to_vec();
        let header = [0x08, 3, 0x58, 0xe8, 0x07];
        bytes.extend(5_u32.to_le_bytes());
        bytes.extend(header);
        bytes.push(0);
        bytes
    }

    fn sessions() -> (tempfile::TempDir, Arc<LiveSessions>) {
        let dir = tempfile::tempdir().expect("temp dir");
        let demos = dir.path().join("demos");
        std::fs::create_dir(&demos).expect("demo folder");
        std::fs::write(demos.join("a.dem"), empty_demo()).expect("demo");
        std::fs::write(demos.join("notes.txt"), empty_demo()).expect("text file");
        std::fs::write(dir.path().join("outside.dem"), empty_demo()).expect("outside demo");
        let sessions = LiveSessions::new(demos, MapSettings::default());
        (dir, Arc::new(sessions))
    }

    fn open(sessions: &Arc<LiveSessions>) -> Result<String, LiveError> {
        sessions.reserve()?.open_bytes(empty_demo())
    }

    #[test]
    fn only_demos_of_the_folder_open_by_name() {
        let (_dir, sessions) = sessions();
        let open = |name: &str| sessions.open_named(name);
        for name in [
            "../outside.dem",
            "..\\outside.dem",
            "notes.txt",
            "",
            ".",
            "a.dem\0",
            "a.dem::$DATA",
            "./a.dem",
        ] {
            assert!(matches!(open(name), Err(LiveError::NotFound(_))), "{name}");
        }
        let id = open("a.dem").expect("demo opens");
        assert!(sessions.find(&id).is_some());
        assert_eq!(sessions.open().reserved, 0);
    }

    #[test]
    fn ids_are_long_and_different() {
        let (_dir, sessions) = sessions();
        let (first, second) = (open(&sessions).expect("one"), open(&sessions).expect("two"));
        assert_eq!(first.len(), 32);
        assert_ne!(first, second);
        assert!(sessions.find("").is_none());
        assert!(sessions.find(&first[..31]).is_none());
    }

    #[test]
    fn a_connected_session_keeps_its_place() {
        let (_dir, sessions) = sessions();
        let kept = open(&sessions).expect("first");
        let stream = sessions.connect(&kept).expect("stream");
        let idle = open(&sessions).expect("second");
        let next = open(&sessions).expect("replaces the idle one");
        assert!(sessions.find(&idle).is_none());
        assert!(sessions.find(&kept).is_some());
        let _busy = sessions.connect(&next).expect("stream");
        assert!(matches!(open(&sessions), Err(LiveError::TooMany)));

        sessions.expire(Duration::ZERO);
        assert!(sessions.find(&kept).is_some());
        drop(stream);
        sessions.expire(Duration::ZERO);
        assert!(sessions.find(&kept).is_none());
        sessions.clear();
        assert!(sessions.find(&next).is_none());
    }

    #[test]
    fn a_broken_demo_frees_its_slot() {
        let (_dir, sessions) = sessions();
        for _ in 0..=MAX_SESSIONS {
            let slot = sessions.reserve().expect("slot");
            assert!(matches!(
                slot.open_bytes(vec![1, 2, 3]),
                Err(LiveError::Demo(_))
            ));
        }
    }
}
