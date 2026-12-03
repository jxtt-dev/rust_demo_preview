//! Kept-window copy and the baseline burst.
//!
//! # Synthetic baseline
//!
//! A trim that starts after zero must show the world as it was at `start_ms`.
//! The baseline burst re-writes the pre-window state at `t = 0`, in this order:
//!
//! 1. Every pre-window convar dump (`165`), verbatim.
//! 2. Every pre-window entity delta (`145`), inventory RPC (`149`), and the
//!    last position (`150`) of a network that is still live at `start_ms`, in
//!    recorded order.
//! 3. The last pre-window flags (`163`) and sync (`168`) packet of each live
//!    network.
//!
//! Every delta of an entity is replayed, not only its last one, so a partial
//! delta chain rebuilds the entity. Position, flags, and sync are absolute
//! samples: each packet holds the full value for its fields, so only the last
//! one matters. The last position is replayed at its recorded point in the
//! delta chain, so a later delta still wins rotation and parent while the
//! position sample keeps the position. A removal (`146`) starts a new lifetime
//! for its network, so an entity removed before the start does not appear and a
//! reused network ID does not replay the earlier lifetime.
//!
//! Packets that are not state (chat, stats, effects, voice, console commands,
//! group and connection tokens) are not replayed. A recorder tick (`155`) is
//! state, but it is not replayed: its transform, model state, and parent apply
//! to the recorder only, and the replayed `145` and `150` packets already hold
//! the recorder state. A tick-only entity therefore does not appear, and an
//! effect or chat line from before the window is not repeated.
//!
//! The burst holds every kept delta and one sample per live network, so its
//! size grows with the pre-window delta count. It never drops state to meet a
//! byte limit.
//!
//! The `simple` style replays only the convar dumps and never decodes a
//! pre-window packet.

use std::io::Write;
use std::path::Path;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::decode::{Decoder, ObservationBody};
use crate::demo::{DemoReader, Header, RecordRef};
use crate::state::{DiscardSink, Normalizer};

use super::window::Window;
use super::{TrimError, TrimRequest, TrimStyle};

/// Raw packet types whose pre-window state is replayed in the synthetic baseline.
const STATE_PACKET_TYPES: [u8; 5] = [145, 149, 150, 163, 168];
/// Raw type of an entity removal packet.
const REMOVE_PACKET_TYPE: u8 = 146;
/// Raw type of a console-variable dump.
const CONVAR_PACKET_TYPE: u8 = 165;
/// Record frame bytes around the packet: zero, size, time, packet, zero.
const FRAME_OVERHEAD: u64 = 14;

/// One pre-window state packet and the network it updates.
struct StatePacket {
    network: u64,
    packet: Vec<u8>,
}

/// Pre-window state of one network since its last removal.
#[derive(Default)]
struct NetworkState {
    /// `deltas` slots of this lifetime, in recorded order.
    slots: Vec<usize>,
    /// Slot of the last position (`150`) packet, when one was seen.
    position_slot: Option<usize>,
    flags: Option<Vec<u8>>,
    sync: Option<Vec<u8>>,
}

/// Working state for the kept-window copy pass.
pub(super) struct CopyPass<'a> {
    style: TrimStyle,
    start: u64,
    effective_end: u64,
    decoder: Decoder,
    normalizer: Normalizer,
    sink: DiscardSink,
    convars: Vec<Vec<u8>>,
    /// Delta, inventory, and position packets in recorded order; a removed
    /// lifetime clears its slots, so each packet is freed once.
    deltas: Vec<Option<StatePacket>>,
    /// Current lifetime state of each network.
    networks: FxHashMap<u64, NetworkState>,
    /// Convar dumps, burst packets, and burst bytes written at `t = 0`.
    pub(super) baseline_counts: (usize, usize, u64),
    pub(super) kept: u64,
    baseline_done: bool,
    progress: Option<&'a mut dyn FnMut(f64, u64, u64)>,
}

