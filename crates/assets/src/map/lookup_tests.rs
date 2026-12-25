use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

use super::*;

/// Protobuf varint.
fn varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value >= 128 {
        out.push(value.to_le_bytes()[0] | 128);
        value >>= 7;
    }
    out.push(value.to_le_bytes()[0]);
    out
}

fn blob(field: u8, data: &[u8]) -> Vec<u8> {
    [
        vec![field * 8 + 2],
        varint(data.len() as u64),
        data.to_vec(),
    ]
    .concat()
}

/// One stored map with a single placed object.
fn map_file(world_size: u32, prefab_id: u32) -> Vec<u8> {
    let ones: Vec<u8> = (1_u8..=3)
        .flat_map(|field| [vec![field * 8 + 5], 1.0_f32.to_le_bytes().to_vec()].concat())
        .collect();
    let object = [
        blob(1, b"Decor"),
        vec![2 * 8],
        varint(u64::from(prefab_id)),
        blob(3, &ones),
        blob(5, &ones),
    ]
    .concat();
    let body = [
        vec![8],
        varint(u64::from(world_size)),
        blob(2, &[blob(1, b"height"), blob(2, &[0; 8])].concat()),
        blob(3, &object),
    ]
    .concat();
    [
        10_u32.to_le_bytes().to_vec(),
        vec![0; 8],
        vec![0],
        varint(body.len() as u64),
        body,
    ]
    .concat()
}

fn checksum_of(bytes: &[u8]) -> String {
    let file = tempfile::NamedTempFile::new().expect("temp");
    std::fs::write(file.path(), bytes).expect("write");
    demo_parser_core::terrain::read_map_identity(file.path())
        .expect("identity")
        .checksum
}

fn header(checksum: Option<String>, url: Option<&str>) -> Header {
    Header {
        version: 3,
        duration_ms: 10,
        level: Some("Procedural Map".to_owned()),
        level_seed: Some(77),
        level_size: Some(1000),
        checksum,
        local_client_id: None,
        level_url: url.map(str::to_owned),
        recorded_time: None,
    }
}

const URL: &str = "https://example.test/x/server.w43.v2.map?dl=1";

struct Folders {
    _root: tempfile::TempDir,
    cache: PathBuf,
    maps: PathBuf,
}

impl Folders {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("tempdir");
        let (cache, maps) = (root.path().join("cache"), root.path().join("maps"));
        std::fs::create_dir(&cache).expect("cache");
        std::fs::create_dir(&maps).expect("maps");
        Self {
            _root: root,
            cache,
            maps,
        }
    }

    fn settings(&self) -> MapSettings {
        MapSettings {
            cache_dir: Some(self.cache.clone()),
            maps_dirs: vec![self.maps.clone(), self.maps.join("missing")],
            ..MapSettings::default()
        }
    }

    fn add(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.maps.join(name);
        std::fs::write(&path, bytes).expect("write map");
        path
    }
}

#[test]
fn a_map_is_found_by_checksum_under_any_name() {
    let folders = Folders::new();
    let right = map_file(1000, 5);
    folders.add("a.map", b"not a map");
    folders.add("server.w43.v2_123.map", &map_file(1000, 6));
    let expected = folders.add("renamed.MAP", &right);
    folders.add("notes.txt", &right);
    let header = header(Some(checksum_of(&right).to_uppercase()), Some(URL));
    let found = resolve(&header, &folders.settings()).expect("found");
    assert_eq!(
        found,
        ResolvedMap {
            path: expected,
            source: MapSource::Folder,
            proof: MapProof::Checksum
        }
    );
    let names: Vec<_> = std::fs::read_dir(&folders.maps)
        .expect("list")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert_eq!(
        names.len(),
        4,
        "nothing is written next to the maps: {names:?}"
    );
}

#[test]
fn a_wrong_checksum_is_not_accepted_by_name() {
    let folders = Folders::new();
    folders.add("server.w43.v2_123.map", &map_file(1000, 6));
    let header = header(Some(checksum_of(&map_file(1000, 5))), Some(URL));
    let error = resolve(&header, &folders.settings()).expect_err("no match");
    assert!(matches!(error, MapFetchError::NotFound(_)), "{error}");
    assert!(error.to_string().contains("1 map folder"), "{error}");
}

#[test]
fn a_header_without_checksum_matches_by_name_and_size() {
    let folders = Folders::new();
    folders.add("other.map", &map_file(1000, 5));
    let expected = folders.add("Server.w43.v2_123.map", &map_file(1000, 5));
    let found = resolve(&header(None, Some(URL)), &folders.settings()).expect("found");
    assert_eq!((found.path, found.proof), (expected, MapProof::Name));

    let mut other_size = header(None, Some(URL));
    other_size.level_size = Some(2000);
    assert!(resolve(&other_size, &folders.settings()).is_err());
}

#[test]
fn a_generated_map_matches_by_size_and_seed() {
    let folders = Folders::new();
    folders.add("proceduralmap.1000.78.285_ab.map", &map_file(1000, 5));
    let expected = folders.add("proceduralmap.1000.77.285_ab.map", &map_file(1000, 5));
    let header = header(Some("0".repeat(32)), None);
    let found = resolve(&header, &folders.settings()).expect("found");
    assert_eq!((found.path, found.proof), (expected, MapProof::Name));
}

