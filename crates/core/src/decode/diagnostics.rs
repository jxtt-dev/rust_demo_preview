//! Decoder session counters, coverage, and gaps.
//!
//! Coverage gaps are the closed set [`GapKind`]; each gap keeps the first and
//! last time it was seen. Required unverified features are the markers in
//! [`REQUIRED_UNVERIFIED`]; the export adds a marker only when the decoder did
//! not record one of its `recorded_as` names. The fields and features that the
//! decoder skips are listed in `unsupported_fields`.
//!
//! | Coverage gap kind | Gap |
//! | --- | --- |
//! | `healthSentinel` | A positive-infinity health word means unknown health. |
//! | `parentLocalSpace` | The parent-local space is unverified. |
//! | `metabolism` | The changed-mask domain is unverified. |
//! | `tickParent` | A tick without a nonzero local-client ID cannot bind to a player. |
//! | `positionWithParent` | A position sample with an explicit parent has an unverified space. |
//! | `ownershipMissing` | An ownership property without reason or username is not a stat. |
//! | `decodeFailure` | A record body was malformed; the record was skipped. |
//!
//! | Required marker | Feature | Recorded as |
//! | --- | --- | --- |
//! | `BaseEntity.parentLocalSpace` | Parent-local coordinate space | Always a marker |
//! | `BuildingBlock.modelIdMeaning` | Nonzero building model-ID meaning | Always a marker |
//! | `Item.contentsProjection` | Nested inventory container decoded for stats only, not as a component | `Item.contentsProjection` |
//! | `KeyLock.code` | Key lock code | `Entity.field11` |
//! | `PlayerMetabolism.changedMaskSemantics` | Metabolism changed-mask domain | Always a marker |
//! | `RPCMessage.otherOwnershipMethods` | RPC ownership methods | `RPCMessage.method{N}` |
use crate::contract::{CoverageGapKind, PacketCoverage, PacketStatus};
use crate::demo::Header;
use crate::limits::{MAX_DIAGNOSTIC_FIELDS, MAX_UNKNOWN_PREFABS};
use crate::wire::{WireError, WireReader, WireType};
use std::collections::{BTreeMap, BTreeSet};

use super::packet::PacketType;

/// Required unverified feature: coverage marker, warning label, and the names
/// that the decoder records instead of the marker.
pub(crate) struct RequiredUnverified {
    /// Marker written into `coverage.unsupportedFields` when absent.
    pub(crate) marker: &'static str,
    /// Short human label used in the coverage warning.
    pub(crate) label: &'static str,
    /// Exact names that the decoder records instead of the marker.
    pub(crate) recorded_as: &'static [&'static str],
    /// Name prefixes that the decoder records instead of the marker.
    pub(crate) prefix_as: &'static [&'static str],
}

impl RequiredUnverified {
    /// True when `name` is the marker, an exact alias, or a prefix alias.
    #[must_use]
    pub(crate) fn matches_recorded(&self, name: &str) -> bool {
        name == self.marker
            || self.recorded_as.contains(&name)
            || self.prefix_as.iter().any(|alias| name.starts_with(alias))
    }
}

/// Required unverified features.
pub(crate) const REQUIRED_UNVERIFIED: &[RequiredUnverified] = &[
    RequiredUnverified {
        marker: "BaseEntity.parentLocalSpace",
        label: "parent-local coordinate space",
        recorded_as: &[],
        prefix_as: &[],
    },
    RequiredUnverified {
        marker: "BuildingBlock.modelIdMeaning",
        label: "nonzero building model-ID meaning",
        recorded_as: &[],
        prefix_as: &[],
    },
    RequiredUnverified {
        marker: "Item.contentsProjection",
        label: "nested inventory projection",
        recorded_as: &["Item.contentsProjection"],
        prefix_as: &[],
    },
    RequiredUnverified {
        marker: "KeyLock.code",
        label: "key lock code",
        recorded_as: &["Entity.field11"],
        prefix_as: &[],
    },
    RequiredUnverified {
        marker: "PlayerMetabolism.changedMaskSemantics",
        label: "metabolism changed-mask domain",
        recorded_as: &[],
        prefix_as: &[],
    },
    RequiredUnverified {
        marker: "RPCMessage.otherOwnershipMethods",
        label: "RPC ownership methods",
        recorded_as: &[],
        prefix_as: &["RPCMessage.method"],
    },
];

