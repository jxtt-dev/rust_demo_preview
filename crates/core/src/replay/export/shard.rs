//! Entry sharding: bounded JSONL chunks for timeline and auxiliary logs.

use super::super::error::{ArchiveError, ReplayError};
use super::encode::ByteRange;
use crate::contract::TimelineEntry;
use crate::limits::{
    CHUNK_SPAN_MS, CHUNK_TARGET_BYTES, MAX_COLLECTION, MAX_ENTRIES, MAX_RECORD_BYTES,
};

/// One sealed shard buffer awaiting compression.
#[derive(Debug)]
pub(crate) struct ShardEntry {
    /// Archive path.
    pub(crate) path: String,
    /// Uncompressed JSONL bytes.
    pub(crate) bytes: Vec<u8>,
}

/// Buffered chunk that seals into [`ShardEntry`] values for compression.
pub(crate) struct ShardBuilder {
    /// Entry prefix.
    prefix: String,
    /// Log name used in index-limit errors.
    label: &'static str,
    /// Sealed index.
    pub(crate) index: Vec<TimelineEntry>,
    /// Pending bytes.
    buffer: Vec<u8>,
    /// Empty allocation that takes over from `buffer` at the next seal.
    spare: Vec<u8>,
    /// Pending record count.
    count: u64,
    /// First pending record time in milliseconds.
    first_t_ms: u64,
    /// First pending record sequence.
    first_seq: u64,
    /// Last pending record time in milliseconds.
    last_t_ms: u64,
    /// Last pending record sequence.
    last_seq: u64,
    /// Whether the first pending endpoints are set.
    has_first: bool,
}

impl ShardBuilder {
    /// Create a buffered chunk for `prefix` with time-span and size bounds.
    pub(crate) fn new(prefix: &str, label: &'static str) -> Self {
        Self {
            prefix: prefix.to_owned(),
            label,
            index: Vec::new(),
            buffer: Vec::new(),
            spare: Vec::new(),
            count: 0,
            first_t_ms: 0,
            first_seq: 0,
            last_t_ms: 0,
            last_seq: 0,
            has_first: false,
        }
    }

    /// The buffer that the next seal switches to, so that the writer can give
    /// it an allocation to fill.
    pub(crate) fn spare_mut(&mut self) -> &mut Vec<u8> {
        &mut self.spare
    }

    /// Append one pre-terminated JSONL line (`encoded` already ends with `\n`).
    ///
    /// Returns every shard sealed by this append. Both the pre-append boundary
    /// check and the post-append size check can seal, so a record at or above
    /// the chunk target can seal twice; both shards are returned.
    pub(crate) fn append_raw_line(
        &mut self,
        t_ms: u64,
        seq: u64,
        encoded: &[u8],
    ) -> Result<Vec<ShardEntry>, ReplayError> {
        if encoded.last() != Some(&b'\n') {
            return Err(ArchiveError::new(self.label, "is not newline-terminated")
                .value(format!("seq {seq}, tMs {t_ms}"))
                .into());
        }
        if encoded.len() - 1 > MAX_RECORD_BYTES {
            return Err(
                ArchiveError::new(self.label, "exceeds the record byte limit")
                    .value(format!("seq {seq}, tMs {t_ms}"))
                    .max(MAX_RECORD_BYTES as u64)
                    .into(),
            );
        }
        let time_full = self.has_first && t_ms.saturating_sub(self.first_t_ms) > CHUNK_SPAN_MS;
        let mut sealed: Vec<ShardEntry> = Vec::new();
        if self.count > 0
            && (time_full
                || self.buffer.len() + encoded.len() > CHUNK_TARGET_BYTES
                || self.count >= MAX_COLLECTION as u64)
            && let Some(entry) = self.seal()?
        {
            sealed.push(entry);
        }
        self.buffer.extend_from_slice(encoded);
        self.count += 1;
        if !self.has_first {
            self.first_t_ms = t_ms;
            self.first_seq = seq;
            self.has_first = true;
        }
        self.last_t_ms = t_ms;
        self.last_seq = seq;
        if self.buffer.len() >= CHUNK_TARGET_BYTES
            && let Some(entry) = self.seal()?
        {
            sealed.push(entry);
        }
        Ok(sealed)
    }

