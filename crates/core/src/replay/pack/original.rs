//! The recorded `.dem` file inside a pack file.
//!
//! The demo is cut into segments of whole records. Each segment is split into
//! streams, or kept as plain bytes when it is not a run of whole records, and
//! its blocks compress and decode on their own. The size and the SHA-256 of the
//! whole demo prove that a restored file is the recorded one.

use std::io;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::container::{Block, BlockReader, Codec, Container, PackFault, broken_block, damaged};
use super::streams;
use crate::demo::DemoScanner;
use crate::limits::MAX_INPUT_BYTES;

/// Demo bytes of one segment, up to the end of the record that reaches it.
const SEGMENT_BYTES: usize = 64 << 20;
/// Segments that are in work at the same time. More of them need more memory.
const SEGMENTS_AT_ONCE: usize = 2;
/// Largest accepted segment. One record can be up to 64 MiB long.
const MAX_SEGMENT_BYTES: u64 = 192 << 20;

/// Index of the original section.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OriginalIndex {
    /// File name without a folder.
    pub(super) name: String,
    pub(super) bytes: u64,
    /// SHA-256 of the demo as lower-case hexadecimal text.
    pub(super) sha256: String,
    codec: Codec,
    segments: Vec<Segment>,
}

/// One independent part of the demo.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Segment {
    /// Demo bytes of the segment.
    bytes: u64,
    /// Lengths of the streams, or nothing for plain demo bytes.
    streams: Vec<u64>,
    /// Blocks of the streams, one after the other.
    blocks: Vec<Block>,
}

