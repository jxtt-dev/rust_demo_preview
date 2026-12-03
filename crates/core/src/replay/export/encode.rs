//! Parallel JSONL encoding of events and checkpoints into flat chunk buffers.

use std::sync::Arc;

use serde::Serialize;

use super::super::error::{ArchiveError, PipelineError, ReplayError};
use crate::contract::{ComponentMap, EntityKey, Event};
use crate::limits::MAX_RECORD_BYTES;

/// Items per parallel encode task. One task can hold up to this many records of
/// up to [`MAX_RECORD_BYTES`] each, because one record can be that large.
const EVENT_CHUNK_ITEMS: usize = 512;
/// Entities per parallel checkpoint encode task. One task can hold up to this
/// many records of up to [`MAX_RECORD_BYTES`] each.
const CHECKPOINT_CHUNK_ENTITIES: usize = 128;

/// Compact export record: a full event or a transform-only patch.
pub(crate) enum ExportItem {
    /// A full timeline event.
    Full(Box<Event>),
    /// A transform/parent/model-state patch without a full `ComponentMap`.
    TransformPatch(Box<crate::state::TransformPatch>),
}

impl ExportItem {
    /// Event time in milliseconds.
    pub(crate) fn t_ms(&self) -> u64 {
        match self {
            Self::Full(event) => event.t_ms(),
            Self::TransformPatch(patch) => patch.t_ms,
        }
    }

    /// Contiguous event sequence number.
    pub(crate) fn seq(&self) -> u64 {
        match self {
            Self::Full(event) => event.seq(),
            Self::TransformPatch(patch) => patch.seq,
        }
    }

    /// Shard route for the record.
    pub(crate) fn aux_kind(&self) -> AuxKind {
        match self {
            Self::Full(event) => match event.as_ref() {
                Event::Chat(_) => AuxKind::Chat,
                Event::Stat(_) => AuxKind::Stats,
                _ => AuxKind::Timeline,
            },
            Self::TransformPatch(_) => AuxKind::Timeline,
        }
    }
}

/// Shard route for one encoded record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuxKind {
    /// Main timeline shard.
    Timeline,
    /// Chat auxiliary shard.
    Chat,
    /// Stats auxiliary shard.
    Stats,
}

/// Byte range of one `\n`-terminated record inside a chunk buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ByteRange {
    /// Start offset of the record, at the first byte.
    pub(crate) start: usize,
    /// End offset of the record, including the trailing newline.
    pub(crate) end: usize,
}

/// Location of one encoded event inside its chunk buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EventRange {
    /// Event time in milliseconds.
    pub(crate) t_ms: u64,
    /// Contiguous event sequence number.
    pub(crate) seq: u64,
    /// Shard route for the record.
    pub(crate) kind: AuxKind,
    /// Byte range of the `\n`-terminated record.
    pub(crate) span: ByteRange,
}

/// One `\n`-terminated JSONL buffer of encoded events plus its endpoints.
#[derive(Debug)]
pub(crate) struct EncodedEventChunk {
    /// Contiguous JSONL bytes, every record terminated by `\n`.
    pub(crate) buffer: Vec<u8>,
    /// True when the chunk holds any chat or stat record.
    pub(crate) has_aux: bool,
    /// First record time in milliseconds.
    pub(crate) first_t_ms: u64,
    /// First record sequence number.
    pub(crate) first_seq: u64,
    /// Last record time in milliseconds.
    pub(crate) last_t_ms: u64,
    /// Last record sequence number.
    pub(crate) last_seq: u64,
    /// Per-record locations into `buffer`.
    pub(crate) events: Vec<EventRange>,
}

/// One `\n`-terminated JSONL buffer of encoded checkpoint records.
#[derive(Debug)]
pub(crate) struct EncodedCheckpointChunk {
    /// Contiguous JSONL bytes, every record terminated by `\n`.
    pub(crate) buffer: Vec<u8>,
    /// Per-record locations into `buffer`.
    pub(crate) ranges: Vec<ByteRange>,
}

/// Serializable `set` view for [`ExportItem::TransformPatch`].
///
/// Field order and renames mirror [`ComponentMap`]: `transform`, `parent`,
/// then `modelState`, so output matches a patch event whose `set` holds only
/// these components.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TransformSetSer<'a> {
    /// Updated transform component when changed or sampled.
    #[serde(skip_serializing_if = "Option::is_none")]
    transform: Option<&'a crate::contract::TransformComponent>,
    /// Updated parent component when changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    parent: Option<&'a crate::contract::ParentComponent>,
    /// Updated model state component when changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    model_state: Option<&'a crate::contract::ModelStateComponent>,
}

