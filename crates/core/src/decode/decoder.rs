//! Packet decoder bound to one container header.
//!
//! [`Decoder`] decodes record bodies into observations. [`Decoder::decode_slices_chunked`]
//! decodes a record batch in parallel and merges the coverage of every worker.
use super::diagnostics::{DecodeCoverage, DecoderSession};
use super::entity::{decode_entities, entity_clear_list};
use super::messages::{
    decode_console, decode_convar, decode_effect, decode_flags, decode_group, decode_position,
    decode_remove, decode_rpc, decode_sync, decode_tick, decode_token,
};
use super::observation::{EntityUpdate, Observation, ObservationBody, StatPayload};
use super::packet::PacketType;
use super::voice::{VoiceError, VoiceSink, decode_voice};
use crate::contract::EventSource;
use crate::demo::{Header, RecordRef, RecordSlice};
use crate::wire::{WireError, WireReader};
use rayon::prelude::*;
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Pinned schema revision. The source is not recorded.
pub(crate) const SCHEMA_REVISION: &str = "be1443dc3f34a8639de20485717270317fd3e157";

/// Records decoded per parallel worker chunk.
const RECORDS_PER_CHUNK: usize = 8_192;

/// Offset of a record body from the record start: prefix (13 bytes) and type (1 byte).
const RECORD_BODY_OFFSET: u64 = 14;

/// Work units allowed per record body byte.
///
/// The wire reader charges a small number of work units for each field it
/// parses, and every field consumes at least one body byte. A body of `n` bytes
/// therefore needs fewer than `4 * n` units. Scaling the budget with the body
/// keeps the work limit finite while it lets a collection of up to
/// `MAX_COLLECTION` members decode.
const WORK_PER_BODY_BYTE: usize = 4;

/// Work budget of one record body: the default reader budget, raised to
/// [`WORK_PER_BODY_BYTE`] units per byte for a large body. A small body keeps
/// the default, so a valid record is never cut short (a cut record is skipped
/// as a decode-failure gap, which would lose data without an error).
fn record_work_budget(body_len: usize) -> u32 {
    let scaled = u32::try_from(body_len.saturating_mul(WORK_PER_BODY_BYTE)).unwrap_or(u32::MAX);
    scaled.max(crate::wire::DEFAULT_WORK_BUDGET)
}

/// Failure while decoding one record or preparing a decoder.
///
/// The type is public and opaque; it is re-exported as
/// [`demo_parser_core::DecodeError`](crate::DecodeError).
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum DecodeError {
    /// Malformed wire payload.
    #[error(transparent)]
    Wire(#[from] WireError),
    /// Voice output directory could not be created.
    #[error("cannot create voice output directory {}", path.display())]
    VoiceDir {
        /// Directory that could not be created.
        path: PathBuf,
        /// Underlying failure.
        #[source]
        source: std::io::Error,
    },
    /// Voice export file could not be written.
    #[error(transparent)]
    Voice(#[from] VoiceError),
}

/// Packet decoder bound to one container header.
#[derive(Debug)]
pub(crate) struct Decoder {
    session: DecoderSession,
    voice: Option<VoiceSink>,
}

/// Borrow a record body, reporting the record offset on out-of-range slices.
fn slice_body<'d>(data: &'d [u8], slice: &RecordSlice) -> Result<&'d [u8], DecodeError> {
    data.get(slice.body_start..slice.body_end).ok_or_else(|| {
        DecodeError::Wire(WireError {
            reason: "record slice out of bounds".to_owned(),
            offset: slice.offset,
            raw_type: Some(slice.raw_type),
        })
    })
}

/// Identity and body of one record for the packet dispatch.
#[derive(Debug, Clone, Copy)]
struct RecordInput<'a> {
    ordinal: u64,
    offset: u64,
    t_ms: u64,
    raw: u8,
    body: &'a [u8],
}

impl RecordInput<'_> {
    /// Diagnostic source of the record. The normalizer assigns the sub-event ordinal.
    fn source(self) -> EventSource {
        EventSource {
            record: self.ordinal,
            offset: self.offset,
            raw_type: self.raw,
            sub_event: 0,
        }
    }
}

impl Decoder {
    /// Create a decoder for `header`, exporting voice bodies into `voice_dir` when set.
    ///
    /// # Errors
    ///
    /// Returns [`DecodeError::VoiceDir`] when the voice directory cannot be created.
    pub(crate) fn new(header: Header, voice_dir: Option<&Path>) -> Result<Self, DecodeError> {
        let voice = match voice_dir {
            Some(dir) => Some(VoiceSink::new(dir).map_err(|source| DecodeError::VoiceDir {
                path: dir.to_path_buf(),
                source,
            })?),
            None => None,
        };
        Ok(Self {
            session: DecoderSession::new(header),
            voice,
        })
    }

