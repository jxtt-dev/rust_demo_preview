use super::*;

fn varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value >= 128 {
        out.push(value.to_le_bytes()[0] | 128);
        value >>= 7;
    }
    out.push(value.to_le_bytes()[0]);
    out
}

fn number(field: u64, value: u64) -> Vec<u8> {
    [varint(field << 3), varint(value)].concat()
}

fn blob(field: u64, data: &[u8]) -> Vec<u8> {
    [
        varint(field << 3 | 2),
        varint(data.len() as u64),
        data.to_vec(),
    ]
    .concat()
}

/// Half-precision bits of a whole number up to 2047.
fn half(value: i32) -> u64 {
    let size = u64::from(value.unsigned_abs());
    let sign = if value < 0 { 0x8000 } else { 0 };
    if size == 0 {
        return sign;
    }
    let exponent = u64::from(size.ilog2());
    sign | (exponent + 15) << 10 | (size << (10 - exponent)) & 0x3ff
}

/// Demo of a flat 2,000 m map with a plant every 60 m, moved by `shift`.
fn demo(seed: u64, shift: i32) -> Vec<u8> {
    let mut trees = vec![0; 8];
    trees.extend(2_644_606_552_u32.to_le_bytes());
    let mut network_id = 0;
    for x in (-900..900).step_by(60) {
        for z in (-900..900).step_by(60) {
            network_id += 1;
            let place = [
                number(1, half(x + shift)),
                number(2, half(20)),
                number(3, half(z)),
            ];
            let tree = [
                number(1, network_id),
                number(2, 776_081_273),
                blob(3, &place.concat()),
            ];
            trees.extend(blob(1, &tree.concat()));
        }
    }
    let header = [
        number(1, 3),
        number(3, seed),
        number(4, 2000),
        number(11, 100),
    ]
    .concat();
    let size = |length: usize| u32::try_from(length).expect("short").to_le_bytes();
    [
        b"\x10RUST DEMO FORMAT".to_vec(),
        size(header.len()).to_vec(),
        header,
        vec![0],
        size(trees.len() + 1).to_vec(),
        vec![0; 8],
        vec![149],
        trees,
        vec![0, 0],
    ]
    .concat()
}

fn settings(cache: &Path) -> MapSettings {
    MapSettings {
        cache_dir: Some(cache.to_path_buf()),
        ..MapSettings::default()
    }
}

/// Points in the only ground file of the cache.
fn stored(cache: &Path, header: &Header) -> usize {
    let files: Vec<_> = std::fs::read_dir(cache.join(GROUND_FOLDER))
        .expect("folder")
        .flatten()
        .collect();
    assert_eq!(files.len(), 1);
    let mut survey = GroundSurvey::new(header).expect("survey");
    let bytes = std::fs::read(files[0].path()).expect("read");
    survey.add_saved(&bytes).expect("valid");
    survey.len()
}

#[test]
fn recordings_of_the_same_map_are_combined_and_kept() {
    let folder = tempfile::tempdir().expect("folder");
    let cache = tempfile::tempdir().expect("cache");
    let own = folder.path().join("own.dem");
    std::fs::write(&own, demo(1, 0)).expect("write");
    std::fs::write(folder.path().join("same map.DEM"), demo(1, 20)).expect("write");
    std::fs::write(folder.path().join("other map.dem"), demo(2, 40)).expect("write");
    std::fs::write(folder.path().join("broken.dem"), b"no demo").expect("write");
    let header = read_header(&own).expect("header");
    let settings = settings(cache.path());
    rebuild_terrain(&header, Recording::File(&own), &settings).expect("terrain");
    assert_eq!(stored(cache.path(), &header), 2 * 900);

    // Bytes without a path have no folder, but the kept points still help.
    let sent = demo(1, 30);
    rebuild_terrain(&header, Recording::Memory(&sent, None), &settings).expect("terrain");
    assert_eq!(stored(cache.path(), &header), 3 * 900);
    assert_eq!(std::fs::read_dir(folder.path()).expect("list").count(), 4);
}

#[test]
fn a_damaged_ground_file_is_replaced() {
    let folder = tempfile::tempdir().expect("folder");
    let own = folder.path().join("own.dem");
    std::fs::write(&own, demo(1, 0)).expect("write");
    let header = read_header(&own).expect("header");
    let settings = settings(folder.path());
    let file = folder
        .path()
        .join(GROUND_FOLDER)
        .join(format!("{}.ground", map_key(&header)));
    std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
    std::fs::write(&file, b"damaged").expect("write");
    rebuild_terrain(&header, Recording::File(&own), &settings).expect("terrain");
    assert_eq!(stored(folder.path(), &header), 900);
}

#[test]
fn no_cache_folder_still_gives_terrain() {
    let bytes = demo(1, 0);
    let folder = tempfile::tempdir().expect("folder");
    let own = folder.path().join("own.dem");
    std::fs::write(&own, &bytes).expect("write");
    let header = read_header(&own).expect("header");
    let settings = MapSettings::default();
    let file = rebuild_terrain(&header, Recording::File(&own), &settings).expect("file");
    let memory = rebuild_terrain(&header, Recording::Memory(&bytes, None), &settings);
    assert_eq!(
        file.terrain.heights,
        memory.expect("memory").terrain.heights
    );
}