    /// Bulk-append one pre-terminated JSONL buffer when it fits the chunk.
    ///
    /// A chunk fits when its record count and time span stay inside the pending
    /// chunk, the combined size stays below [`CHUNK_TARGET_BYTES`], and the
    /// combined record count stays at or below [`MAX_COLLECTION`]. Copies all
    /// records in one `extend_from_slice` without any per-event loop. Returns
    /// `false` without mutating state when the bulk copy does not fit; the
    /// caller then falls back to `append_raw_line`.
    pub(crate) fn append_bulk_if_fits(&mut self, chunk: &super::encode::EncodedEventChunk) -> bool {
        let count = chunk.events.len() as u64;
        let buf = chunk.buffer.as_slice();
        if count == 0 || buf.is_empty() {
            return false;
        }
        if chunk.last_t_ms.saturating_sub(chunk.first_t_ms) > CHUNK_SPAN_MS {
            return false;
        }
        if self.count == 0 {
            if buf.len() >= CHUNK_TARGET_BYTES || count > MAX_COLLECTION as u64 {
                return false;
            }
            self.buffer.extend_from_slice(buf);
            self.count = count;
            self.first_t_ms = chunk.first_t_ms;
            self.first_seq = chunk.first_seq;
            self.last_t_ms = chunk.last_t_ms;
            self.last_seq = chunk.last_seq;
            self.has_first = true;
            return true;
        }
        if chunk.last_t_ms.saturating_sub(self.first_t_ms) > CHUNK_SPAN_MS {
            return false;
        }
        if self.buffer.len() + buf.len() >= CHUNK_TARGET_BYTES
            || self.count + count > MAX_COLLECTION as u64
        {
            return false;
        }
        self.buffer.extend_from_slice(buf);
        self.count += count;
        self.last_t_ms = chunk.last_t_ms;
        self.last_seq = chunk.last_seq;
        true
    }

    /// Seal the pending buffer into the sealed list.
    pub(crate) fn seal(&mut self) -> Result<Option<ShardEntry>, ReplayError> {
        if self.count == 0 {
            return Ok(None);
        }
        let path = format!("{}/{:06}.jsonl", self.prefix, self.index.len());
        let bytes = std::mem::replace(&mut self.buffer, std::mem::take(&mut self.spare));
        let item = TimelineEntry {
            path: path.clone(),
            bytes: bytes.len() as u64,
            records: self.count,
            first_t_ms: self.first_t_ms,
            first_seq: self.first_seq,
            last_t_ms: self.last_t_ms,
            last_seq: self.last_seq,
        };
        self.index.push(item);
        if self.index.len() > MAX_ENTRIES {
            return Err(
                ArchiveError::new(self.label, "has more index entries than the limit")
                    .value(format!("{} entries", self.index.len()))
                    .max(MAX_ENTRIES as u64)
                    .into(),
            );
        }
        self.count = 0;
        self.has_first = false;
        Ok(Some(ShardEntry { path, bytes }))
    }
}

