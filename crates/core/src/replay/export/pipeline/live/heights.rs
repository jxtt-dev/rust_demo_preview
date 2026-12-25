//! Terrain heights of a pack file.
//!
//! A map has only a few thousand different heights, so each height becomes its
//! number in the sorted list of them. The numbers are stored as the difference
//! from what three neighbours predict. The reader is `unpackHeights` in
//! `demo_viewer/src/replay/packedFile.ts`.

/// Bytes of one height.
const HEIGHT_BYTES: usize = 4;

/// Pack little-endian `f32` heights of a square grid without a loss.
///
/// Layout: `u32` number of different heights, `u32` grid width, the heights,
/// the low bytes of the differences, and their high bytes. The number is zero
/// when the plain heights follow, for a grid that this layout cannot hold.
pub(super) fn pack_heights(plain: &[u8]) -> Vec<u8> {
    packed(plain).unwrap_or_else(|| {
        let mut out = vec![0; 2 * HEIGHT_BYTES];
        out.extend_from_slice(plain);
        out
    })
}

fn packed(plain: &[u8]) -> Option<Vec<u8>> {
    let (cells, rest) = plain.as_chunks::<HEIGHT_BYTES>();
    let width = cells.len().isqrt();
    if cells.is_empty() || !rest.is_empty() || width * width != cells.len() {
        return None;
    }
    // Compare as numbers to keep neighbours close, and as bits to lose nothing.
    let mut levels: Vec<f32> = cells.iter().map(|cell| f32::from_le_bytes(*cell)).collect();
    levels.sort_unstable_by(f32::total_cmp);
    levels.dedup_by_key(|level| level.to_bits());
    let numbers: Vec<u16> = cells
        .iter()
        .map(|cell| {
            let height = f32::from_le_bytes(*cell);
            let found = levels.binary_search_by(|level| level.total_cmp(&height));
            u16::try_from(found.ok()?).ok()
        })
        .collect::<Option<_>>()?;

    let mut out = Vec::with_capacity(plain.len());
    out.extend_from_slice(&u32::try_from(levels.len()).ok()?.to_le_bytes());
    out.extend_from_slice(&u32::try_from(width).ok()?.to_le_bytes());
    for level in &levels {
        out.extend_from_slice(&level.to_le_bytes());
    }
    let at = |row: usize, column: usize| numbers[row * width + column];
    let differences: Vec<[u8; 2]> = (0..numbers.len())
        .map(|cell| {
            let (row, column) = (cell / width, cell % width);
            let expected = match (row, column) {
                (0, 0) => 0,
                (0, _) => at(0, column - 1),
                (_, 0) => at(row - 1, 0),
                _ => at(row, column - 1)
                    .wrapping_add(at(row - 1, column))
                    .wrapping_sub(at(row - 1, column - 1)),
            };
            let difference = numbers[cell].wrapping_sub(expected).cast_signed();
            // Small differences of both signs become small numbers.
            ((difference << 1) ^ (difference >> 15))
                .cast_unsigned()
                .to_le_bytes()
        })
        .collect();
    out.extend(differences.iter().map(|bytes| bytes[0]));
    out.extend(differences.iter().map(|bytes| bytes[1]));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(heights: impl IntoIterator<Item = f32>) -> Vec<u8> {
        heights.into_iter().flat_map(f32::to_le_bytes).collect()
    }

    /// The reader, as in the viewer.
    fn unpack(packed: &[u8]) -> Vec<u8> {
        let word = |at: usize| packed[at..at + 4].try_into().expect("four bytes");
        let count = u32::from_le_bytes(word(0)) as usize;
        if count == 0 {
            return packed[8..].to_vec();
        }
        let width = u32::from_le_bytes(word(4)) as usize;
        let low = 8 + count * 4;
        let mut numbers = vec![0_u16; width * width];
        for cell in 0..numbers.len() {
            let stored =
                u16::from_le_bytes([packed[low + cell], packed[low + cell + width * width]]);
            let difference = (stored >> 1) ^ (stored & 1).wrapping_neg();
            let left = if cell % width > 0 {
                numbers[cell - 1]
            } else {
                0
            };
            let up = if cell >= width {
                numbers[cell - width]
            } else {
                0
            };
            let corner = if cell % width > 0 && cell >= width {
                numbers[cell - width - 1]
            } else {
                0
            };
            numbers[cell] = left
                .wrapping_add(up)
                .wrapping_sub(corner)
                .wrapping_add(difference);
        }
        numbers
            .iter()
            .flat_map(|number| word(8 + usize::from(*number) * 4))
            .collect()
    }

    #[test]
    fn heights_come_back_bit_for_bit() {
        let hills = grid((0_u16..4_096).map(|cell| f32::from((cell % 251 * 37) % 251) / 7.0 - 9.0));
        assert!(pack_heights(&hills).len() < hills.len());
        let odd = grid([
            0.0,
            -0.0,
            f32::MIN_POSITIVE,
            f32::MAX,
            -1.0,
            1.0,
            1.5,
            0.0,
            9.0,
        ]);
        // Too many different heights, no square grid, a cut height, and nothing.
        let noise = grid((0..300_u32 * 300).map(|cell| f32::from_bits(cell + 0x3f80_0000)));
        for plain in [
            &hills,
            &odd,
            &noise,
            &hills[..32].to_vec(),
            &hills[..7].to_vec(),
            &Vec::new(),
        ] {
            assert_eq!(&unpack(&pack_heights(plain)), plain);
        }
    }
}
