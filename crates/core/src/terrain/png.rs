//! PNG encoding for baked terrain surfaces.
//!
//! `png_rgb` packs 8-bit RGB rows into a standalone PNG byte buffer.

use std::io::Write;

use rayon::prelude::*;

use super::map_file::MapError;

/// Deflate level for the surface. Level 3 keeps the bake fast; the surface is
/// stored in the archive, so the compression level does not change the format.
const PNG_COMPRESSION: u32 = 3;

/// Row filter that stores the difference from [`predicted`]. It makes the
/// surface about 16 percent smaller in the same time.
const PAETH: u8 = 4;

/// Paeth predictor of the PNG specification: the neighbour that is closest to
/// `left + up - corner`.
fn predicted(left: u8, up: u8, corner: u8) -> u8 {
    let from_left = up.abs_diff(corner);
    let from_up = left.abs_diff(corner);
    let from_corner = (i16::from(left) + i16::from(up) - 2 * i16::from(corner)).unsigned_abs();
    if from_left <= from_up && u16::from(from_left) <= from_corner {
        left
    } else if u16::from(from_up) <= from_corner {
        up
    } else {
        corner
    }
}

fn png_chunk(tag: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 12);
    out.extend_from_slice(
        &u32::try_from(data.len())
            .expect("PNG chunks hold at most one terrain surface, far below 4 GiB")
            .to_be_bytes(),
    );
    out.extend_from_slice(&tag);
    out.extend_from_slice(data);
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&tag);
    hasher.update(data);
    out.extend_from_slice(&hasher.finalize().to_be_bytes());
    out
}

/// Encode `pixels` as an 8-bit RGB PNG of `width` by `height`.
///
/// `pixels` must hold exactly `width * height * 3` bytes; PNG rejects a zero
/// width or height.
pub(super) fn png_rgb(pixels: &[u8], width: usize, height: usize) -> Result<Vec<u8>, MapError> {
    let expected = width
        .checked_mul(height)
        .and_then(|count| count.checked_mul(3))
        .filter(|_| width > 0 && height > 0)
        .ok_or(MapError::Terrain("surface size is zero or out of range"))?;
    if pixels.len() != expected {
        return Err(MapError::Terrain(
            "surface pixel count does not match its size",
        ));
    }
    let row_stride = width * 3 + 1;
    let mut raw: Vec<u8> = vec![0_u8; height * row_stride];
    raw.par_chunks_mut(row_stride)
        .enumerate()
        .for_each(|(row, dest)| {
            let begin = row * width * 3;
            let line = &pixels[begin..begin + width * 3];
            let above = row
                .checked_sub(1)
                .map(|_| &pixels[begin - width * 3..begin]);
            dest[0] = PAETH;
            for (index, byte) in line.iter().enumerate() {
                let up = above.map_or(0, |above| above[index]);
                let (left, corner) = match index.checked_sub(3) {
                    Some(index) => (line[index], above.map_or(0, |above| above[index])),
                    None => (0, 0),
                };
                dest[index + 1] = byte.wrapping_sub(predicted(left, up, corner));
            }
        });
    let mut encoder =
        flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(PNG_COMPRESSION));
    encoder
        .write_all(&raw)
        .expect("writing to a Vec cannot fail");
    let idat = encoder
        .finish()
        .expect("finishing a Vec stream cannot fail");
    let mut out = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let width_bytes = u32::try_from(width)
        .expect("terrain surface width fits in a PNG header")
        .to_be_bytes();
    let height_bytes = u32::try_from(height)
        .expect("terrain surface height fits in a PNG header")
        .to_be_bytes();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width_bytes);
    ihdr.extend_from_slice(&height_bytes);
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    out.extend_from_slice(&png_chunk(*b"IHDR", &ihdr));
    out.extend_from_slice(&png_chunk(*b"IDAT", &idat));
    out.extend_from_slice(&png_chunk(*b"IEND", &[]));
    Ok(out)
}

/// Chunks of one PNG after the signature, as `(tag, data, crc_ok)`.
#[cfg(test)]
pub(super) fn chunks(png: &[u8]) -> Vec<([u8; 4], Vec<u8>, bool)> {
    let mut out = Vec::new();
    let mut offset = 8_usize;
    while offset + 12 <= png.len() {
        let length = u32::from_be_bytes(
            png[offset..offset + 4]
                .try_into()
                .expect("chunk length field"),
        );
        let tag: [u8; 4] = png[offset + 4..offset + 8]
            .try_into()
            .expect("chunk tag field");
        let data = png[offset + 8..offset + 8 + length as usize].to_vec();
        let stored = u32::from_be_bytes(
            png[offset + 8 + length as usize..offset + 12 + length as usize]
                .try_into()
                .expect("chunk crc field"),
        );
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&tag);
        hasher.update(&data);
        let last = &tag == b"IEND";
        out.push((tag, data, hasher.finalize() == stored));
        offset += 12 + length as usize;
        if last {
            break;
        }
    }
    out
}

/// Decode one 8-bit RGB PNG into `(width, height, scanline pixels)`.
#[cfg(test)]
pub(super) fn decode_rgb(png: &[u8]) -> (u32, u32, Vec<u8>) {
    use std::io::Read as _;
    let chunks = chunks(png);
    assert!(
        chunks.iter().all(|(_, _, crc_ok)| *crc_ok),
        "every chunk CRC matches"
    );
    let ihdr = &chunks[0].1;
    let width = u32::from_be_bytes(ihdr[0..4].try_into().expect("width"));
    let height = u32::from_be_bytes(ihdr[4..8].try_into().expect("height"));
    assert_eq!(ihdr[8], 8, "bit depth");
    assert_eq!(ihdr[9], 2, "truecolor");
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(chunks[1].1.as_slice())
        .read_to_end(&mut raw)
        .expect("inflate");
    let stride = usize::try_from(width).expect("width") * 3 + 1;
    assert_eq!(raw.len(), usize::try_from(height).expect("height") * stride);
    assert!(raw.iter().step_by(stride).all(|filter| *filter == PAETH));
    let row = stride - 1;
    let mut pixels: Vec<u8> = Vec::with_capacity(raw.len());
    for line in raw.chunks_exact(stride) {
        let begin = pixels.len();
        for (index, byte) in line[1..].iter().enumerate() {
            let left = if index < 3 {
                0
            } else {
                pixels[begin + index - 3]
            };
            let up = if begin == 0 {
                0
            } else {
                pixels[begin + index - row]
            };
            let corner = if index < 3 || begin == 0 {
                0
            } else {
                pixels[begin + index - row - 3]
            };
            pixels.push(byte.wrapping_add(predicted(left, up, corner)));
        }
    }
    (width, height, pixels)
}

#[cfg(test)]
mod tests;
