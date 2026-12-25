//! Archive layer: deterministic `.rustreplay` assembly and writing.
//!
//! [`ArchiveWriter`] takes reduction output ([`ExportItem`] values, activity
//! rows, and checkpoint requests) and writes shards, indexes, and the
//! manifest. The pipeline feeds it from threads. Required-asset tracking lives
//! in `assets`, the player and terrain entries in `entries`, and the finish
//! step that builds the manifest lives in `finish`.

mod assets;
mod checkpoint;
mod compress;
mod entries;
mod finish;
#[cfg(test)]
mod tests;

pub(crate) use assets::{RequiredAssets, observe_assets};
pub(crate) use entries::{TerrainBlobs, players_entry, terrain_entries};

use std::path::{Path, PathBuf};
use std::sync::Arc;

use self::checkpoint::CheckpointCache;
use self::compress::ShardCompressor;
use super::super::error::{ArchiveError, ReplayError};
use super::super::zip::{PreparedEntry, RawZipWriter};
use super::encode::{AuxKind, ByteRange, ExportItem, encode_events_parallel};
use super::pipeline::WriterMessage;
use super::shard::{ShardBuilder, ShardEntry, pack_shard_bulk};
use crate::contract::PlayerCatalogEntry;
use crate::contract::{
    ArchiveEntry, Checkpoint, ComponentMap, Coverage, DecorPlacement, EntityKey, Manifest,
};
use crate::demo::Header;
use crate::fsutil::{persist_temporary, temporary_file_in};
use crate::limits::{MAX_ARCHIVE_BYTES, MAX_ENTRIES};
use crate::replay::paths;
use crate::state::World;

/// One activity log line with its endpoints.
#[derive(Debug, Clone)]
pub(crate) struct ActivityRow {
    /// Event time in milliseconds.
    pub(crate) t_ms: u64,
    /// Contiguous activity sequence number.
    pub(crate) seq: u64,
    /// Encoded JSON line ending with a newline.
    pub(crate) bytes: Vec<u8>,
}

/// Checkpoint assembly request with a detached world snapshot.
pub(crate) struct CheckpointJob {
    /// Checkpoint index after the initial checkpoint.
    pub(crate) checkpoint_index: usize,
    /// Checkpoint label time in milliseconds.
    pub(crate) at: u64,
    /// Last event sequence through the label, or -1.
    pub(crate) after_seq: i64,
    /// Visible entity count.
    pub(crate) entity_count: u64,
    /// Detached snapshot arcs in arbitrary order; sorted on push.
    pub(crate) records: Vec<(EntityKey, Arc<ComponentMap>)>,
}

/// Finalize request carrying catalog, assets, and coverage.
pub(crate) struct FinishRequest {
    /// Player catalog entries in numeric Steam ID order.
    pub(crate) players: Vec<PlayerCatalogEntry>,
    /// Resolved recorder Steam ID when known.
    pub(crate) recorder: Option<u64>,
    /// Required asset combinations.
    pub(crate) assets: RequiredAssets,
    /// Decode and reduction coverage.
    pub(crate) coverage: Coverage,
    /// Serialized terrain blobs when a map resolved.
    pub(crate) terrain: Option<TerrainBlobs>,
    /// Decor placements.
    pub(crate) decor: Vec<DecorPlacement>,
    /// Demo header.
    pub(crate) header: Header,
    /// Input byte count.
    pub(crate) input_bytes: u64,
    /// Final archive path.
    pub(crate) output: PathBuf,
}

/// Deterministic archive assembler fed by reduction output.
///
/// One thread owns the writer and applies batches in channel order, so the
/// physical entry order is fixed for the same input. [`finish`](Self::finish)
/// sorts staged entries by path before writing as defense in depth.
pub(crate) struct ArchiveWriter {
    /// Main timeline shards.
    timeline: ShardBuilder,
    /// Chat auxiliary shards.
    chat: ShardBuilder,
    /// Stat auxiliary shards.
    stats: ShardBuilder,
    /// Activity auxiliary shards.
    activity: ShardBuilder,
    /// Checkpoint index entries, starting with the empty root checkpoint.
    checkpoints: Vec<Checkpoint>,
    /// Encoded lines of the previous checkpoint, reused for unchanged entities.
    checkpoint_cache: CheckpointCache,
    /// Compressed entries staged for the sorted write.
    staged: Vec<PreparedEntry>,
    /// Sealed shards being compressed on the thread pool.
    compressor: ShardCompressor,
}

