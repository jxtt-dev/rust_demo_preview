//! Map decor selection.
//!
//! `select_decor` keeps the placements whose prefab is one of the pinned decor
//! prefabs. The list comes from the pinned prefab catalog (`data/prefabs.json`,
//! revision [`crate::catalog::CATALOG_REVISION`]): every ID names a prefab under
//! `assets/bundled/prefabs/autospawn/decor/`. This list is the single source:
//! the assets crate reads [`decor_prefab_ids`] for its decor kind, model
//! selection, and tests.

use crate::contract::DecorPlacement;

use super::map_file::PrefabPlacement;

/// Manifest byte budget reserved for decor placements.
const DECOR_BYTE_BUDGET: usize = 2 * 1024 * 1024;

/// Worst-case manifest JSON bytes of one placement.
///
/// A placement is `{"prefabId":4294967295,"position":[...],"rotation":[...],
/// "scale":[...]}`. A float32 can print as `-3.4028235e38` (13 bytes), so one
/// triple array is `3 * 13 + 2` brackets `+ 2` commas = 43 bytes. The three
/// arrays take 129 bytes, and the key names, separators, and braces take about
/// 56 more, so the constant rounds the 185-byte worst case up to 190.
const DECOR_PLACEMENT_BYTES: usize = 190;

/// Largest number of decor placements kept in one manifest.
///
/// `DECOR_BYTE_BUDGET / DECOR_PLACEMENT_BYTES` = 11,037 placements fill the
/// 2 MiB reserved for decor. The cap is rounded down to the next 1,000, which
/// leaves 7 KiB of slack in that budget and 2 MiB of the 4 MiB manifest limit
/// for the indexes and required assets. `finish` drops more placements when the
/// rest of the manifest is still too large.
pub(crate) const MAX_DECOR_PLACEMENTS: usize =
    DECOR_BYTE_BUDGET / DECOR_PLACEMENT_BYTES / 1_000 * 1_000;

/// Map prefab IDs with viewer models, sorted for binary search.
const DECOR_PREFAB_IDS: [u32; 64] = [
    84_019_840,
    162_783_028,
    272_246_892,
    276_134_416,
    291_142_845,
    294_952_495,
    317_461_090,
    342_332_366,
    364_300_142,
    506_347_060,
    598_565_442,
    728_010_131,
    732_484_098,
    835_824_009,
    1_077_083_573,
    1_220_149_082,
    1_309_014_915,
    1_507_700_658,
    1_526_282_761,
    1_591_169_581,
    1_606_325_609,
    1_636_154_180,
    1_657_861_052,
    1_698_435_108,
    1_737_704_643,
    1_840_273_428,
    1_938_976_908,
    2_175_806_731,
    2_257_766_461,
    2_263_966_948,
    2_387_271_197,
    2_506_672_559,
    2_515_908_409,
    2_534_567_777,
    2_631_061_500,
    2_663_389_168,
    2_701_343_650,
    2_713_318_896,
    2_741_295_605,
    2_766_539_350,
    2_939_550_396,
    2_971_042_728,
    3_024_342_991,
    3_043_824_457,
    3_049_282_811,
    3_101_594_928,
    3_156_217_868,
    3_185_742_535,
    3_195_658_030,
    3_297_956_486,
    3_464_059_523,
    3_500_620_592,
    3_529_635_362,
    3_572_220_154,
    3_631_964_820,
    3_806_991_594,
    3_830_715_959,
    3_990_389_305,
    3_998_037_335,
    4_006_178_246,
    4_033_141_811,
    4_034_610_259,
    4_072_435_111,
    4_080_196_877,
];

/// Pinned decor prefab IDs, in ascending order.
///
/// The asset classifier and model selection read this list, so the decor set
/// has one source.
#[must_use]
pub fn decor_prefab_ids() -> &'static [u32] {
    &DECOR_PREFAB_IDS
}

/// True when `prefab_id` is one of the pinned decor prefabs.
#[must_use]
pub fn is_decor_prefab(prefab_id: u32) -> bool {
    DECOR_PREFAB_IDS.binary_search(&prefab_id).is_ok()
}

/// Keep only viewer-modelled decor placements as manifest-ready values.
///
/// Stops at [`MAX_DECOR_PLACEMENTS`] and appends one warning to `warnings` when
/// placements are dropped.
pub(crate) fn select_decor(
    placements: &[PrefabPlacement],
    warnings: &mut Vec<String>,
) -> Vec<DecorPlacement> {
    let mut out = Vec::new();
    let mut dropped = 0_usize;
    for placement in placements {
        if DECOR_PREFAB_IDS
            .binary_search(&placement.prefab_id)
            .is_err()
        {
            continue;
        }
        if out.len() >= MAX_DECOR_PLACEMENTS {
            dropped = dropped.saturating_add(1);
            continue;
        }
        out.push(DecorPlacement {
            prefab_id: placement.prefab_id,
            position: placement.position,
            rotation: placement.rotation,
            scale: placement.scale,
        });
    }
    if dropped > 0 {
        warnings.push(format!(
            "{dropped} decor placement(s) dropped at the limit of {MAX_DECOR_PLACEMENTS}."
        ));
    }
    out
}

#[cfg(test)]
mod tests;