#[test]
fn the_index_skips_known_files_and_notices_changes() {
    let folders = Folders::new();
    let (old, new) = (map_file(1000, 5), map_file(1000, 6));
    assert_eq!(old.len(), new.len());
    let path = folders.add("a.map", &old);
    let old_header = header(Some(checksum_of(&old)), Some(URL));
    let new_header = header(Some(checksum_of(&new)), Some(URL));
    resolve(&old_header, &folders.settings()).expect("indexed");

    // Same size and time: the index answers without a look at the bytes.
    let time = std::fs::metadata(&path)
        .and_then(|data| data.modified())
        .expect("mtime");
    let set_time = |time: SystemTime| {
        std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(time))
            .expect("set mtime");
    };
    std::fs::write(&path, &new).expect("replace");
    set_time(time);
    resolve(&old_header, &folders.settings()).expect("answered from the index");

    set_time(time + Duration::from_secs(5));
    assert!(resolve(&old_header, &folders.settings()).is_err());
    resolve(&new_header, &folders.settings()).expect("read again");

    std::fs::write(folders.cache.join("map-index.json"), b"{broken").expect("damage");
    resolve(&new_header, &folders.settings()).expect("a damaged index is rebuilt");

    std::fs::remove_file(&path).expect("remove");
    assert!(resolve(&new_header, &folders.settings()).is_err());
    let index = std::fs::read_to_string(folders.cache.join("map-index.json")).expect("index");
    assert!(
        !index.contains("a.map"),
        "a removed file leaves the index: {index}"
    );
}

#[test]
fn a_hand_copied_cache_file_is_proven_by_checksum() {
    let folders = Folders::new();
    let bytes = map_file(1000, 5);
    let header = header(Some(checksum_of(&bytes)), Some(URL));
    let path = folders.cache.join(format!("{}.map", map_key(&header)));
    std::fs::write(&path, &bytes).expect("write");
    let found = resolve(&header, &folders.settings()).expect("found");
    assert_eq!(
        (found.path, found.source, found.proof),
        (path.clone(), MapSource::Cache, MapProof::Checksum)
    );
    assert!(cached_map_is_valid(&path).expect("sidecar"));
}

#[test]
fn a_proven_folder_map_beats_an_unproven_cached_map() {
    let folders = Folders::new();
    let (right, wrong) = (map_file(1000, 5), map_file(1000, 6));
    let header = header(Some(checksum_of(&right)), Some(URL));
    let cached = folders.cache.join(format!("{}.map", map_key(&header)));
    std::fs::write(&cached, &wrong).expect("write");
    let digest = file_digest(&cached).expect("digest");
    write_sidecar(&cached, &digest, wrong.len() as u64).expect("sidecar");
    let found = resolve(&header, &folders.settings()).expect("cached");
    assert_eq!((found.path, found.proof), (cached, MapProof::Unverified));
    let expected = folders.add("x.map", &right);
    let found = resolve(&header, &folders.settings()).expect("folder");
    assert_eq!((found.path, found.proof), (expected, MapProof::Checksum));
}

#[test]
fn the_maps_folder_next_to_the_demo_folder_is_found() {
    let folders = Folders::new();
    let demos = folders.maps.with_file_name("demos");
    std::fs::create_dir(&demos).expect("demos");
    assert_eq!(
        sibling_maps_dir(&demos.join("a.dem")),
        Some(folders.maps.clone())
    );
    let settings = MapSettings {
        detect_installs: true,
        ..MapSettings::default()
    };
    assert_eq!(
        settings.for_demo(&demos.join("a.dem")).demo_maps_dir,
        Some(folders.maps.clone())
    );
    assert!(
        MapSettings::default()
            .for_demo(&demos.join("a.dem"))
            .demo_maps_dir
            .is_none()
    );
    assert_eq!(sibling_maps_dir(&folders.maps.join("deep/a.dem")), None);
}

/// A fake game folder with one demo folder and one map, and settings that copy.
fn game(bytes: &[u8]) -> (Folders, PathBuf, MapSettings) {
    let folders = Folders::new();
    let demos = folders.maps.with_file_name("demos");
    std::fs::create_dir(&demos).expect("demos");
    let original = folders.add("server.w43.v2_123.map", bytes);
    let settings = MapSettings {
        maps_dirs: Vec::new(),
        demo_maps_dir: Some(folders.maps.clone()),
        keep_copies: true,
        ..folders.settings()
    };
    (folders, original, settings)
}

fn keep(header: &Header, settings: &MapSettings) -> Result<Option<PathBuf>, MapFetchError> {
    let found = resolve(header, settings).expect("found");
    keep_copy(header, &found, settings, &AtomicBool::new(false))
}

/// Names in a folder, without the index and the lock.
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .expect("list")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .into_string()
                .expect("name")
        })
        .filter(|name| name != "map-index.json" && name != "map-copy.lock")
        .collect();
    names.sort();
    names
}