impl ArchiveWriter {
    /// Create an empty writer seeded with the root checkpoint.
    pub(crate) fn new() -> Self {
        Self {
            timeline: ShardBuilder::new(paths::EVENTS, "timeline"),
            chat: ShardBuilder::new(paths::CHAT, "chat log"),
            stats: ShardBuilder::new(paths::STATS, "stat log"),
            activity: ShardBuilder::new(paths::ACTIVITY, "activity log"),
            checkpoints: vec![Checkpoint {
                t_ms: 0,
                after_seq: -1,
                entities: 0,
                entries: Vec::new(),
            }],
            staged: Vec::new(),
            compressor: ShardCompressor::default(),
            checkpoint_cache: CheckpointCache::default(),
        }
    }

    /// Apply one reduction batch; returns the manifest on `Finish`.
    pub(crate) fn apply(&mut self, batch: WriterMessage) -> Result<Option<Manifest>, ReplayError> {
        match batch {
            WriterMessage::Events(items) => {
                self.push_events(&items)?;
                Ok(None)
            }
            WriterMessage::Activity(rows) => {
                self.push_activity(&rows)?;
                Ok(None)
            }
            WriterMessage::Checkpoint(request) => {
                self.push_checkpoint(request)?;
                Ok(None)
            }
            WriterMessage::Finish(request) => Ok(Some(self.finish(*request)?)),
        }
    }

    /// Shard encoded event items into timeline and auxiliary chunks.
    fn push_events(&mut self, items: &[ExportItem]) -> Result<(), ReplayError> {
        for chunk in encode_events_parallel(items)? {
            self.compressor.refill(self.timeline.spare_mut());
            if !chunk.has_aux && self.timeline.append_bulk_if_fits(&chunk) {
                continue;
            }
            for range in &chunk.events {
                let bytes = chunk
                    .buffer
                    .get(range.span.start..range.span.end)
                    .expect("event ranges index the chunk buffer they were encoded into");
                for entry in self
                    .timeline
                    .append_raw_line(range.t_ms, range.seq, bytes)?
                {
                    self.stage(entry)?;
                }
                let aux = match range.kind {
                    AuxKind::Timeline => Vec::new(),
                    AuxKind::Chat => self.chat.append_raw_line(range.t_ms, range.seq, bytes)?,
                    AuxKind::Stats => self.stats.append_raw_line(range.t_ms, range.seq, bytes)?,
                };
                for entry in aux {
                    self.stage(entry)?;
                }
            }
        }
        Ok(())
    }

    /// Shard activity rows into the activity log.
    fn push_activity(&mut self, rows: &[ActivityRow]) -> Result<(), ReplayError> {
        for row in rows {
            for entry in self
                .activity
                .append_raw_line(row.t_ms, row.seq, &row.bytes)?
            {
                self.stage(entry)?;
            }
        }
        Ok(())
    }

    /// Encode one checkpoint snapshot and shard it under its index prefix.
    fn push_checkpoint(&mut self, request: CheckpointJob) -> Result<(), ReplayError> {
        if let Some(entry) = self.timeline.seal()? {
            self.stage(entry)?;
        }
        let mut records = request.records;
        World::sort_snapshot_arcs(&mut records);
        let lines = self
            .checkpoint_cache
            .encode(records, request.checkpoint_index)?;
        let prefix = format!("{}/{:06}", paths::CHECKPOINTS, request.checkpoint_index);
        let mut shard_index: Vec<ArchiveEntry> = Vec::new();
        let mut stage_pending: Vec<ShardEntry> = Vec::new();
        let mut spares = self.compressor.take_spares();
        let mut buffer: Vec<u8> = spares.pop().unwrap_or_default();
        let mut count: u64 = 0;
        let mut shard_no: usize = 0;
        let mut flush = |buffer: &mut Vec<u8>, count: &mut u64| {
            let path = format!("{prefix}/{shard_no:06}.jsonl");
            shard_index.push(ArchiveEntry {
                path: path.clone(),
                bytes: buffer.len() as u64,
                records: *count,
            });
            stage_pending.push(ShardEntry {
                path,
                bytes: std::mem::replace(buffer, spares.pop().unwrap_or_default()),
            });
            shard_no += 1;
            *count = 0;
        };
        for line in &lines {
            let range = ByteRange {
                start: 0,
                end: line.bytes.len(),
            };
            pack_shard_bulk(
                &mut buffer,
                &mut count,
                &line.bytes,
                1,
                &[range],
                &mut flush,
            );
        }
        if count > 0 {
            flush(&mut buffer, &mut count);
        }
        spares.push(buffer);
        self.compressor.give_back(spares);
        for entry in stage_pending {
            self.stage(entry)?;
        }
        self.checkpoints.push(Checkpoint {
            t_ms: request.at,
            after_seq: request.after_seq,
            entities: request.entity_count,
            entries: shard_index,
        });
        self.checkpoint_cache.store(lines);
        Ok(())
    }