/// Serializable `entity.patch` view for [`ExportItem::TransformPatch`].
///
/// Field order mirrors `PatchEvent`, preceded by the `kind` tag: `kind`, `tMs`,
/// `seq`, `source`, `entity`, `set`, `clear`, producing byte-identical JSON.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TransformPatchSer<'a> {
    /// Event kind string.
    kind: &'static str,
    /// Event time in milliseconds.
    #[serde(rename = "tMs")]
    t_ms: u64,
    /// Contiguous event sequence number.
    seq: u64,
    /// Demo record provenance.
    source: &'a crate::contract::EventSource,
    /// Patched lifetime key.
    entity: EntityKey,
    /// Whole-component replacements.
    set: TransformSetSer<'a>,
    /// Deleted component names; always empty for transform patches.
    clear: [&'static str; 0],
}

/// One checkpoint record borrowed from the world snapshot.
#[derive(Serialize)]
struct CheckpointRecordRef<'a> {
    /// Lifetime key in `network:generation` form.
    entity: EntityKey,
    /// Borrowed component state at the checkpoint.
    components: &'a ComponentMap,
}

/// Encode export items in parallel into one flat buffer per 512-item chunk.
///
/// Each chunk returns its contiguous JSONL bytes plus per-record locations;
/// `start..end` ranges include the trailing `\n`. No per-event `Vec<u8>`
/// is allocated.
///
/// [`ExportItem::TransformPatch`] serializes through [`TransformPatchSer`],
/// which is byte-identical to the equivalent `Event::Patch` record.
pub(crate) fn encode_events_parallel(
    items: &[ExportItem],
) -> Result<Vec<EncodedEventChunk>, ReplayError> {
    use rayon::prelude::*;
    items
        .par_chunks(EVENT_CHUNK_ITEMS)
        .map(|chunk| {
            let mut buffer = Vec::new();
            let mut events = Vec::with_capacity(chunk.len());
            let mut has_aux = false;
            for item in chunk {
                let start = buffer.len();
                match item {
                    ExportItem::Full(event) => {
                        serde_json::to_writer(&mut buffer, event.as_ref()).map_err(|source| {
                            ReplayError::Pipeline(PipelineError::Encode {
                                what: "event",
                                source,
                            })
                        })?;
                    }
                    ExportItem::TransformPatch(patch) => {
                        let record = TransformPatchSer {
                            kind: "entity.patch",
                            t_ms: patch.t_ms,
                            seq: patch.seq,
                            source: &patch.source,
                            entity: patch.entity,
                            set: TransformSetSer {
                                transform: patch.transform.as_ref(),
                                parent: patch.parent.as_ref(),
                                model_state: patch.model_state.as_ref(),
                            },
                            clear: [],
                        };
                        serde_json::to_writer(&mut buffer, &record).map_err(|source| {
                            ReplayError::Pipeline(PipelineError::Encode {
                                what: "event",
                                source,
                            })
                        })?;
                    }
                }
                buffer.push(b'\n');
                let end = buffer.len();
                if end - start - 1 > MAX_RECORD_BYTES {
                    return Err(
                        ArchiveError::new("event record", "exceeds the record byte limit")
                            .value(format!("seq {}, tMs {}", item.seq(), item.t_ms()))
                            .max(MAX_RECORD_BYTES as u64)
                            .into(),
                    );
                }
                let kind = item.aux_kind();
                has_aux |= kind != AuxKind::Timeline;
                events.push(EventRange {
                    t_ms: item.t_ms(),
                    seq: item.seq(),
                    kind,
                    span: ByteRange { start, end },
                });
            }
            let (first_t_ms, first_seq) = events
                .first()
                .map_or((0, 0), |first| (first.t_ms, first.seq));
            let (last_t_ms, last_seq) = events.last().map_or((0, 0), |last| (last.t_ms, last.seq));
            Ok(EncodedEventChunk {
                buffer,
                has_aux,
                first_t_ms,
                first_seq,
                last_t_ms,
                last_seq,
                events,
            })
        })
        .collect()
}