/// Coverage gap with first and last timestamps.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Gap {
    /// Gap kind.
    pub(crate) kind: CoverageGapKind,
    /// First timestamp in milliseconds.
    pub(crate) from_ms: u64,
    /// Last timestamp in milliseconds.
    pub(crate) to_ms: u64,
    /// Gap detail text.
    pub(crate) detail: String,
}

/// Decoder coverage snapshot of one decode run.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DecodeCoverage {
    /// Per-raw-type counts.
    pub(crate) packets: Vec<PacketCoverage>,
    /// Sorted unknown prefab ids (capped).
    pub(crate) unknown_prefab_ids: Vec<u32>,
    /// Sorted unsupported field names (capped).
    pub(crate) unsupported_fields: Vec<String>,
    /// Sorted gaps.
    pub(crate) gaps: Vec<Gap>,
    /// Warning lines.
    pub(crate) warnings: Vec<String>,
}

/// Closed set of decoder coverage gaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum GapKind {
    /// Health sentinel recorded as unknown.
    HealthSentinel,
    /// Base entity space is unverified.
    ParentLocalSpace,
    /// Metabolism mask rules are unverified.
    Metabolism,
    /// Tick without a bound recorder identity.
    TickParent,
    /// Explicit parent on a position sample.
    PositionWithParent,
    /// Ownership without reason or username.
    OwnershipMissing,
    /// A malformed record body was skipped.
    DecodeFailure,
}

impl GapKind {
    /// Contract kind written into the archive coverage.
    #[must_use]
    pub(crate) fn coverage_kind(self) -> CoverageGapKind {
        match self {
            Self::HealthSentinel => CoverageGapKind::HealthSentinel,
            Self::ParentLocalSpace => CoverageGapKind::ParentLocalSpace,
            Self::Metabolism => CoverageGapKind::Metabolism,
            Self::TickParent => CoverageGapKind::TickParent,
            Self::PositionWithParent => CoverageGapKind::PositionWithParent,
            Self::OwnershipMissing => CoverageGapKind::OwnershipMissing,
            Self::DecodeFailure => CoverageGapKind::DecodeFailure,
        }
    }

    /// Stable detail text for coverage output.
    #[must_use]
    pub(crate) fn detail(self) -> &'static str {
        match self {
            Self::HealthSentinel => {
                "Health positive-infinity sentinel recorded; represented as unknown"
            }
            Self::ParentLocalSpace => {
                "BaseEntity coordinate space is unverified; parent-local conversion is not inferred"
            }
            Self::Metabolism => {
                "PlayerMetabolism changed-mask domain rules are unverified; only explicit fields are projected"
            }
            Self::TickParent => "Unbound PlayerTick: header has no nonzero local-client ID",
            Self::PositionWithParent => {
                "EntityPosition with explicit parent: coordinate space is unverified"
            }
            Self::OwnershipMissing => {
                "Ownership property lacks explicit reason/username; no stat observation was emitted"
            }
            Self::DecodeFailure => {
                "Malformed record body skipped; the warning names the record type, offset, and reason"
            }
        }
    }
}