impl<'a> CopyPass<'a> {
    /// Stage the decoders and the empty baseline state for one copy pass.
    pub(super) fn new(
        header: Header,
        request: TrimRequest<'_>,
        window: &Window,
        progress: Option<&'a mut dyn FnMut(f64, u64, u64)>,
    ) -> Result<Self, TrimError> {
        let normalizer = Normalizer::new(&header);
        let decoder = Decoder::new(header, None)?;
        Ok(Self {
            style: request.style,
            start: window.start,
            effective_end: window.effective_end,
            decoder,
            normalizer,
            sink: DiscardSink,
            convars: Vec::new(),
            deltas: Vec::new(),
            networks: FxHashMap::default(),
            baseline_counts: (0, 0, 0),
            kept: 0,
            baseline_done: false,
            progress,
        })
    }

    /// Track one pre-window packet for the baseline burst.
    ///
    /// A synthetic baseline replays the pre-window state, so a decode failure
    /// here stops the trim: the output would otherwise hold a partial world. A
    /// simple baseline ignores pre-window state and never decodes it.
    fn observe_pre_window(&mut self, record: &RecordRef<'_>) -> Result<(), TrimError> {
        if record.raw_type == CONVAR_PACKET_TYPE {
            self.convars.push(packet_of(record));
            return Ok(());
        }
        if self.style == TrimStyle::Simple
            || (record.raw_type != REMOVE_PACKET_TYPE
                && !STATE_PACKET_TYPES.contains(&record.raw_type))
        {
            return Ok(());
        }
        let observations = self.decoder.decode_record(record)?;
        // One record decodes to at most one network.
        let network = observations
            .iter()
            .find_map(|observation| observation_network(&observation.body));
        for observation in observations {
            self.normalizer.observe(observation, &mut self.sink)?;
        }
        let Some(network) = network else {
            return Ok(());
        };
        match record.raw_type {
            REMOVE_PACKET_TYPE => {
                if let Some(state) = self.networks.remove(&network) {
                    for slot in state.slots {
                        self.deltas[slot] = None;
                    }
                }
            }
            145 | 149 | 150 => {
                let slot = self.deltas.len();
                self.deltas.push(Some(StatePacket {
                    network,
                    packet: packet_of(record),
                }));
                let state = self.networks.entry(network).or_default();
                state.slots.push(slot);
                if record.raw_type == 150 {
                    // Only the last position sample is replayed. It keeps the
                    // recorded point in the delta chain, so a later delta still
                    // wins rotation and parent.
                    if let Some(previous) = state.position_slot.replace(slot) {
                        self.deltas[previous] = None;
                    }
                }
            }
            163 => self.networks.entry(network).or_default().flags = Some(packet_of(record)),
            168 => self.networks.entry(network).or_default().sync = Some(packet_of(record)),
            _ => {}
        }
        Ok(())
    }

    /// Write the baseline burst once, ahead of the first kept record.
    fn emit_baseline(&mut self, writer: &mut impl Write, output: &Path) -> Result<(), TrimError> {
        self.baseline_done = true;
        let mut kept = self.kept;
        let mut bytes = 0_u64;
        let mut convar_count = 0_usize;
        for packet in &self.convars {
            write_frame(writer, output, packet, 0)?;
            kept = kept.saturating_add(1);
            convar_count = convar_count.saturating_add(1);
            bytes = bytes.saturating_add(baseline_bytes(packet));
        }
        let mut burst = 0_usize;
        if self.style == TrimStyle::Synthetic && self.start > 0 {
            let live: FxHashSet<u64> = self.normalizer.world().networks().keys().copied().collect();
            for held in self.deltas.iter().flatten() {
                if !live.contains(&held.network) {
                    continue;
                }
                write_frame(writer, output, &held.packet, 0)?;
                kept = kept.saturating_add(1);
                burst = burst.saturating_add(1);
                bytes = bytes.saturating_add(baseline_bytes(&held.packet));
            }
            let mut networks: Vec<u64> = self
                .networks
                .keys()
                .copied()
                .filter(|network| live.contains(network))
                .collect();
            networks.sort_unstable();
            for network in networks {
                let Some(state) = self.networks.get(&network) else {
                    continue;
                };
                for packet in [state.flags.as_ref(), state.sync.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    write_frame(writer, output, packet, 0)?;
                    kept = kept.saturating_add(1);
                    burst = burst.saturating_add(1);
                    bytes = bytes.saturating_add(baseline_bytes(packet));
                }
            }
        }
        self.kept = kept;
        self.baseline_counts = (convar_count, burst, bytes);
        Ok(())
    }