/// Encode checkpoint records into one flat buffer per 128-entity chunk.
///
/// Serializes `CheckpointRecordRef` views directly against the snapshot arcs,
/// so no `ComponentMap` is cloned and no per-record `Vec<u8>` is allocated.
/// Each `start..end` range includes the trailing `\n`. `checkpoint_index` names
/// the checkpoint in a record size error.
pub(crate) fn encode_checkpoint_parallel(
    records: &[(EntityKey, Arc<ComponentMap>)],
    checkpoint_index: usize,
) -> Result<Vec<EncodedCheckpointChunk>, ReplayError> {
    use rayon::prelude::*;
    records
        .par_chunks(CHECKPOINT_CHUNK_ENTITIES)
        .map(|chunk| {
            let mut buffer = Vec::new();
            let mut ranges = Vec::with_capacity(chunk.len());
            for (entity, components) in chunk {
                let start = buffer.len();
                let record = CheckpointRecordRef {
                    entity: *entity,
                    components: components.as_ref(),
                };
                serde_json::to_writer(&mut buffer, &record).map_err(|source| {
                    ReplayError::Pipeline(PipelineError::Encode {
                        what: "checkpoint",
                        source,
                    })
                })?;
                buffer.push(b'\n');
                let end = buffer.len();
                if end - start - 1 > MAX_RECORD_BYTES {
                    return Err(ArchiveError::new(
                        "checkpoint record",
                        "exceeds the record byte limit",
                    )
                    .value(format!("checkpoint {checkpoint_index}, entity {entity}"))
                    .max(MAX_RECORD_BYTES as u64)
                    .into());
                }
                ranges.push(ByteRange { start, end });
            }
            Ok(EncodedCheckpointChunk { buffer, ranges })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::Event;
    use crate::state::TransformPatch;

    fn transform() -> serde_json::Value {
        serde_json::json!({
            "position": [1.0, 2.0, 3.0],
            "rotation": [0.0, 0.0, 0.0],
            "space": "world",
            "positionSource": "entity-position",
            "rotationSource": "entity-position",
            "segment": 5,
            "discontinuity": false
        })
    }

    fn parent() -> serde_json::Value {
        serde_json::json!({"networkId": "8", "entity": "8:1", "bone": 2})
    }

    fn model_state() -> serde_json::Value {
        serde_json::json!({
            "waterLevel": 0.0,
            "lookDir": [0.0, 0.0, 1.0],
            "flags": 0,
            "poseType": 1,
            "velocity": [0.0, 0.0, 0.0],
            "ladderType": 0
        })
    }

    /// Assert that the transform patch view encodes like the patch event.
    fn assert_patch_bytes(set: &serde_json::Value) {
        let text = serde_json::json!({
            "tMs": 12, "seq": 3, "kind": "entity.patch",
            "source": {"record": 1, "offset": 2, "rawType": 4, "subEvent": 0},
            "entity": "7:0",
            "set": set,
            "clear": []
        });
        let event: Event = serde_json::from_value(text).expect("patch decodes");
        let Event::Patch(body) = event else {
            panic!("expected patch event");
        };
        let patch = TransformPatch {
            t_ms: body.t_ms,
            seq: body.seq,
            source: body.source.clone().expect("patch source present"),
            entity: body.entity,
            transform: body.set.transform.clone(),
            parent: body.set.parent.clone(),
            model_state: body.set.model_state.clone(),
        };
        let item = ExportItem::TransformPatch(Box::new(patch));
        let expected = serde_json::to_vec(&Event::Patch(body)).expect("event encodes");
        let chunks = encode_events_parallel(std::slice::from_ref(&item)).expect("patch encodes");
        let buffer = &chunks[0].buffer;
        assert_eq!(&buffer[..buffer.len() - 1], expected.as_slice());
    }

    #[test]
    fn transform_patch_ser_matches_patch_event_for_every_subset() {
        assert_patch_bytes(&serde_json::json!({
            "transform": transform(),
            "parent": parent(),
            "modelState": model_state()
        }));
        assert_patch_bytes(&serde_json::json!({"transform": transform()}));
        assert_patch_bytes(&serde_json::json!({"parent": parent()}));
        assert_patch_bytes(&serde_json::json!({"modelState": model_state()}));
        assert_patch_bytes(&serde_json::json!({"transform": transform(), "parent": parent()}));
        assert_patch_bytes(
            &serde_json::json!({"transform": transform(), "modelState": model_state()}),
        );
        assert_patch_bytes(&serde_json::json!({"parent": parent(), "modelState": model_state()}));
    }

    #[test]
    fn oversized_record_error_names_the_sequence() {
        let body = "x".repeat(MAX_RECORD_BYTES + 1);
        let text = serde_json::json!({
            "tMs": 0, "seq": 77, "kind": "chat.message", "channel": 0,
            "sender": {"steamId": null, "name": null}, "text": body
        });
        let event: Event = serde_json::from_value(text).expect("chat decodes");
        let item = ExportItem::Full(Box::new(event));
        let error = encode_events_parallel(std::slice::from_ref(&item))
            .expect_err("oversized record must fail");
        let text = error.to_string();
        assert!(
            text.contains("record byte limit") && text.contains("seq 77"),
            "the error names the sequence and the limit: {text}"
        );
    }
}
