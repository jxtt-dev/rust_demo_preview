//! A pack file must give back the recorded demo and the same replay.

use super::*;
use crate::replay::export::test_demo;
use crate::replay::{ReplayArchive, for_each_player, is_replay};

const MINUTE: Duration = Duration::from_mins(1);

struct Sample {
    dir: tempfile::TempDir,
    demo: PathBuf,
    pack: PathBuf,
    bytes: Vec<u8>,
}

impl Sample {
    fn new(bytes: Vec<u8>) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let demo = dir.path().join("Mein Demo.dem");
        std::fs::write(&demo, &bytes).expect("write demo");
        File::options()
            .write(true)
            .open(&demo)
            .and_then(|file| file.set_modified(UNIX_EPOCH + 1_234 * MINUTE))
            .expect("set the time");
        Self {
            demo,
            pack: dir.path().join("a.rustpack"),
            dir,
            bytes,
        }
    }

    fn convert(&self, contents: PackContents) -> Result<PackSummary, ReplayError> {
        let no_map = |_: &Header, _: &[u8]| Ok(None);
        pack_demo(&self.demo, &self.pack, contents, no_map, &|share| {
            assert!((0.0..=1.0).contains(&share));
        })
    }

    fn open(&self) -> PackFile {
        PackFile::open(&self.pack).expect("pack opens")
    }

    /// Names in the folder, to find files that were left behind.
    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.dir.path())
            .expect("folder")
            .map(|entry| file_name(&entry.expect("entry").path()))
            .collect();
        names.sort();
        names
    }
}

#[test]
fn a_demo_comes_back_with_its_bytes_name_and_time() {
    let sample = Sample::new(test_demo(95_000));
    let summary = sample.convert(PackContents::Full).expect("converts");
    assert_eq!(summary.no_replay, None);
    assert_eq!(summary.duration_ms, Some(95_000));
    assert!(summary.events > 900);
    assert_eq!(summary.pack_bytes, sample.open().bytes());

    let pack = sample.open();
    pack.verify().expect("intact");
    assert!(pack.is_from(&sample.demo));
    let demo = pack.demo().expect("holds the demo");
    assert_eq!(demo.name, "Mein Demo.dem");
    assert_eq!(demo.bytes, sample.bytes.len() as u64);
    assert!(demo.stored_bytes < demo.bytes / 2);

    let target = sample.dir.path().join("new folder").join(&demo.name);
    assert_eq!(pack.restore(&target).expect("restores"), Restored::Written);
    assert_eq!(std::fs::read(&target).expect("read"), sample.bytes);
    let modified = std::fs::metadata(&target).and_then(|file| file.modified());
    assert_eq!(modified.expect("time"), UNIX_EPOCH + 1_234 * MINUTE);
    assert_eq!(
        pack.restore(&target).expect("same file"),
        Restored::Unchanged
    );
    assert_eq!(std::fs::read(&sample.demo).expect("read"), sample.bytes);
    assert_eq!(
        sample.files(),
        ["Mein Demo.dem", "a.rustpack", "new folder"]
    );
}

#[test]
fn a_pack_can_be_converted_again_in_place() {
    let sample = Sample::new(test_demo(3_000));
    sample.convert(PackContents::Original).expect("converts");
    assert!(!sample.open().is_playable());
    let no_map = |_: &Header, _: &[u8]| Ok(None);
    let (pack, full) = (&sample.pack, PackContents::Full);
    pack_demo(pack, pack, full, no_map, &|_| ()).expect("converts again");
    let pack = sample.open();
    assert!(pack.is_playable() && pack.is_from(&sample.demo));
    assert_eq!(pack.demo().expect("demo").name, "Mein Demo.dem");
    assert_eq!(pack.read_demo().expect("demo"), sample.bytes);
    // Windows does not replace an open file.
    drop(pack);

    sample.convert(PackContents::Replay).expect("converts");
    let (pack, other) = (&sample.pack, sample.dir.path().join("b.rustpack"));
    pack_demo(pack, &other, full, no_map, &|_| ()).expect_err("no demo inside");
}

