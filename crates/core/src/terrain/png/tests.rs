use super::*;
use std::io::Read as _;

#[test]
fn png_rgb_writes_header_chunks_and_row_filtered_pixels() {
    let pixels: Vec<u8> = (0..(2 * 3 * 3))
        .map(|index| u8::try_from(index).expect("index fits"))
        .collect();
    let png = png_rgb(&pixels, 3, 2).expect("encode");
    assert_eq!(png.get(..8), Some(b"\x89PNG\r\n\x1a\n".as_slice()));
    let chunks = chunks(&png);
    assert!(chunks.iter().all(|(_, _, crc_ok)| *crc_ok), "chunk CRCs");
    let tags: Vec<&[u8]> = chunks.iter().map(|(tag, _, _)| tag.as_slice()).collect();
    assert_eq!(tags, [b"IHDR".as_slice(), b"IDAT", b"IEND"]);
    let (width, height, decoded) = decode_rgb(&png);
    assert_eq!((width, height), (3, 2));
    assert_eq!(decoded, pixels);
}

#[test]
fn iend_chunk_crc_matches_the_png_specification() {
    // The IEND CRC is the same in every valid PNG, so it is an outside check on
    // the CRC field itself.
    assert!(png_chunk(*b"IEND", &[]).ends_with(&[0xae, 0x42, 0x60, 0x82]));
}

#[test]
fn png_rgb_rejects_a_size_that_does_not_match_the_pixels() {
    assert!(matches!(
        png_rgb(&[0, 0, 0], 2, 2),
        Err(MapError::Terrain(
            "surface pixel count does not match its size"
        ))
    ));
    assert!(matches!(
        png_rgb(&[], 0, 0),
        Err(MapError::Terrain("surface size is zero or out of range"))
    ));
}

#[test]
fn png_rgb_round_trips_a_larger_surface() {
    let pixels: Vec<u8> = (0..(8 * 5 * 3))
        .map(|index| u8::try_from(index % 256).expect("byte"))
        .collect();
    let png = png_rgb(&pixels, 8, 5).expect("encode");
    let (width, height, decoded) = decode_rgb(&png);
    assert_eq!((width, height), (8, 5));
    assert_eq!(decoded, pixels);
    // The IDAT payload must inflate to one filter byte plus one row per line.
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(chunks(&png)[1].1.as_slice())
        .read_to_end(&mut raw)
        .expect("inflate");
    assert_eq!(raw.len(), 5 * (8 * 3 + 1));
}
