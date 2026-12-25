//! Checked little-endian reads. Every offset in a game file is untrusted, so a
//! read outside the data returns `None` instead of panicking.

/// `N` bytes at `at`.
pub(crate) fn array<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    data.get(at..at.checked_add(N)?)?.try_into().ok()
}

pub(crate) fn u8_at(data: &[u8], at: usize) -> Option<u8> {
    data.get(at).copied()
}

pub(crate) fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    array(data, at).map(u16::from_le_bytes)
}

pub(crate) fn i16_at(data: &[u8], at: usize) -> Option<i16> {
    array(data, at).map(i16::from_le_bytes)
}

pub(crate) fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    array(data, at).map(u32::from_le_bytes)
}

pub(crate) fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    array(data, at).map(u64::from_le_bytes)
}

pub(crate) fn i64_at(data: &[u8], at: usize) -> Option<i64> {
    array(data, at).map(i64::from_le_bytes)
}

pub(crate) fn f32_at(data: &[u8], at: usize) -> Option<f32> {
    array(data, at).map(f32::from_le_bytes)
}

/// `N` consecutive floats.
pub(crate) fn floats<const N: usize>(data: &[u8], at: usize) -> Option<[f32; N]> {
    let mut out = [0.0; N];
    for (index, value) in out.iter_mut().enumerate() {
        *value = f32_at(data, at.checked_add(index * 4)?)?;
    }
    Some(out)
}

/// A `u32` used as an offset, count, or index.
pub(crate) fn index_at(data: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32_at(data, at)?).ok()
}

/// A `u64` used as an offset or count.
pub(crate) fn long_index_at(data: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u64_at(data, at)?).ok()
}

/// A table of equal records inside a file: `u64 offset, u64 count`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Section {
    /// Offset of the first record.
    pub(crate) start: usize,
    /// Number of records.
    pub(crate) count: usize,
}

impl Section {
    /// Read the pair at `at` and check that all records of `size` bytes exist.
    pub(crate) fn read(data: &[u8], at: usize, size: usize) -> Option<Self> {
        let start = long_index_at(data, at)?;
        let count = long_index_at(data, at.checked_add(8)?)?;
        let end = start.checked_add(count.checked_mul(size)?)?;
        // An empty table may point anywhere.
        (count == 0 || end <= data.len()).then_some(Self { start, count })
    }

    /// Offset of record `index`, or `None` past the end.
    pub(crate) fn record(self, index: usize, size: usize) -> Option<usize> {
        (index < self.count).then(|| self.start + index * size)
    }
}

/// Strings stored as an offset table and one text blob.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Strings {
    offsets: Section,
    text: Section,
}

impl Strings {
    /// Read the two sections at `at` and `at + 16`.
    pub(crate) fn read(data: &[u8], at: usize) -> Option<Self> {
        Some(Self {
            offsets: Section::read(data, at, 4)?,
            text: Section::read(data, at.checked_add(16)?, 1)?,
        })
    }

    /// Number of entries in the offset table.
    pub(crate) fn len(&self) -> usize {
        self.offsets.count
    }

    /// Text number `index`, or an empty string when it is not valid.
    pub(crate) fn get<'a>(&self, data: &'a [u8], index: usize) -> &'a str {
        self.lookup(data, index).unwrap_or("")
    }

    fn lookup<'a>(&self, data: &'a [u8], index: usize) -> Option<&'a str> {
        let from = index_at(data, self.offsets.record(index, 4)?)?;
        let to = match self.offsets.record(index + 1, 4) {
            Some(at) => index_at(data, at)?,
            None => self.text.count,
        };
        if to > self.text.count {
            return None;
        }
        let bytes = data.get(self.text.start + from.min(to)..self.text.start + to)?;
        std::str::from_utf8(bytes).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_past_the_end_are_none() {
        let data = [1, 0, 0, 0, 2];
        assert_eq!(u32_at(&data, 0), Some(1));
        assert_eq!(u32_at(&data, 2), None);
        assert_eq!(u32_at(&data, usize::MAX), None);
        assert_eq!(floats::<2>(&data, 0), None);
    }

    #[test]
    fn a_section_must_fit_the_file() {
        let mut data = vec![0_u8; 32];
        data[0] = 16;
        data[8] = 4;
        assert!(Section::read(&data, 0, 4).is_some());
        assert!(Section::read(&data, 0, 5).is_none());
        data[8..16].fill(0xff);
        assert!(Section::read(&data, 0, 4).is_none());
    }

    #[test]
    fn broken_strings_are_empty() {
        let mut data = vec![0_u8; 64];
        // Two offsets at 32, five text bytes at 40.
        data[0] = 32;
        data[8] = 2;
        data[16] = 40;
        data[24] = 5;
        data[36] = 3;
        data[40..45].copy_from_slice(b"abcde");
        let strings = Strings::read(&data, 0).expect("sections");
        assert_eq!(strings.get(&data, 0), "abc");
        assert_eq!(strings.get(&data, 1), "de");
        assert_eq!(strings.get(&data, 2), "");
        data[36] = 200;
        assert_eq!(strings.get(&data, 0), "");
        assert_eq!(strings.get(&data, 1), "");
    }
}