/// Counter and coverage state for one decode run.
///
/// A [`Decoder`](super::Decoder) owns one session. Each parallel worker owns its
/// own session, and the parent merges the workers with [`Self::merge`].
#[derive(Debug)]
pub(crate) struct DecoderSession {
    /// Container header of this decode run.
    header: Header,
    /// Record count per raw type.
    counts: [u64; 256],
    /// Names of unsupported payload fields.
    unsupported: BTreeSet<String>,
    /// True when the cap hid a further unsupported field name.
    field_overflow: bool,
    /// First and last time and the detail text per gap kind.
    gaps: BTreeMap<GapKind, (u64, u64, String)>,
    /// True when an entity message carried a reserved prefix word.
    prefix_seen: bool,
    /// Distinct unknown prefab IDs.
    unknown_prefabs: BTreeSet<u32>,
    /// Total unknown prefab observations.
    unknown_prefab_count: u64,
    /// Total ownership stat observations.
    stat_count: u64,
    /// Total decoded inventory container RPCs.
    inventory_rpc_count: u64,
    /// Warnings for skipped malformed records, bounded by
    /// [`MAX_DIAGNOSTIC_FIELDS`].
    decode_failures: Vec<String>,
    /// Total skipped malformed records.
    decode_failure_count: u64,
}

impl DecoderSession {
    /// Create an empty session for `header`.
    pub(crate) fn new(header: Header) -> Self {
        Self {
            header,
            counts: [0; 256],
            unsupported: BTreeSet::new(),
            field_overflow: false,
            gaps: BTreeMap::new(),
            prefix_seen: false,
            unknown_prefabs: BTreeSet::new(),
            unknown_prefab_count: 0,
            stat_count: 0,
            inventory_rpc_count: 0,
            decode_failures: Vec::new(),
            decode_failure_count: 0,
        }
    }

    /// Container header of this decode run.
    pub(crate) fn header(&self) -> &Header {
        &self.header
    }

    /// Count one record of `raw` type.
    pub(crate) fn count_packet(&mut self, raw: u8) {
        let count = &mut self.counts[usize::from(raw)];
        *count = count.saturating_add(1);
    }

    /// Record a payload field, skipped feature, method, or required feature
    /// that the decoder does not implement.
    pub(crate) fn note_unsupported(&mut self, name: &str) {
        if self.unsupported.contains(name) {
            return;
        }
        if self.unsupported.len() >= MAX_DIAGNOSTIC_FIELDS {
            self.field_overflow = true;
            return;
        }
        let inserted = self.unsupported.insert(name.to_owned());
        debug_assert!(inserted, "the name was just checked as absent");
    }

    /// Record an unsupported message field as `<message>.field<field>`.
    pub(crate) fn note_unsupported_field(&mut self, message: &str, field: u32) {
        self.note_unsupported(&format!("{message}.field{field}"));
    }

    /// Record an unsupported vector component as `<message>.component<field>`.
    pub(crate) fn note_unsupported_component(&mut self, message: &str, field: u32) {
        self.note_unsupported(&format!("{message}.component{field}"));
    }

    /// Record an unsupported field and skip its wire value.
    ///
    /// # Errors
    ///
    /// Returns [`WireError`] when the wire value cannot be skipped.
    pub(crate) fn skip_unsupported_field(
        &mut self,
        reader: &mut WireReader<'_>,
        message: &str,
        field: u32,
        wire: WireType,
    ) -> Result<(), WireError> {
        self.note_unsupported_field(message, field);
        reader.skip(wire)
    }

    /// Record an unsupported vector component and skip its wire value.
    ///
    /// # Errors
    ///
    /// Returns [`WireError`] when the wire value cannot be skipped.
    pub(crate) fn skip_unsupported_component(
        &mut self,
        reader: &mut WireReader<'_>,
        message: &str,
        field: u32,
        wire: WireType,
    ) -> Result<(), WireError> {
        self.note_unsupported_component(message, field);
        reader.skip(wire)
    }

    /// Record a coverage gap at `t_ms` with the stable detail text.
    pub(crate) fn gap(&mut self, t_ms: u64, kind: GapKind) {
        self.gap_with_detail(t_ms, kind, kind.detail().to_owned());
    }

