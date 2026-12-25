//! View section of a pack file: what a finished live session holds.
//!
//! The section holds the update lines, the event chunks with their numbers as
//! [`columns`], and every entity version once. A version is alive from the
//! checkpoint that first holds it to the one that no longer does, so a
//! checkpoint needs no rows of its own. The versions of one first checkpoint
//! are sorted by their end, which makes the rows of any jump a few continuous
//! ranges. `docs/rustpack-format.md` describes the section.

use std::cmp::Reverse;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::checkpoints::Version;
use super::heights::pack_heights;
use super::{LiveReplay, LiveTerrainPart, StateRow, columns, pack_rows};
use crate::contract::EntityKey;
use crate::replay::pack::{Block, Codec, Container};
use crate::replay::{PipelineError, ReplayError};

/// Entity versions in one block: the smallest part that a jump reads.
const VERSION_ROWS: usize = 512;
/// Longest wait for the next decoded part.
const WAIT: Duration = Duration::from_millis(500);

/// Index of the view section.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ViewIndex {
    /// Lowest reader of this section that understands it.
    pub(crate) version: u32,
    pub(crate) duration_ms: u64,
    /// Timeline events of the demo.
    pub(crate) records: u64,
    /// Update lines of the session, joined with line feeds.
    pub(crate) updates: Block,
    /// Number of versions per first checkpoint, their ends, and their entities.
    pub(crate) versions: Block,
    /// Blocks of [`VERSION_ROWS`] entity versions each.
    pub(crate) states: Vec<Block>,
    pub(crate) events: Vec<Block>,
    /// Metadata, heights, and surface.
    pub(crate) terrain: Option<[Block; 3]>,
}

/// Version of the view section.
pub(crate) const VIEW_VERSION: u32 = 1;

#[derive(Serialize)]
struct VersionTable {
    /// Number of versions that start at each checkpoint.
    births: Vec<usize>,
    /// First checkpoint without the version.
    ends: Vec<u32>,
    entities: Vec<EntityKey>,
}

/// Compress one view block. The browser reads these blocks.
fn block(bytes: &[u8]) -> io::Result<(Vec<u8>, usize)> {
    Ok((Codec::Gzip.compress(bytes)?, bytes.len()))
}

fn json<T: Serialize>(value: &T) -> Result<Vec<u8>, ReplayError> {
    serde_json::to_vec(value).map_err(|source| {
        PipelineError::Encode {
            what: "pack file",
            source,
        }
        .into()
    })
}

/// Event chunk as columns, with its row count.
fn event_block(chunk: &[u8]) -> io::Result<(Vec<u8>, usize)> {
    let columns = columns::split_columns(chunk).ok_or(io::ErrorKind::InvalidData)?;
    block(&columns)
}

/// Rows of a packed event chunk, from its header.
fn chunk_rows(chunk: &[u8]) -> u64 {
    chunk
        .get(4..)
        .and_then(<[u8]>::first_chunk)
        .map_or(0, |count| u64::from(u32::from_le_bytes(*count)))
}

impl LiveReplay {
    /// Event chunks from `from` on. The session keeps empty chunks instead, so
    /// a conversion does not hold the whole timeline in memory.
    fn take_events(&self, from: usize) -> Vec<Arc<[u8]>> {
        let empty: Arc<[u8]> = Arc::from([]);
        self.shared
            .board()
            .events
            .get_mut(from..)
            .unwrap_or_default()
            .iter_mut()
            .map(|chunk| std::mem::replace(chunk, Arc::clone(&empty)))
            .collect()
    }

