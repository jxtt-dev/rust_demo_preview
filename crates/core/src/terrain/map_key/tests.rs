use super::*;
use crate::terrain::test_helpers::*;

#[test]
fn tuple_text_quoting() {
    assert_eq!(tuple_str("abc"), "'abc'");
    assert_eq!(tuple_str("a'b"), "\"a'b\"");
    assert_eq!(tuple_str("a'b\"c"), "'a\\'b\"c'");
    assert_eq!(tuple_str("a\nb"), "'a\\nb'");
    assert_eq!(tuple_opt_str(None), "None");
    assert_eq!(tuple_opt_u32(Some(42)), "42");
    assert_eq!(tuple_opt_u32(None), "None");
}

#[test]
fn map_key_tracks_each_header_field() {
    let base = map_key(&test_header(Some(1000)));
    assert_eq!(
        map_key(&test_header(Some(1000))),
        base,
        "stable for equal headers"
    );
    let mut variant = test_header(Some(1000));
    variant.level_url = Some("file:///other.map".to_owned());
    assert_ne!(map_key(&variant), base, "level url changes the key");
    let mut variant = test_header(Some(1000));
    variant.level = Some("Level".to_owned());
    assert_ne!(map_key(&variant), base, "level changes the key");
    let mut variant = test_header(Some(1000));
    variant.level_seed = Some(7);
    assert_ne!(map_key(&variant), base, "seed changes the key");
    let mut variant = test_header(Some(1000));
    variant.level_size = Some(2000);
    assert_ne!(map_key(&variant), base, "size changes the key");
    let mut variant = test_header(Some(1000));
    variant.checksum = Some("abc".to_owned());
    assert_ne!(map_key(&variant), base, "checksum changes the key");
}

#[test]
fn map_key_bytes_are_frozen() {
    let header = test_header(Some(1000));
    assert_eq!(
        map_key(&header),
        "2eee433a470d9c000246ecc1b87f7ac08b71c0c5963d018f7b55ef26dadad55d"
    );
    let mut header_none = test_header(None);
    header_none.level_url = None;
    assert_eq!(
        map_key(&header_none),
        "58c7ccf23127d34a9e9882108c563be9b0c75e31dafced368c39e14cd6db3df9"
    );
}