    /// Hand one sealed shard to the compressor and collect finished entries.
    fn stage(&mut self, entry: ShardEntry) -> Result<(), ReplayError> {
        if let Some(prepared) = self.compressor.push(entry)? {
            self.staged.push(prepared);
        }
        self.check_entry_count()
    }

    /// Stage one compressed entry and enforce the global entry cap.
    fn push_staged(&mut self, prepared: PreparedEntry) -> Result<(), ReplayError> {
        self.staged.push(prepared);
        self.check_entry_count()
    }

    /// Reject an archive with more than [`MAX_ENTRIES`] listed entries.
    fn check_entry_count(&self) -> Result<(), ReplayError> {
        let count = self.staged.len() + self.compressor.len();
        if count > MAX_ENTRIES {
            return Err(ArchiveError::new(
                "ZIP archive",
                "entry count is outside the allowed range",
            )
            .value(format!("{count} entries"))
            .max(MAX_ENTRIES as u64)
            .into());
        }
        Ok(())
    }

    /// Wait for every shard in compression and queue them for the write.
    fn flush_compressed(&mut self) -> Result<(), ReplayError> {
        while let Some(prepared) = self.compressor.pop()? {
            self.staged.push(prepared);
        }
        self.check_entry_count()
    }

    /// Write staged entries sorted by path through an atomic temp file.
    ///
    /// The size bound is checked before the write, so an oversized export fails
    /// before it writes more than [`MAX_ARCHIVE_BYTES`] to disk.
    fn write_archive(&mut self, output: &Path) -> Result<(), ReplayError> {
        let mut staged = std::mem::take(&mut self.staged);
        staged.sort_by(|left, right| left.path.cmp(&right.path));
        let bound = archive_size_bound(&staged)?;
        if bound > MAX_ARCHIVE_BYTES {
            return Err(
                ArchiveError::new("replay file", "exceeds the archive byte limit")
                    .value(format!("{bound} bytes"))
                    .max(MAX_ARCHIVE_BYTES)
                    .into(),
            );
        }
        let parent = output
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent).map_err(|source| ReplayError::io(parent, source))?;
        let temp = temporary_file_in(parent).map_err(|source| ReplayError::io(parent, source))?;
        let file = temp
            .as_file()
            .try_clone()
            .map_err(|source| ReplayError::io(parent, source))?;
        let mut writer = RawZipWriter::create(file, output.to_path_buf());
        for entry in &staged {
            writer.write_prepared(entry)?;
        }
        let file = writer.finish()?;
        drop(file);
        persist_temporary(temp, output).map_err(|source| ReplayError::io(output, source))
    }
}

/// Upper bound of the bytes that `entries` add to the archive.
///
/// Each entry writes a 30-byte local header plus its name and compressed
/// payload, and a 46-byte central header plus its name. The bound assumes the
/// 12-byte ZIP64 extra field in every central record, and the 76-byte ZIP64 end
/// records, so it never underestimates the file size.
fn archive_size_bound(entries: &[PreparedEntry]) -> Result<u64, ReplayError> {
    let mut total: u64 = 22 + 76;
    for entry in entries {
        let name = u64::try_from(entry.path.len()).unwrap_or(u64::MAX);
        let payload = u64::try_from(entry.compressed.len()).unwrap_or(u64::MAX);
        total = total
            .checked_add(30 + name + payload + 46 + name + 12)
            .ok_or_else(|| {
                ArchiveError::new("replay file", "exceeds the archive byte limit")
                    .max(MAX_ARCHIVE_BYTES)
            })?;
    }
    Ok(total)
}