    /// Record a coverage gap at `t_ms` with the given detail text.
    ///
    /// The first detail text for a kind stays when the gap repeats.
    pub(crate) fn gap_with_detail(&mut self, t_ms: u64, kind: GapKind, detail: String) {
        match self.gaps.get_mut(&kind) {
            Some(bounds) => {
                bounds.0 = bounds.0.min(t_ms);
                bounds.1 = bounds.1.max(t_ms);
            }
            None => {
                self.gaps.insert(kind, (t_ms, t_ms, detail));
            }
        }
    }

    /// Record a skipped malformed record with its type, record offset, failure
    /// offset, and reason.
    ///
    /// The gap is always recorded. The warning text is retained up to
    /// [`MAX_DIAGNOSTIC_FIELDS`] entries; further failures are counted only.
    pub(crate) fn decode_failure(
        &mut self,
        t_ms: u64,
        raw: u8,
        record_offset: u64,
        failure_offset: u64,
        reason: &str,
    ) {
        self.gap(t_ms, GapKind::DecodeFailure);
        self.decode_failure_count = self.decode_failure_count.saturating_add(1);
        if self.decode_failures.len() < MAX_DIAGNOSTIC_FIELDS {
            self.decode_failures.push(format!(
                "Record type {raw} at offset {record_offset} ({t_ms} ms) failed to decode at offset {failure_offset} and was skipped: {reason}"
            ));
        }
    }

    /// Record that an entity message carried a reserved prefix word.
    pub(crate) fn note_prefix(&mut self) {
        self.prefix_seen = true;
    }

    /// Record one unknown prefab observation.
    pub(crate) fn note_unknown_prefab(&mut self, prefab: u32) {
        self.unknown_prefab_count = self.unknown_prefab_count.saturating_add(1);
        if self.unknown_prefabs.len() < MAX_UNKNOWN_PREFABS {
            self.unknown_prefabs.insert(prefab);
        }
    }

    /// Count one emitted ownership stat.
    pub(crate) fn note_stat(&mut self) {
        self.stat_count = self.stat_count.saturating_add(1);
    }

    /// Count one decoded inventory container RPC.
    pub(crate) fn note_inventory_rpc(&mut self) {
        self.inventory_rpc_count = self.inventory_rpc_count.saturating_add(1);
    }

    /// Merge `other` into `self`, keeping every cap.
    pub(crate) fn merge(&mut self, other: &Self) {
        for (i, count) in other.counts.iter().enumerate() {
            self.counts[i] = self.counts[i].saturating_add(*count);
        }
        for name in &other.unsupported {
            self.note_unsupported(name);
        }
        if other.field_overflow {
            self.field_overflow = true;
        }
        for (kind, (from, to, detail)) in &other.gaps {
            match self.gaps.get_mut(kind) {
                Some(bounds) => {
                    bounds.0 = bounds.0.min(*from);
                    bounds.1 = bounds.1.max(*to);
                }
                None => {
                    self.gaps.insert(*kind, (*from, *to, detail.clone()));
                }
            }
        }
        if other.prefix_seen {
            self.prefix_seen = true;
        }
        self.unknown_prefab_count = self
            .unknown_prefab_count
            .saturating_add(other.unknown_prefab_count);
        for id in &other.unknown_prefabs {
            if self.unknown_prefabs.len() >= MAX_UNKNOWN_PREFABS {
                break;
            }
            self.unknown_prefabs.insert(*id);
        }
        self.stat_count = self.stat_count.saturating_add(other.stat_count);
        self.inventory_rpc_count = self
            .inventory_rpc_count
            .saturating_add(other.inventory_rpc_count);
        for warning in &other.decode_failures {
            if self.decode_failures.len() >= MAX_DIAGNOSTIC_FIELDS {
                break;
            }
            if !self.decode_failures.contains(warning) {
                self.decode_failures.push(warning.clone());
            }
        }
        self.decode_failure_count = self
            .decode_failure_count
            .saturating_add(other.decode_failure_count);
    }