/// Pack one 128-entity JSONL buffer into `8 MiB` shard buffers.
///
/// Uses the bulk-copy fast path when the whole chunk fits the pending buffer.
/// Otherwise it copies per record and seals whenever the pending buffer would
/// cross the `8 MiB` target or the [`MAX_COLLECTION`] record cap.
pub(crate) fn pack_shard_bulk(
    buffer: &mut Vec<u8>,
    count: &mut u64,
    buf: &[u8],
    chunk_len: u64,
    ranges: &[ByteRange],
    flush: &mut dyn FnMut(&mut Vec<u8>, &mut u64),
) {
    if !ranges.is_empty()
        && buffer.len() + buf.len() < CHUNK_TARGET_BYTES
        && *count + chunk_len <= MAX_COLLECTION as u64
    {
        buffer.extend_from_slice(buf);
        *count += chunk_len;
        if buffer.len() >= CHUNK_TARGET_BYTES {
            flush(buffer, count);
        }
        return;
    }
    for range in ranges {
        let bytes = buf
            .get(range.start..range.end)
            .expect("record ranges index the chunk buffer they were encoded into");
        if *count > 0
            && (buffer.len() + bytes.len() > CHUNK_TARGET_BYTES || *count >= MAX_COLLECTION as u64)
        {
            flush(buffer, count);
        }
        buffer.extend_from_slice(bytes);
        *count += 1;
        if buffer.len() >= CHUNK_TARGET_BYTES {
            flush(buffer, count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> Vec<u8> {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(b'\n');
        bytes
    }

    #[test]
    fn record_at_the_chunk_target_seals_twice() {
        let mut builder = ShardBuilder::new("events", "timeline");
        assert!(
            builder
                .append_raw_line(0, 0, b"{\"a\":1}\n")
                .expect("small record")
                .is_empty()
        );
        let mut big = vec![b'x'; CHUNK_TARGET_BYTES];
        big.push(b'\n');
        let sealed = builder.append_raw_line(1, 1, &big).expect("big record");
        assert_eq!(sealed.len(), 2, "pre-append and post-append seals returned");
        assert_eq!(sealed[0].path, "events/000000.jsonl");
        assert_eq!(sealed[1].path, "events/000001.jsonl");
        assert_eq!(builder.index.len(), 2, "index lists both shards");
    }

    #[test]
    fn chunk_span_seals_the_pending_shard() {
        let mut builder = ShardBuilder::new("events", "timeline");
        builder
            .append_raw_line(0, 0, &line("{}"))
            .expect("first record");
        let sealed = builder
            .append_raw_line(CHUNK_SPAN_MS + 1, 1, &line("{}"))
            .expect("late record");
        assert_eq!(sealed.len(), 1);
        assert_eq!(builder.index[0].records, 1);
        assert_eq!(builder.index[0].last_t_ms, 0);
        assert_eq!(sealed[0].bytes, line("{}"), "the sealed shard holds it");
    }

    #[test]
    fn record_cap_seals_the_pending_shard() {
        let mut builder = ShardBuilder::new("events", "timeline");
        for seq in 0..MAX_COLLECTION {
            let sealed = builder
                .append_raw_line(0, seq as u64, &line("{}"))
                .expect("record");
            assert!(sealed.is_empty(), "no seal below the record cap");
        }
        let sealed = builder
            .append_raw_line(0, MAX_COLLECTION as u64, &line("{}"))
            .expect("record over the cap");
        assert_eq!(sealed.len(), 1);
        assert_eq!(builder.index[0].records, MAX_COLLECTION as u64);
        assert_eq!(builder.count, 1, "the next shard restarts");
    }

    #[test]
    fn record_without_a_newline_is_rejected() {
        let mut builder = ShardBuilder::new("events", "timeline");
        let error = builder
            .append_raw_line(7, 42, b"{}")
            .expect_err("missing newline must fail");
        let text = error.to_string();
        assert!(
            text.contains("newline-terminated")
                && text.contains("seq 42")
                && text.contains("tMs 7"),
            "the error names the missing newline and the record: {text}"
        );
    }

    #[test]
    fn record_over_the_byte_limit_is_rejected() {
        let mut builder = ShardBuilder::new("events", "timeline");
        let mut big = vec![b'x'; MAX_RECORD_BYTES + 1];
        big.push(b'\n');
        let error = builder
            .append_raw_line(7, 42, &big)
            .expect_err("oversized record must fail");
        let text = error.to_string();
        assert!(
            text.contains("record byte limit") && text.contains("seq 42") && text.contains("tMs 7"),
            "the error names the record and the limit: {text}"
        );
    }

    /// Build a chunk with `count` records of one line each.
    fn chunk(
        lines: &[&str],
        first_t_ms: u64,
        last_t_ms: u64,
    ) -> super::super::encode::EncodedEventChunk {
        use super::super::encode::{EncodedEventChunk, EventRange};
        let buffer: Vec<u8> = lines
            .iter()
            .map(|text| line(text))
            .collect::<Vec<_>>()
            .concat();
        let mut start = 0;
        let events = lines
            .iter()
            .enumerate()
            .map(|(index, text)| {
                let end = start + line(text).len();
                let range = EventRange {
                    t_ms: first_t_ms,
                    seq: index as u64,
                    kind: super::super::encode::AuxKind::Timeline,
                    span: ByteRange { start, end },
                };
                start = end;
                range
            })
            .collect();
        EncodedEventChunk {
            buffer,
            has_aux: false,
            first_t_ms,
            first_seq: 0,
            last_t_ms,
            last_seq: lines.len() as u64 - 1,
            events,
        }
    }

    #[test]
    fn bulk_path_copies_the_whole_chunk() {
        let mut builder = ShardBuilder::new("events", "timeline");
        let chunk = chunk(&["{\"a\":1}", "{\"b\":2}"], 1, 2);
        assert!(builder.append_bulk_if_fits(&chunk), "small chunk fits");
        assert_eq!(builder.buffer, chunk.buffer);
        assert_eq!(builder.count, 2);
        assert_eq!(builder.first_t_ms, 1);
        assert_eq!(builder.last_t_ms, 2);
    }

    #[test]
    fn bulk_path_rejects_a_chunk_that_crosses_the_span() {
        let mut builder = ShardBuilder::new("events", "timeline");
        assert!(builder.append_bulk_if_fits(&chunk(&["{}"], 0, 0)));
        assert!(
            !builder.append_bulk_if_fits(&chunk(&["{}"], 0, CHUNK_SPAN_MS + 1)),
            "span must stay bounded"
        );
        assert_eq!(builder.count, 1, "a rejected chunk changes nothing");
    }

    #[test]
    fn pack_shard_bulk_copies_a_fitting_chunk() {
        let mut buffer = Vec::new();
        let mut count = 0_u64;
        let mut flushes = 0_usize;
        let mut flush = |buffer: &mut Vec<u8>, count: &mut u64| {
            flushes += 1;
            buffer.clear();
            *count = 0;
        };
        let buf = [line("{\"a\":1}"), line("{\"b\":2}")].concat();
        let split = line("{\"a\":1}").len();
        let ranges = [
            ByteRange {
                start: 0,
                end: split,
            },
            ByteRange {
                start: split,
                end: buf.len(),
            },
        ];
        pack_shard_bulk(&mut buffer, &mut count, &buf, 2, &ranges, &mut flush);
        assert_eq!(flushes, 0);
        assert_eq!(count, 2);
        assert_eq!(buffer, buf);
    }

    #[test]
    fn pack_shard_bulk_seals_a_full_buffer_before_crossing_the_target() {
        let mut buffer = vec![b'x'; CHUNK_TARGET_BYTES - 1];
        let mut count = 1_u64;
        let mut flushes = 0_usize;
        let mut flush = |buffer: &mut Vec<u8>, count: &mut u64| {
            flushes += 1;
            buffer.clear();
            *count = 0;
        };
        let buf = line("ab");
        let ranges = [ByteRange {
            start: 0,
            end: buf.len(),
        }];
        pack_shard_bulk(&mut buffer, &mut count, &buf, 1, &ranges, &mut flush);
        assert_eq!(flushes, 1, "the full buffer seals first");
        assert_eq!(buffer, buf);
        assert_eq!(count, 1);
    }

    #[test]
    fn pack_shard_bulk_seals_at_the_record_cap() {
        let mut buffer = Vec::new();
        let mut count = MAX_COLLECTION as u64;
        let mut flushes = 0_usize;
        let mut flush = |buffer: &mut Vec<u8>, count: &mut u64| {
            flushes += 1;
            buffer.clear();
            *count = 0;
        };
        let buf = line("{}");
        let ranges = [ByteRange {
            start: 0,
            end: buf.len(),
        }];
        pack_shard_bulk(&mut buffer, &mut count, &buf, 1, &ranges, &mut flush);
        assert_eq!(flushes, 1, "the record cap seals first");
        assert_eq!(count, 1);
    }
}