#[test]
fn a_map_of_the_game_survives_the_loss_of_the_game_folder() {
    let bytes = map_file(1000, 5);
    let (folders, original, settings) = game(&bytes);
    let header = header(Some(checksum_of(&bytes)), Some(URL));
    let found = resolve(&header, &settings).expect("found");
    assert_eq!(found.source, MapSource::DemoFolder);
    let copy = keep(&header, &settings).expect("copy").expect("needed");
    assert_eq!(names(&folders.maps), ["server.w43.v2_123.map"]);
    // A write to the copy must not reach the original.
    assert!(!demo_parser_core::fsutil::same_file(&copy, &original));
    assert_eq!(std::fs::read(&copy).expect("copy"), bytes);
    assert_eq!(kept_maps(&folders.cache), (1, bytes.len() as u64));

    std::fs::remove_dir_all(&folders.maps).expect("clean up the game folder");
    let again = resolve(&header, &settings).expect("still found");
    assert_eq!(
        (again.path, again.source, again.proof),
        (copy.clone(), MapSource::Cache, MapProof::Checksum)
    );
    let modified = |path: &Path| {
        std::fs::metadata(path)
            .expect("file")
            .modified()
            .expect("time")
    };
    let before = modified(&copy);
    assert_eq!(keep(&header, &settings).expect("no copy"), None);
    assert_eq!(modified(&copy), before);
}

#[test]
fn only_proven_maps_of_the_game_are_copied() {
    let bytes = map_file(1000, 5);
    let (folders, _, settings) = game(&bytes);
    let proven = header(Some(checksum_of(&bytes)), Some(URL));
    let by_name = header(None, Some(URL));
    let own_folder = MapSettings {
        maps_dirs: vec![folders.maps.clone()],
        ..settings.clone()
    };
    let off = MapSettings {
        keep_copies: false,
        ..settings.clone()
    };
    let same_folder = MapSettings {
        cache_dir: Some(folders.maps.clone()),
        ..settings.clone()
    };
    for (header, settings) in [
        (&by_name, &settings),
        (&proven, &own_folder),
        (&proven, &off),
        (&proven, &same_folder),
    ] {
        assert_eq!(keep(header, settings).expect("no copy"), None);
    }
    assert_eq!(names(&folders.cache), Vec::<String>::new());
}

#[test]
fn two_demos_of_one_map_copy_it_once() {
    let bytes = map_file(1000, 5);
    let (folders, _, settings) = game(&bytes);
    let header = header(Some(checksum_of(&bytes)), Some(URL));
    let found = resolve(&header, &settings).expect("found");
    let copies: usize = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| keep_copy(&header, &found, &settings, &AtomicBool::new(false))))
            .collect();
        threads
            .into_iter()
            .filter_map(|thread| thread.join().expect("thread").expect("copy"))
            .count()
    });
    assert_eq!(copies, 1);
    assert_eq!(names(&folders.cache).len(), 2, "map and sidecar");
}

#[test]
fn a_failed_or_stopped_copy_leaves_nothing() {
    let bytes = map_file(1000, 5);
    let (folders, original, settings) = game(&bytes);
    let header = header(Some(checksum_of(&bytes)), Some(URL));
    let found = resolve(&header, &settings).expect("found");
    assert!(keep_copy(&header, &found, &settings, &AtomicBool::new(true)).is_err());
    // The file changed after the lookup.
    std::fs::write(&original, map_file(1000, 6)).expect("other map");
    assert!(keep_copy(&header, &found, &settings, &AtomicBool::new(false)).is_err());
    std::fs::remove_file(&original).expect("remove");
    assert!(keep_copy(&header, &found, &settings, &AtomicBool::new(false)).is_err());
    assert_eq!(names(&folders.cache), Vec::<String>::new());
    let blocked = MapSettings {
        cache_dir: Some(folders.maps.with_file_name("a file")),
        ..settings
    };
    std::fs::write(folders.maps.with_file_name("a file"), b"x").expect("file");
    assert!(keep_copy(&header, &found, &blocked, &AtomicBool::new(false)).is_err());
}

#[test]
fn a_wrong_cached_map_is_replaced_by_the_exact_one() {
    let bytes = map_file(1000, 5);
    let (folders, _, settings) = game(&bytes);
    let header = header(Some(checksum_of(&bytes)), Some(URL));
    let cached = cache_path(&header, &settings).expect("cache");
    let wrong = map_file(1000, 6);
    std::fs::write(&cached, &wrong).expect("wrong map");
    write_sidecar(
        &cached,
        &file_digest(&cached).expect("digest"),
        wrong.len() as u64,
    )
    .expect("sidecar");
    assert_eq!(
        keep(&header, &settings).expect("copy"),
        Some(cached.clone())
    );
    std::fs::remove_dir_all(&folders.maps).expect("clean up");
    let found = resolve(&header, &settings).expect("found");
    assert_eq!(found.proof, MapProof::Checksum);
    assert_eq!(std::fs::read(cached).expect("copy"), bytes);
}