    /// Write the session into a pack file while it decodes.
    ///
    /// `progress` gets the finished share of the timeline. Returns the message
    /// of the decoder when the demo is broken, because then the view would not
    /// be complete.
    pub(crate) fn write_view(
        self,
        duration_ms: u64,
        out: &Container,
        progress: &dyn Fn(f64),
    ) -> Result<Result<ViewIndex, String>, ReplayError> {
        let file = |source| ReplayError::io("pack file", source);
        let mut lines: Vec<Arc<str>> = Vec::new();
        let mut events = Vec::new();
        let mut records = 0;
        let (mut decoded, mut map_known) = (false, false);
        while !(decoded && map_known) {
            let new = self.updates(lines.len(), WAIT);
            for line in &new {
                if line.starts_with(r#"{"type":"error""#) {
                    return Ok(Err(error_text(line)));
                }
                decoded |= line.starts_with(r#"{"type":"done""#);
                map_known |= line.starts_with(r#"{"type":"terrain""#);
            }
            lines.extend(new);
            let chunks = self.take_events(events.len());
            records += chunks.iter().map(|chunk| chunk_rows(chunk)).sum::<u64>();
            let packed: io::Result<Vec<_>> =
                chunks.par_iter().map(|chunk| event_block(chunk)).collect();
            events.extend(out.append(&packed.map_err(file)?).map_err(file)?);
            progress(self.decoded_share(duration_ms));
        }

        let terrain = [
            LiveTerrainPart::Metadata,
            LiveTerrainPart::Heights,
            LiveTerrainPart::Surface,
        ]
        .into_par_iter()
        .filter_map(|part| Some((part, self.terrain(part)?)))
        .map(|(part, bytes)| match part {
            LiveTerrainPart::Heights => block(&pack_heights(&bytes)),
            LiveTerrainPart::Metadata | LiveTerrainPart::Surface => block(&bytes),
        })
        .collect::<io::Result<Vec<_>>>()
        .map_err(file)?;
        let terrain = out.append(&terrain).map_err(file)?.try_into().ok();
        let (states, versions) = self.write_versions(out)?;
        let updates = lines.join("\n") + "\n";
        let updates = block(updates.as_bytes()).map_err(file)?;
        let [updates]: [Block; 1] = out
            .append(&[updates])
            .map_err(file)?
            .try_into()
            .expect("one block was written");
        Ok(Ok(ViewIndex {
            version: VIEW_VERSION,
            duration_ms,
            records,
            updates,
            versions,
            states,
            events,
            terrain,
        }))
    }

    /// Write every entity version and the table of their lifetimes.
    fn write_versions(&self, out: &Container) -> Result<(Vec<Block>, Block), ReplayError> {
        let file = |source| ReplayError::io("pack file", source);
        let (births, mut versions) = self.shared.board().checkpoints.lifetimes();
        let mut from = 0;
        for count in &births {
            versions[from..from + count]
                .sort_by_key(|(version, end)| (Reverse(*end), version.entity.network()));
            from += count;
        }
        let table = VersionTable {
            births,
            ends: versions.iter().map(|(_, end)| *end).collect(),
            entities: versions.iter().map(|(version, _)| version.entity).collect(),
        };
        let blocks: Result<Vec<_>, ReplayError> = versions
            .par_chunks(VERSION_ROWS)
            .map(|rows| {
                let rows = pack_rows(rows, |(Version { entity, components }, _)| StateRow {
                    entity: *entity,
                    components,
                })?;
                block(&rows).map_err(file)
            })
            .collect();
        let mut blocks = blocks?;
        blocks.push(block(&json(&table)?).map_err(file)?);
        // One write, so the blocks of a jump lie next to each other.
        let mut written = out.append(&blocks).map_err(file)?;
        let table = written.pop().expect("the table was written");
        Ok((written, table))
    }

    /// Share of the timeline that the last checkpoint covers.
    #[expect(
        clippy::cast_precision_loss,
        reason = "both times are far below 2^52 milliseconds"
    )]
    fn decoded_share(&self, duration_ms: u64) -> f64 {
        let checkpoints = self.shared.board().checkpoints.len() as u64;
        let t_ms = checkpoints * crate::limits::CHECKPOINT_INTERVAL_MS;
        (t_ms as f64 / duration_ms.max(1) as f64).min(1.0)
    }
}

/// Message of an error line.
fn error_text(line: &str) -> String {
    #[derive(Deserialize)]
    struct ErrorLine {
        message: String,
    }
    serde_json::from_str(line).map_or_else(
        |_| "the demo decoder stopped".to_owned(),
        |error: ErrorLine| error.message,
    )
}