#[test]
fn a_restore_never_replaces_another_file() {
    let sample = Sample::new(test_demo(3_000));
    sample.convert(PackContents::Original).expect("converts");
    // Same size, other content.
    let mut other = sample.bytes.clone();
    other[40] ^= 1;
    let target = sample.dir.path().join("b.dem");
    std::fs::write(&target, &other).expect("write");
    let error = sample.open().restore(&target).expect_err("occupied");
    assert!(error.to_string().contains("already exists"), "{error}");
    assert_eq!(std::fs::read(&target).expect("read"), other);
    assert_eq!(sample.files(), ["Mein Demo.dem", "a.rustpack", "b.dem"]);
}

#[test]
fn the_replay_answers_queries_without_the_demo() {
    let sample = Sample::new(test_demo(20_000));
    let mut expected = Vec::new();
    for_each_player(&sample.demo, None, &mut |player| {
        expected.push(serde_json::to_value(player).expect("json"));
    })
    .expect("demo players");
    sample.convert(PackContents::Replay).expect("converts");
    let mut packed = Vec::new();
    for_each_player(&sample.pack, None, &mut |player| {
        packed.push(serde_json::to_value(player).expect("json"));
    })
    .expect("pack players");
    assert_ne!(expected.len(), 0);
    assert_eq!(packed, expected);

    let pack = sample.open();
    assert_eq!(pack.manifest().expect("manifest")["durationMs"], 20_000);
    assert!(pack.demo().is_none() && pack.is_from(&sample.demo));
    let error = pack
        .restore(&sample.dir.path().join("b.dem"))
        .expect_err("nothing to restore");
    assert!(error.to_string().contains("no recorded demo"), "{error}");
    assert!(!is_replay(&sample.pack).expect("not a ZIP archive"));
}

#[test]
fn a_broken_demo_is_stored_as_it_is() {
    let whole = test_demo(20_000);
    let mut bad_record = whole.clone();
    // A record size that runs past the end.
    let at = whole.len() / 2
        + whole[whole.len() / 2..]
            .iter()
            .position(|b| *b == 150)
            .expect("type");
    bad_record[at - 12..at - 8].copy_from_slice(&[0xff; 4]);
    let cases = [
        whole[..whole.len() - 7].to_vec(),
        bad_record,
        b"not a demo".to_vec(),
        Vec::new(),
    ];
    for bytes in cases {
        let sample = Sample::new(bytes);
        let error = sample.convert(PackContents::Replay).expect_err("broken");
        assert!(error.to_string().contains("cannot be converted"), "{error}");
        assert_eq!(sample.files(), ["Mein Demo.dem"]);

        let summary = sample.convert(PackContents::Full).expect("stores");
        assert!(summary.no_replay.is_some_and(|reason| !reason.is_empty()));
        assert_eq!(summary.duration_ms, None);
        let target = sample.dir.path().join("b.dem");
        sample.open().restore(&target).expect("restores");
        assert_eq!(std::fs::read(&target).expect("read"), sample.bytes);
        assert!(sample.open().chat().is_err());
    }
}

#[test]
fn a_damaged_file_is_an_error_or_still_right() {
    let sample = Sample::new(test_demo(6_000));
    sample.convert(PackContents::Full).expect("converts");
    let good = std::fs::read(&sample.pack).expect("read");
    let target = sample.dir.path().join("b.dem");
    let mut found = 0;
    // Steps without a common factor reach every part of the file.
    for at in (0..good.len())
        .step_by(37)
        .chain(good.len() - 40..good.len())
    {
        let mut bad = good.clone();
        bad[at] ^= 1 << (at % 8);
        std::fs::write(&sample.pack, &bad).expect("write");
        let Ok(pack) = PackFile::open(&sample.pack) else {
            found += 1;
            continue;
        };
        found += usize::from(pack.verify().is_err());
        if pack.restore(&target).is_ok() {
            assert_eq!(std::fs::read(&target).expect("read"), sample.bytes);
            std::fs::remove_file(&target).expect("remove");
        }
        assert!(!target.exists(), "a failed restore leaves no file");
    }
    // Gzip does not check its own name and time fields.
    assert!(found > good.len() / 37 * 9 / 10, "{found}");
    for length in (0..good.len()).step_by(101) {
        std::fs::write(&sample.pack, &good[..length]).expect("write");
        assert!(PackFile::open(&sample.pack).is_err(), "cut at {length}");
    }
    assert_eq!(sample.files(), ["Mein Demo.dem", "a.rustpack"]);
}