    /// Coverage snapshot; the returned value is independent of later decoding.
    #[must_use]
    pub(crate) fn coverage(&self) -> DecodeCoverage {
        DecodeCoverage {
            packets: self.coverage_packets(),
            unknown_prefab_ids: self.unknown_prefabs.iter().copied().collect(),
            unsupported_fields: self
                .unsupported
                .iter()
                .map(AsRef::as_ref)
                .map(str::to_owned)
                .collect(),
            gaps: self.coverage_gaps(),
            warnings: self.coverage_warnings(),
        }
    }

    fn coverage_warnings(&self) -> Vec<String> {
        let mut warnings = vec![
            "Entity patches merge supplied component fields; a BasePlayer packet that omits inventory, metabolism, or model state clears it.".to_owned(),
            "PlayerTick observations are not bound to a player by the decoder; state binds them through the header local-client ID.".to_owned(),
            "Removal modes are raw; no death, destruction, or disconnect reason is inferred.".to_owned(),
            format!(
                "Ownership property observations={}; repeats are retained.",
                self.stat_count
            ),
            format!(
                "Inventory container RPC observations={}; state binds container roles by UID.",
                self.inventory_rpc_count
            ),
            format!(
                "Unknown prefab observations={}; at most {MAX_UNKNOWN_PREFABS} distinct IDs are retained.",
                self.unknown_prefab_count
            ),
            "Vehicle and projectile components decode as full values from the pinned serializer. Explosion fuse timing, DieselEngine.startedByPlayerId identity, and BaseVehicle mount-point presence are unverified.".to_owned(),
        ];
        if self.prefix_seen {
            warnings.push(
                "Entity messages carry a reserved prefix word; its meaning is unverified."
                    .to_owned(),
            );
        }
        if self.field_overflow {
            warnings.push(format!(
                "Unsupported field names exceed {MAX_DIAGNOSTIC_FIELDS}; further names are not retained."
            ));
        }
        warnings.extend(self.decode_failures.iter().cloned());
        if self.decode_failure_count > u64::try_from(self.decode_failures.len()).unwrap_or(0) {
            warnings.push(format!(
                "Decode failures exceed {MAX_DIAGNOSTIC_FIELDS}; further failures are counted only."
            ));
        }
        warnings
    }

    fn coverage_gaps(&self) -> Vec<Gap> {
        let mut gaps: Vec<Gap> = self
            .gaps
            .iter()
            .map(|(kind, (from, to, detail))| Gap {
                kind: kind.coverage_kind(),
                from_ms: *from,
                to_ms: *to,
                detail: detail.clone(),
            })
            .collect();
        gaps.sort_by(|a, b| a.detail.cmp(&b.detail));
        gaps
    }

    fn coverage_packets(&self) -> Vec<PacketCoverage> {
        self.counts
            .iter()
            .enumerate()
            .filter_map(|(index, &count)| {
                let raw = u8::try_from(index).expect("counts holds one entry per raw type");
                (count > 0).then(|| PacketCoverage {
                    raw_type: raw,
                    count,
                    status: PacketType::try_from(raw)
                        .map_or(PacketStatus::Unknown, PacketType::status),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn required(marker: &str) -> &'static RequiredUnverified {
        REQUIRED_UNVERIFIED
            .iter()
            .find(|required| required.marker == marker)
            .expect("the marker exists")
    }

    #[test]
    fn exact_alias_does_not_match_a_longer_field_number() {
        let key_lock = required("KeyLock.code");
        assert!(key_lock.matches_recorded("Entity.field11"));
        for name in ["Entity.field110", "Entity.field111", "Entity.field119"] {
            assert!(
                !key_lock.matches_recorded(name),
                "{name} is a different field"
            );
        }
    }

    #[test]
    fn rpc_method_alias_matches_every_method_number() {
        let methods = required("RPCMessage.otherOwnershipMethods");
        for name in ["RPCMessage.method0", "RPCMessage.method123456"] {
            assert!(methods.matches_recorded(name), "{name}");
        }
        assert!(!methods.matches_recorded("RPCMessage.target"));
    }
}