/// SHA-256 as the index stores it.
pub(super) fn hash_text(hash: Sha256) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(64);
    for byte in hash.finalize() {
        // Writing to a string cannot fail.
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// Cut a demo into segments: the header, whole records, and what is left.
///
/// A file that is not a valid demo becomes plain segments.
fn segments(demo: &[u8]) -> Vec<&[u8]> {
    let header = DemoScanner::new(demo).map_or(demo.len(), |scanner| scanner.position());
    let (mut head, mut rest) = demo.split_at(header);
    let mut parts = Vec::new();
    loop {
        let (records, tail) = rest.split_at(streams::whole_records(rest, SEGMENT_BYTES));
        if records.is_empty() {
            break;
        }
        parts.push(records);
        rest = tail;
    }
    let mut plain = Vec::new();
    while !head.is_empty() {
        let (part, tail) = head.split_at(head.len().min(SEGMENT_BYTES));
        plain.push(part);
        head = tail;
    }
    plain.extend(parts);
    plain.extend(rest.chunks(SEGMENT_BYTES));
    plain
}

/// Cut the joined streams into blocks. A long stream starts a new block, which
/// keeps unlike data apart.
fn cut_blocks(bytes: &[u8], lengths: impl Iterator<Item = usize>, limit: usize) -> Vec<&[u8]> {
    let mut blocks = Vec::new();
    let (mut start, mut end) = (0, 0);
    for length in lengths {
        if length > limit / 8 && end > start {
            blocks.push(&bytes[start..end]);
            start = end;
        }
        end += length;
        while end - start >= limit {
            blocks.push(&bytes[start..start + limit]);
            start += limit;
        }
    }
    if end > start {
        blocks.push(&bytes[start..end]);
    }
    blocks
}

fn write_segment(demo: &[u8], codec: Codec, out: &Container) -> io::Result<Segment> {
    let joined;
    let (bytes, lengths) = match streams::split(demo) {
        Some(streams) => {
            joined = streams.concat();
            (joined.as_slice(), streams.iter().map(Vec::len).collect())
        }
        None => (demo, Vec::new()),
    };
    let whole = lengths.is_empty().then_some(demo.len());
    let blocks = cut_blocks(
        bytes,
        lengths.iter().copied().chain(whole),
        codec.block_bytes(),
    );
    let stored: io::Result<Vec<(Vec<u8>, usize)>> = blocks
        .par_iter()
        .map(|block| Ok((codec.compress(block)?, block.len())))
        .collect();
    Ok(Segment {
        bytes: demo.len() as u64,
        streams: lengths.iter().map(|length| *length as u64).collect(),
        blocks: out.append(&stored?)?,
    })
}

/// Write the demo. `done` gets the demo bytes that are finished so far.
pub(super) fn write(
    demo: &[u8],
    name: String,
    out: &Container,
    done: &(dyn Fn(u64) + Sync),
) -> io::Result<OriginalIndex> {
    let codec = Codec::Zstd;
    std::thread::scope(|scope| {
        let hash = scope.spawn(|| hash_text(Sha256::new_with_prefix(demo)));
        let mut segments_done = Vec::new();
        let mut finished = 0;
        for group in segments(demo).chunks(SEGMENTS_AT_ONCE) {
            let written: io::Result<Vec<Segment>> = group
                .par_iter()
                .map(|part| write_segment(part, codec, out))
                .collect();
            segments_done.extend(written?);
            finished += group.iter().map(|part| part.len() as u64).sum::<u64>();
            done(finished);
        }
        Ok(OriginalIndex {
            name,
            bytes: demo.len() as u64,
            sha256: hash
                .join()
                .map_err(|_| io::Error::other("the hash thread stopped"))?,
            codec,
            segments: segments_done,
        })
    })
}

fn sum(values: impl Iterator<Item = u64>) -> u64 {
    values.fold(0, u64::saturating_add)
}

impl OriginalIndex {
    /// Compressed size of the demo in the pack file.
    pub(super) fn stored_bytes(&self) -> u64 {
        sum(self
            .segments
            .iter()
            .flat_map(|segment| &segment.blocks)
            .map(|block| block[1]))
    }

    /// Check the sizes of the index against the limits.
    fn check(&self) -> Result<(), PackFault> {
        for segment in &self.segments {
            let raw = sum(segment.blocks.iter().map(|block| block[2]));
            let expected = if segment.streams.is_empty() {
                segment.bytes
            } else {
                sum(segment.streams.iter().copied())
            };
            // The streams hold small extra numbers, so they can be a bit
            // longer than the records.
            if segment.bytes > MAX_SEGMENT_BYTES
                || raw != expected
                || raw > segment.bytes.saturating_mul(2)
            {
                return Err(damaged("a part of the original demo has a wrong size"));
            }
        }
        let total = sum(self.segments.iter().map(|segment| segment.bytes));
        if total != self.bytes || total > MAX_INPUT_BYTES {
            return Err(damaged("the original demo has a wrong size"));
        }
        Ok(())
    }

    /// Decode the demo in order and check its hash.
    ///
    /// `sink` gets the parts before the hash is known, so the caller must drop
    /// them when this fails.
    pub(super) fn read(
        &self,
        file: &BlockReader,
        mut sink: impl FnMut(&[u8]) -> io::Result<()> + Send,
    ) -> Result<(), PackFault> {
        self.check()?;
        let mut hash = Sha256::new();
        for group in self.segments.chunks(SEGMENTS_AT_ONCE) {
            let parts: Result<Vec<Vec<u8>>, PackFault> = group
                .par_iter()
                .map(|part| part.read(self.codec, file))
                .collect();
            for part in parts? {
                rayon::join(|| hash.update(&part), || sink(&part)).1?;
            }
        }
        if hash_text(hash) != self.sha256 {
            return Err(damaged("the original demo does not match its checksum"));
        }
        Ok(())
    }
}

/// Length that [`OriginalIndex::check`] has compared with the limits.
fn length(bytes: u64) -> usize {
    usize::try_from(bytes).expect("a segment fits in memory")
}

impl Segment {
    fn read(&self, codec: Codec, file: &BlockReader) -> Result<Vec<u8>, PackFault> {
        let mut bytes = vec![0; length(sum(self.blocks.iter().map(|block| block[2])))];
        let mut rest = bytes.as_mut_slice();
        let mut targets = Vec::with_capacity(self.blocks.len());
        for block in &self.blocks {
            let (target, tail) = rest.split_at_mut(length(block[2]));
            targets.push((*block, target));
            rest = tail;
        }
        targets.into_par_iter().try_for_each(|(block, target)| {
            let stored = file.stored(block)?;
            codec
                .decompress(&stored, target)
                .map_err(|error| broken_block(&error))
        })?;
        if self.streams.is_empty() {
            return Ok(bytes);
        }
        let mut rest = bytes.as_slice();
        let mut streams = Vec::with_capacity(self.streams.len());
        for stream in &self.streams {
            let (stream, tail) = rest.split_at(length(*stream));
            streams.push(stream);
            rest = tail;
        }
        streams::join(&streams, length(self.bytes))
            .ok_or_else(|| damaged("the records of the original demo are damaged"))
    }
}