#[test]
fn an_unusable_file_says_why() {
    let sample = Sample::new(test_demo(3_000));
    sample.convert(PackContents::Full).expect("converts");
    let good = std::fs::read(&sample.pack).expect("read");
    let mut newer = good.clone();
    newer[8] = 2;
    for (bytes, text) in [
        (&newer[..], "newer Rust Demo Preview"),
        (&good[..good.len() - 100], "incomplete"),
        (&good[..20], "incomplete"),
        (&sample.bytes[..], "not a .rustpack file"),
        (&[], "not a .rustpack file"),
    ] {
        std::fs::write(&sample.pack, bytes).expect("write");
        let error = PackFile::open(&sample.pack)
            .expect_err("unusable")
            .to_string();
        assert!(
            error.contains(text) && error.contains("a.rustpack"),
            "{error}"
        );
    }
}

#[test]
fn a_conversion_never_writes_over_its_demo() {
    let sample = Sample::new(test_demo(3_000));
    let no_map = |_: &Header, _: &[u8]| Ok(None);
    let error = pack_demo(
        &sample.demo,
        &sample.demo,
        PackContents::Full,
        no_map,
        &|_| {},
    );
    assert!(error.is_err());
    assert_eq!(std::fs::read(&sample.demo).expect("read"), sample.bytes);
}

#[test]
fn a_stored_name_cannot_leave_the_folder() {
    let pack = Path::new("folder").join("my pack.rustpack");
    for good in ["a.dem", "Rustafied 24-12.DEM", "ü.b.dem"] {
        assert_eq!(safe_name(good, &pack), good);
    }
    for bad in [
        "",
        ".dem",
        "..",
        "../a.dem",
        r"..\a.dem",
        "C:a.dem",
        "a/b.dem",
        "a.exe",
        "a.dem.",
        "a.dem\n",
        "nul.dem",
        "COM1.x.dem",
        "a.dem:b.dem",
    ] {
        assert_eq!(safe_name(bad, &pack), "my pack.dem", "{bad:?}");
    }
    assert_eq!(
        safe_name("nul.dem", Path::new("con.rustpack")),
        "restored.dem"
    );
}

/// Files that the viewer tests compare: one demo in both formats.
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn a_file_of_the_first_layout_version_still_opens() {
    let pack = PackFile::open(&fixture("small.rustpack")).expect("opens");
    pack.verify().expect("intact");
    assert!(pack.is_playable());
    assert_eq!(pack.read_demo().expect("demo"), test_demo(65_000));
    let replay = ReplayArchive::open(&fixture("small.rustreplay")).expect("replay opens");
    assert_eq!(pack.duration_ms(), Some(replay.manifest().duration_ms));
}

/// Run this after a new layout version, and keep the old file as another test.
#[test]
#[ignore = "writes the shared fixtures"]
fn write_the_shared_fixtures() {
    let sample = Sample::new(test_demo(65_000));
    sample.convert(PackContents::Full).expect("converts");
    std::fs::copy(&sample.pack, fixture("small.rustpack")).expect("copy");
    let output = fixture("small.rustreplay");
    crate::replay::export_demo_to_replay(&sample.demo, &output, |_| Ok(None), None, None)
        .expect("exports");
}
