//! Manifest build and coverage mapping.
//!
//! `build_manifest` assembles the manifest; `coverage_from_decode` maps decode
//! coverage. Entry bytes and compression live in `writer/entries.rs`.

use crate::catalog::{CATALOG_REVISION, ITEM_CATALOG_REVISION};
use crate::contract::{self, ArchiveEntry, Coverage, Manifest, SteamId};
use crate::decode::{DecodeCoverage, REQUIRED_UNVERIFIED};
use crate::demo::Header;
use crate::replay::paths;

pub(crate) fn coverage_from_decode(source: &DecodeCoverage) -> Coverage {
    use crate::contract::CoverageGap;
    Coverage {
        packets: source.packets.clone(),
        unknown_prefab_ids: source.unknown_prefab_ids.clone(),
        unsupported_fields: source.unsupported_fields.clone(),
        gaps: source
            .gaps
            .iter()
            .map(|gap| CoverageGap {
                kind: gap.kind,
                from_ms: gap.from_ms,
                to_ms: gap.to_ms,
                detail: gap.detail.clone(),
            })
            .collect(),
        warnings: source.warnings.clone(),
    }
}

pub(crate) fn build_manifest(
    header: &Header,
    input_bytes: u64,
    mut coverage: Coverage,
    recorder: Option<u64>,
) -> Manifest {
    note_required_unverified(&mut coverage);
    // A level name is text, not a path, so the header value is kept verbatim.
    let checksum = header_checksum(header, &mut coverage);
    Manifest {
        format: contract::ManifestFormat::RustReplay,
        version: 1,
        producer: contract::ProducerInfo {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            schema_revision: crate::decode::SCHEMA_REVISION.to_owned(),
            prefab_catalog_revision: contract::Req(Some(CATALOG_REVISION.to_owned())),
            item_catalog_revision: contract::Req(Some(ITEM_CATALOG_REVISION.to_owned())),
        },
        input_bytes,
        duration_ms: header.duration_ms,
        timing: contract::TimingInfo {
            method: contract::TimingMethod::RecordedPacketMs,
            added_delay_ms: 0,
            game_delay: contract::GameDelay::Unverified,
        },
        coordinates: contract::CoordinatesInfo {
            space: contract::CoordinateSpace::UnityNative,
            units: contract::CoordinateUnits::Metres,
            axes: contract::CoordinateAxes::XRightYUpZForward,
            handedness: contract::Handedness::Left,
            rotation_representation: contract::RotationRepresentation::NativeXyz,
            rotation_units: contract::RotationUnits::Unverified,
            rotation_order: contract::RotationOrder::Unverified,
        },
        demo: contract::DemoInfo {
            version: header.version,
            recorder_id: contract::Req(recorder.map(SteamId)),
            recorded_at_raw: contract::Req(header.recorded_time.map(|v| v.to_string())),
            recorded_at_iso: contract::Req::null(),
        },
        map: contract::MapInfo {
            name: contract::Req(header.level.clone()),
            size_metres: contract::Req(header.level_size),
            seed: contract::Req(header.level_seed),
            checksum: contract::Req(checksum),
        },
        events: Vec::new(),
        // The writer owns the checkpoint list, including the empty root entry.
        checkpoints: Vec::new(),
        aux: contract::AuxIndex {
            players: ArchiveEntry {
                path: paths::PLAYERS.to_owned(),
                bytes: 0,
                records: 0,
            },
            chat: Vec::new(),
            stats: Vec::new(),
            activity: Vec::new(),
        },
        terrain: contract::Req::null(),
        required_assets: Vec::new(),
        coverage,
        decor: Vec::new(),
    }
}

/// Add a missing required coverage marker, and warn from the same list.
///
/// A marker is added only when the decoder recorded neither the marker nor one
/// of its `recorded_as` names.
fn note_required_unverified(coverage: &mut Coverage) {
    for required in REQUIRED_UNVERIFIED {
        if !coverage
            .unsupported_fields
            .iter()
            .any(|existing| required.matches_recorded(existing))
        {
            coverage.unsupported_fields.push(required.marker.to_owned());
        }
    }
    coverage.unsupported_fields.sort();
    let labels: Vec<&str> = REQUIRED_UNVERIFIED
        .iter()
        .map(|required| required.label)
        .collect();
    coverage.warnings.push(format!(
        "Coverage remains incomplete: required features are unverified ({}).",
        labels.join(", ")
    ));
}

fn header_checksum(header: &Header, coverage: &mut Coverage) -> Option<String> {
    let raw = header.checksum.as_deref()?;
    let lowered = raw.to_ascii_lowercase();
    if contract::checksum_valid(&lowered) {
        return Some(lowered);
    }
    if !raw.is_empty() && raw.chars().all(|ch| ch.is_ascii_hexdigit()) {
        coverage.warnings.push(
            "Header checksum algorithm and map identity are unverified; raw hexadecimal checksum retained.".to_owned(),
        );
        return Some(format!("unverified:{lowered}"));
    }
    if !raw.is_empty() {
        coverage
            .warnings
            .push("Unsupported header checksum encoding; value omitted.".to_owned());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_coverage() -> Coverage {
        Coverage {
            packets: Vec::new(),
            unknown_prefab_ids: Vec::new(),
            unsupported_fields: Vec::new(),
            gaps: Vec::new(),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn required_markers_are_added_when_absent() {
        let mut coverage = empty_coverage();
        note_required_unverified(&mut coverage);
        for required in REQUIRED_UNVERIFIED {
            assert!(
                coverage
                    .unsupported_fields
                    .iter()
                    .any(|name| name == required.marker),
                "missing marker {}",
                required.marker
            );
        }
        assert_eq!(coverage.warnings.len(), 1);
    }

    #[test]
    fn required_markers_respect_recorded_names() {
        let mut coverage = empty_coverage();
        coverage
            .unsupported_fields
            .push("Entity.field11".to_owned());
        coverage
            .unsupported_fields
            .push("RPCMessage.method123".to_owned());
        coverage
            .unsupported_fields
            .push("Item.contentsProjection".to_owned());
        note_required_unverified(&mut coverage);
        assert!(
            !coverage
                .unsupported_fields
                .iter()
                .any(|name| name == "KeyLock.code"),
            "the recorded alias replaces the marker"
        );
        assert!(
            !coverage
                .unsupported_fields
                .iter()
                .any(|name| name == "RPCMessage.otherOwnershipMethods"),
            "the recorded method prefix replaces the marker"
        );
        assert_eq!(
            coverage
                .unsupported_fields
                .iter()
                .filter(|name| *name == "Item.contentsProjection")
                .count(),
            1,
            "the recorded name is not duplicated"
        );
        for required in REQUIRED_UNVERIFIED {
            assert!(
                coverage
                    .unsupported_fields
                    .iter()
                    .any(|name| required.matches_recorded(name)),
                "missing coverage for {}",
                required.marker
            );
        }
    }
}