    /// Copy kept records rebased to zero, with the baseline burst at `t = 0`.
    pub(super) fn run(
        &mut self,
        demo: &mut DemoReader,
        writer: &mut impl Write,
        output: &Path,
    ) -> Result<(), TrimError> {
        let mut body_buf = Vec::new();
        loop {
            let view = demo.next_record_into(&mut body_buf)?;
            let Some(record) = view else {
                break;
            };
            let fraction = progress_fraction(record.t_ms, self.effective_end);
            if let Some(report) = &mut self.progress {
                report(fraction, record.ordinal, record.t_ms);
            }
            if record.t_ms > self.effective_end {
                break;
            }
            if record.t_ms < self.start {
                self.observe_pre_window(&record)?;
                continue;
            }
            if !self.baseline_done {
                self.emit_baseline(writer, output)?;
            }
            // Record times are at most `effective_end`, which fits in i64 by `resolve_window`.
            let rebased = i64::try_from(record.t_ms - self.start)
                .expect("kept record times fit in i64 after rebasing");
            write_parts(writer, output, record.raw_type, record.body, rebased)?;
            self.kept = self.kept.saturating_add(1);
        }
        if !self.baseline_done {
            self.emit_baseline(writer, output)?;
        }
        Ok(())
    }
}

/// The network that one observation updates, when it names one.
fn observation_network(body: &ObservationBody) -> Option<u64> {
    match body {
        ObservationBody::Entity(update) => Some(update.network.get()),
        ObservationBody::Remove { network, .. } | ObservationBody::Position { network, .. } => {
            Some(network.get())
        }
        ObservationBody::Flags(payload) => Some(payload.target_id),
        ObservationBody::Sync(payload) => Some(payload.target_id),
        _ => None,
    }
}

/// Copy one record body with its raw type byte.
fn packet_of(record: &RecordRef<'_>) -> Vec<u8> {
    let mut packet = Vec::with_capacity(record.body.len().saturating_add(1));
    packet.push(record.raw_type);
    packet.extend_from_slice(record.body);
    packet
}

/// Bytes that one baseline frame adds to the output.
fn baseline_bytes(packet: &[u8]) -> u64 {
    u64::try_from(packet.len())
        .expect("a demo packet fits in u64")
        .saturating_add(FRAME_OVERHEAD)
}

/// Write one container record frame.
pub(super) fn write_frame(
    writer: &mut impl Write,
    output: &Path,
    packet: &[u8],
    t_ms: i64,
) -> Result<(), TrimError> {
    let (raw_type, body) = packet
        .split_first()
        .expect("a stored packet holds its type byte");
    write_parts(writer, output, *raw_type, body, t_ms)
}

/// Write one container record frame from its parts.
fn write_parts(
    writer: &mut impl Write,
    output: &Path,
    raw_type: u8,
    body: &[u8],
    t_ms: i64,
) -> Result<(), TrimError> {
    writer
        .write_all(&[0])
        .map_err(|source| TrimError::io(output, source))?;
    let size = u32::try_from(body.len().saturating_add(1))
        .expect("demo packets stay below MAX_PACKET_BYTES");
    writer
        .write_all(&size.to_le_bytes())
        .map_err(|source| TrimError::io(output, source))?;
    writer
        .write_all(&t_ms.to_le_bytes())
        .map_err(|source| TrimError::io(output, source))?;
    writer
        .write_all(&[raw_type])
        .map_err(|source| TrimError::io(output, source))?;
    writer
        .write_all(body)
        .map_err(|source| TrimError::io(output, source))?;
    writer
        .write_all(&[0])
        .map_err(|source| TrimError::io(output, source))?;
    Ok(())
}

/// Progress fraction of the accepted timeline reached by `t_ms`, including the
/// pre-window part.
#[expect(
    clippy::cast_precision_loss,
    reason = "millisecond timestamps below 2^53 convert exactly; the ratio needs no integer precision"
)]
fn progress_fraction(t_ms: u64, effective_end: u64) -> f64 {
    let done = t_ms.min(effective_end);
    (done as f64) / (effective_end as f64)
}