    /// Decode one borrowed record view.
    ///
    /// # Errors
    ///
    /// Returns [`DecodeError::Wire`] on malformed wire bytes, or
    /// [`DecodeError::Voice`] when a voice body cannot be exported.
    pub(crate) fn decode_record(
        &mut self,
        record: &RecordRef<'_>,
    ) -> Result<Vec<Observation>, DecodeError> {
        let mut out = Vec::new();
        let mut stats = Vec::new();
        self.decode_inner_into(
            RecordInput {
                ordinal: record.ordinal,
                offset: record.offset,
                t_ms: record.t_ms,
                raw: record.raw_type,
                body: record.body,
            },
            &mut out,
            &mut stats,
        )?;
        Ok(out)
    }

    /// Coverage snapshot; the returned value is independent of later decoding.
    #[must_use]
    pub(crate) fn coverage(&self) -> DecodeCoverage {
        self.session.coverage()
    }

    /// Decode borrowed record slices into per-chunk observation vectors.
    ///
    /// A malformed record body of a known packet type is skipped: its partial
    /// observations are discarded, and the session records a
    /// [`GapKind::DecodeFailure`](super::diagnostics::GapKind::DecodeFailure)
    /// gap and a warning with the record type, offset, and reason. Unknown
    /// packet types are skipped without a gap.
    ///
    /// # Errors
    ///
    /// Returns [`DecodeError::Wire`] when a record slice lies outside `data`,
    /// or [`DecodeError::Voice`] when the voice export cannot write.
    /// [`DecodeError::VoiceDir`] comes only from [`Decoder::new`].
    pub(crate) fn decode_slices_chunked(
        &mut self,
        data: &[u8],
        slices: &[RecordSlice],
    ) -> Result<Vec<Vec<Observation>>, DecodeError> {
        if self.voice.is_some() {
            // Voice export appends record bodies to per-speaker files, so the
            // records must stay in one ordered chunk.
            if slices.is_empty() {
                return Ok(Vec::new());
            }
            let mut out = Vec::new();
            let mut stats = Vec::new();
            for slice in slices {
                let body = slice_body(data, slice)?;
                let before = out.len();
                let result = self.decode_inner_into(
                    RecordInput {
                        ordinal: slice.ordinal,
                        offset: slice.offset,
                        t_ms: slice.t_ms,
                        raw: slice.raw_type,
                        body,
                    },
                    &mut out,
                    &mut stats,
                );
                if let Err(DecodeError::Wire(error)) = result {
                    out.truncate(before);
                    self.session.decode_failure(
                        slice.t_ms,
                        slice.raw_type,
                        slice.offset,
                        error.offset,
                        &error.reason,
                    );
                } else {
                    result?;
                }
            }
            return Ok(vec![out]);
        }
        let header = self.session.header();
        let results: Result<Vec<(DecoderSession, Vec<Observation>)>, DecodeError> = slices
            .par_chunks(RECORDS_PER_CHUNK)
            .map(|chunk| {
                let mut worker = Decoder::new(header.clone(), None)?;
                let mut stats = Vec::new();
                let mut out = Vec::with_capacity(RECORDS_PER_CHUNK);
                for slice in chunk {
                    let body = slice_body(data, slice)?;
                    let before = out.len();
                    let result = worker.decode_inner_into(
                        RecordInput {
                            ordinal: slice.ordinal,
                            offset: slice.offset,
                            t_ms: slice.t_ms,
                            raw: slice.raw_type,
                            body,
                        },
                        &mut out,
                        &mut stats,
                    );
                    if let Err(DecodeError::Wire(error)) = result {
                        out.truncate(before);
                        worker.session.decode_failure(
                            slice.t_ms,
                            slice.raw_type,
                            slice.offset,
                            error.offset,
                            &error.reason,
                        );
                    } else {
                        result?;
                    }
                }
                Ok((worker.session, out))
            })
            .collect();
        let results = results?;
        let mut chunks = Vec::with_capacity(results.len());
        for (session, obs) in results {
            self.session.merge(&session);
            chunks.push(obs);
        }
        Ok(chunks)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "packet dispatch table: one flat arm per packet type; shared logic lives in push_entities and push_rpc"
    )]
    fn decode_inner_into(
        &mut self,
        input: RecordInput<'_>,
        out: &mut Vec<Observation>,
        stats: &mut Vec<StatPayload>,
    ) -> Result<(), DecodeError> {
        self.session.count_packet(input.raw);
        let Ok(kind) = PacketType::try_from(input.raw) else {
            return Ok(());
        };
        let mut reader = WireReader::new(input.body)
            .with_offset(input.offset + RECORD_BODY_OFFSET)
            .with_raw_type(input.raw)
            .with_zero_terminated(kind.is_zero_terminated())
            .with_max_work(record_work_budget(input.body.len()));
        stats.clear();
        match kind {
            PacketType::Entities => self.push_entities(input, &mut reader, out, stats)?,
            PacketType::Remove => {
                let (network, mode) = decode_remove(&mut reader)?;
                out.push(Observation {
                    t_ms: input.t_ms,
                    source: input.source(),
                    body: ObservationBody::Remove { network, mode },
                });
            }
            PacketType::Rpc => self.push_rpc(input, &mut reader, out, stats)?,
            PacketType::Position => {
                let (network, sample) =
                    decode_position(&mut self.session, &mut reader, input.t_ms)?;
                out.push(Observation {
                    t_ms: input.t_ms,
                    source: input.source(),
                    body: ObservationBody::Position { network, sample },
                });
            }
            PacketType::Console => {
                if let Some(chat) = decode_console(&mut self.session, &mut reader)? {
                    out.push(Observation {
                        t_ms: input.t_ms,
                        source: input.source(),
                        body: ObservationBody::Chat(chat),
                    });
                }
            }
            PacketType::Group => {
                let payload = decode_group(&mut reader)?;
                out.push(Observation {
                    t_ms: input.t_ms,
                    source: input.source(),
                    body: ObservationBody::Group(payload),
                });
            }
            PacketType::Token => {
                let payload = decode_token(&mut reader)?;
                out.push(Observation {
                    t_ms: input.t_ms,
                    source: input.source(),
                    body: ObservationBody::Token(payload),
                });
            }
            PacketType::Effect => {
                let payload = decode_effect(&mut self.session, &mut reader)?;
                out.push(Observation {
                    t_ms: input.t_ms,
                    source: input.source(),
                    body: ObservationBody::Effect(payload),
                });
            }
            PacketType::Voice => {
                let payload = decode_voice(
                    self.voice.as_mut(),
                    &mut reader,
                    input.ordinal,
                    input.t_ms,
                    input.body,
                )?;
                out.push(Observation {
                    t_ms: input.t_ms,
                    source: input.source(),
                    body: ObservationBody::Voice(payload),
                });
            }
            PacketType::Flags => {
                let payload = decode_flags(&mut reader)?;
                out.push(Observation {
                    t_ms: input.t_ms,
                    source: input.source(),
                    body: ObservationBody::Flags(payload),
                });
            }
            PacketType::Convar => {
                let payload = decode_convar(&mut reader)?;
                out.push(Observation {
                    t_ms: input.t_ms,
                    source: input.source(),
                    body: ObservationBody::Convar(payload),
                });
            }
            PacketType::Sync => {
                let payload = decode_sync(&mut self.session, &mut reader)?;
                out.push(Observation {
                    t_ms: input.t_ms,
                    source: input.source(),
                    body: ObservationBody::Sync(payload),
                });
            }
            PacketType::Tick => {
                let payload = decode_tick(&mut self.session, &mut reader, input.t_ms)?;
                if payload.position.is_some()
                    || payload.model_state.is_some()
                    || payload.parent.is_some()
                {
                    out.push(Observation {
                        t_ms: input.t_ms,
                        source: input.source(),
                        body: ObservationBody::Tick(payload),
                    });
                }
            }
        }
        for stat in stats.drain(..) {
            self.session.note_stat();
            out.push(Observation {
                t_ms: input.t_ms,
                source: input.source(),
                body: ObservationBody::Stat(stat),
            });
        }
        Ok(())
    }

    fn push_entities(
        &mut self,
        input: RecordInput<'_>,
        reader: &mut WireReader<'_>,
        out: &mut Vec<Observation>,
        stats: &mut Vec<StatPayload>,
    ) -> Result<(), DecodeError> {
        let parts = decode_entities(&mut self.session, reader, input.t_ms)?;
        let clear = entity_clear_list(&parts.components);
        let network = parts.uid;
        out.push(Observation {
            t_ms: input.t_ms,
            source: input.source(),
            body: ObservationBody::Entity(EntityUpdate {
                network,
                components: Some(Box::new(parts.components)),
                clear,
                inventory_update: None,
            }),
        });
        stats.extend(parts.stats);
        Ok(())
    }

    fn push_rpc(
        &mut self,
        input: RecordInput<'_>,
        reader: &mut WireReader<'_>,
        out: &mut Vec<Observation>,
        stats: &mut Vec<StatPayload>,
    ) -> Result<(), DecodeError> {
        let outcome = decode_rpc(&mut self.session, reader, input.t_ms)?;
        stats.extend(outcome.stats);
        if let Some(primary) = outcome.primary {
            let network = NonZeroU64::new(primary.target).ok_or_else(|| {
                DecodeError::Wire(WireError {
                    reason: "invalid network ID".to_owned(),
                    offset: reader.offset(),
                    raw_type: Some(input.raw),
                })
            })?;
            out.push(Observation {
                t_ms: input.t_ms,
                source: input.source(),
                body: ObservationBody::Entity(EntityUpdate {
                    network,
                    components: None,
                    clear: Vec::new(),
                    inventory_update: Some(primary.update),
                }),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
