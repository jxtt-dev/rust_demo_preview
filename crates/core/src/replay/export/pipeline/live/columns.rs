//! Column form of a packed event chunk, for a `.rustpack` file.
//!
//! Movement and plain stat events become columns; every other row keeps its
//! packed bytes. A row only goes to the columns when all of its fields fit
//! them, so the writer never has to know which fields may change. The reader is
//! `unpackEvents` in `demo_viewer/src/replay/packedFile.ts`.

use rustc_hash::FxHashMap;

use super::pack::{
    HEADER_BYTES, POW10, TAG_ARRAY, TAG_DECIMAL, TAG_F64, TAG_FALSE, TAG_NEGATIVE, TAG_NULL,
    TAG_OBJECT, TAG_SMALL_STRING, TAG_SMALL_UINT, TAG_STRING, TAG_TRIPLE, TAG_TRUE, TAG_UINT,
};

const KIND: usize = 0;
const TIME: usize = 1;
const ENTITY: usize = 2;
const SHAPE: usize = 3;
const SEGMENT: usize = 4;
const ENTITY_NAMES: usize = 5;
const SHAPE_FACTS: usize = 6;
const SCALES: usize = 7;
const DIGITS: usize = 13;
const STATS: usize = 19;
const COLUMNS: usize = 24;
/// Power of ten that marks -0, which has no digits.
const NEGATIVE_ZERO: i64 = -100;
/// Predictions above this lose digits, so both sides then start at zero.
const MAX_PREDICTION: f64 = 1_099_511_627_776.0;

/// Number as its shortest decimal text: `digits / 10^power`.
#[derive(Clone, Copy)]
struct Decimal {
    digits: i64,
    power: i64,
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn byte(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.at)?;
        self.at += 1;
        Some(byte)
    }

    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let bytes = self.bytes.get(self.at..self.at + N)?.try_into().ok()?;
        self.at += N;
        Some(bytes)
    }

    fn varint(&mut self) -> Option<u64> {
        let (mut value, mut shift) = (0, 0);
        loop {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Some(value);
            }
            shift += 7;
        }
    }

    fn tag(&mut self, tag: u8) -> Option<()> {
        (self.byte()? == tag).then_some(())
    }

    fn string(&mut self) -> Option<u64> {
        match self.byte()? {
            TAG_STRING => self.varint(),
            tag if (TAG_SMALL_STRING..TAG_SMALL_UINT).contains(&tag) => Some(u64::from(tag & 0x3f)),
            _ => None,
        }
    }

    /// String number plus one, or zero for null.
    fn optional_string(&mut self) -> Option<u64> {
        if self.bytes.get(self.at) == Some(&TAG_NULL) {
            self.at += 1;
            return Some(0);
        }
        Some(self.string()? + 1)
    }

    fn unsigned(&mut self) -> Option<u64> {
        match self.byte()? {
            TAG_UINT => self.varint(),
            tag if tag >= TAG_SMALL_UINT => Some(u64::from(tag & 0x7f)),
            _ => None,
        }
    }

    fn flag(&mut self) -> Option<bool> {
        match self.byte()? {
            TAG_TRUE => Some(true),
            TAG_FALSE => Some(false),
            _ => None,
        }
    }

    fn shape(&mut self) -> Option<usize> {
        self.tag(TAG_OBJECT)?;
        self.take::<2>()
            .map(|id| usize::from(u16::from_le_bytes(id)))
    }

    fn number(&mut self) -> Option<Decimal> {
        let whole = |digits| Decimal { digits, power: 0 };
        Some(match self.byte()? {
            TAG_UINT => whole(i64::try_from(self.varint()?).ok()?),
            TAG_NEGATIVE => whole(-i64::try_from(self.varint()?).ok()?),
            TAG_F64 => shortest(f64::from_le_bytes(self.take()?))?,
            tag if tag >= TAG_SMALL_UINT => whole(i64::from(tag & 0x7f)),
            tag if (TAG_DECIMAL..TAG_SMALL_STRING).contains(&tag) => Decimal {
                digits: i64::from(i32::from_le_bytes(self.take()?)),
                power: i64::from(tag - TAG_DECIMAL),
            },
            _ => return None,
        })
        // Longer digits do not stay exact in the reader.
        .filter(|number| number.digits.unsigned_abs() < 1 << 40)
    }

    #[expect(
        clippy::option_option,
        reason = "the outer None means a damaged row, the inner one a null field"
    )]
    fn triple(&mut self) -> Option<Option<[Decimal; 3]>> {
        match self.byte()? {
            TAG_NULL => Some(None),
            TAG_TRIPLE => Some(Some([self.number()?, self.number()?, self.number()?])),
            _ => None,
        }
    }

    /// Step over one value.
    fn skip(&mut self, sizes: &[usize]) -> Option<()> {
        match self.byte()? {
            TAG_UINT | TAG_NEGATIVE | TAG_STRING => {
                self.varint()?;
            }
            TAG_F64 => {
                self.take::<8>()?;
            }
            TAG_ARRAY => {
                for _ in 0..self.varint()? {
                    self.skip(sizes)?;
                }
            }
            TAG_TRIPLE => {
                for _ in 0..3 {
                    self.skip(sizes)?;
                }
            }
            TAG_OBJECT => {
                let id = usize::from(u16::from_le_bytes(self.take()?));
                for _ in 0..*sizes.get(id)? {
                    self.skip(sizes)?;
                }
            }
            tag if (TAG_DECIMAL..TAG_SMALL_STRING).contains(&tag) => {
                self.take::<4>()?;
            }
            _ => {}
        }
        Some(())
    }
}

/// Digits and power of the shortest text of `value`.
fn shortest(value: f64) -> Option<Decimal> {
    if value == 0.0 && value.is_sign_negative() {
        return Some(Decimal {
            digits: 0,
            power: NEGATIVE_ZERO,
        });
    }
    let text = format!("{value:e}");
    let (mantissa, exponent) = text.split_once('e')?;
    let (whole, part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    Some(Decimal {
        digits: format!("{whole}{part}").parse().ok()?,
        power: i64::try_from(part.len()).ok()? - exponent.parse::<i64>().ok()?,
    })
}

struct Movement {
    t_ms: u64,
    entity: u64,
    numbers: [Option<[Decimal; 3]>; 2],
    space: u64,
    sources: [u64; 2],
    segment: u64,
    discontinuity: bool,
}

struct Stat {
    t_ms: u64,
    name: u64,
    subject: [u64; 2],
    kind: u64,
    value: u64,
}

/// Numbers of the object shapes and strings that the columns can hold.
struct Known {
    patch: usize,
    set: usize,
    transform: usize,
    patch_kind: u64,
    stat: usize,
    subject: usize,
    value: usize,
    stat_kind: u64,
}

impl Known {
    /// Find the numbers in the JSON string table and the shape table of a chunk.
    fn new(strings: &[u8], shapes: &[Vec<String>]) -> Option<Self> {
        let borrowed: Vec<&str> = serde_json::from_slice(strings).unwrap_or_default();
        // Escaped strings cannot be borrowed; only the two kind names matter here.
        let owned: Vec<String> = if borrowed.is_empty() {
            serde_json::from_slice(strings).ok()?
        } else {
            Vec::new()
        };
        let position = |name: &str| {
            let found = borrowed
                .iter()
                .position(|text| *text == name)
                .or_else(|| owned.iter().position(|text| text == name));
            found.map_or(u64::MAX, |index| index as u64)
        };
        let shape = |names: &[&str]| {
            let same = |shape: &Vec<String>| shape.iter().eq(names.iter());
            shapes.iter().position(same).unwrap_or(usize::MAX)
        };
        Some(Self {
            patch: shape(&["kind", "tMs", "seq", "entity", "set", "clear"]),
            set: shape(&["transform"]),
            transform: shape(&[
                "position",
                "rotation",
                "space",
                "positionSource",
                "rotationSource",
                "segment",
                "discontinuity",
            ]),
            patch_kind: position("entity.patch"),
            stat: shape(&["kind", "tMs", "seq", "name", "subject", "value"]),
            subject: shape(&["steamId", "name"]),
            value: shape(&["type", "value"]),
            stat_kind: position("stat.event"),
        })
    }

    fn movement(&self, row: &mut Cursor<'_>) -> Option<Movement> {
        let same = |found, wanted| (found == wanted).then_some(());
        same(row.shape()?, self.patch)?;
        (row.string()? == self.patch_kind).then_some(())?;
        let (t_ms, _seq, entity) = (row.unsigned()?, row.unsigned()?, row.string()?);
        same(row.shape()?, self.set)?;
        same(row.shape()?, self.transform)?;
        let numbers = [row.triple()?, row.triple()?];
        let movement = Movement {
            t_ms,
            entity,
            numbers,
            space: row.string()?,
            sources: [row.optional_string()?, row.optional_string()?],
            segment: row.unsigned()?,
            discontinuity: row.flag()?,
        };
        row.tag(TAG_ARRAY)?;
        (row.varint()? == 0).then_some(movement)
    }

    fn stat(&self, row: &mut Cursor<'_>) -> Option<Stat> {
        let same = |found, wanted| (found == wanted).then_some(());
        same(row.shape()?, self.stat)?;
        (row.string()? == self.stat_kind).then_some(())?;
        let (t_ms, _seq, name) = (row.unsigned()?, row.unsigned()?, row.string()?);
        same(row.shape()?, self.subject)?;
        let subject = [row.optional_string()?, row.optional_string()?];
        same(row.shape()?, self.value)?;
        Some(Stat {
            t_ms,
            name,
            subject,
            kind: row.string()?,
            value: row.string()?,
        })
    }
}

/// Last segment and numbers of one entity in this chunk.
struct Track {
    id: u64,
    segment: i64,
    last: [Decimal; 6],
}

struct Columns([Vec<u8>; COLUMNS]);

impl Columns {
    fn unsigned(&mut self, column: usize, mut value: u64) {
        while value > 0x7f {
            self.0[column].push((value & 0x7f) as u8 | 0x80);
            value >>= 7;
        }
        self.0[column].push((value & 0x7f) as u8);
    }

    fn signed(&mut self, column: usize, value: i64) {
        self.unsigned(column, ((value << 1) ^ (value >> 63)).cast_unsigned());
    }
}

/// Digits that the reader predicts for a number with another power of ten.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "the prediction stays below 2^40, and both sides round the same way"
)]
fn predict(last: Decimal, power: i64) -> i64 {
    if last.power == power {
        return last.digits;
    }
    let by = power - last.power;
    let Some(scale) = usize::try_from(by.unsigned_abs())
        .ok()
        .and_then(|index| POW10.get(index))
    else {
        return 0;
    };
    // One exact operand each way, so every IEEE 754 machine gets this result.
    let digits = last.digits as f64;
    let scaled = if by > 0 {
        digits * scale
    } else {
        digits / scale
    };
    let scaled = (scaled + 0.5).floor();
    if scaled.abs() < MAX_PREDICTION {
        scaled as i64
    } else {
        0
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    let bytes = bytes.get(at..at + 4)?.try_into().ok()?;
    usize::try_from(u32::from_le_bytes(bytes)).ok()
}

/// Turn one packed chunk into its column form.
///
/// Returns `None` when the chunk is damaged.
pub(super) fn split_columns(chunk: &[u8]) -> Option<Vec<u8>> {
    let (rows, strings_at, shapes_at) = (u32_at(chunk, 4)?, u32_at(chunk, 8)?, u32_at(chunk, 12)?);
    let shapes: Vec<Vec<String>> = serde_json::from_slice(chunk.get(shapes_at..)?).ok()?;
    let sizes: Vec<usize> = shapes.iter().map(Vec::len).collect();
    let known = Known::new(chunk.get(strings_at..shapes_at)?, &shapes)?;

    let mut columns = Columns(std::array::from_fn(|_| Vec::new()));
    let mut tracks: FxHashMap<u64, Track> = FxHashMap::default();
    let mut facts: FxHashMap<[u64; 4], u64> = FxHashMap::default();
    let mut subjects: FxHashMap<[u64; 2], u64> = FxHashMap::default();
    let mut rest = vec![0; HEADER_BYTES];
    let (mut rest_rows, mut start) = (0_u32, None);
    let mut last_time = 0;
    let mut row = Cursor {
        bytes: chunk.get(..strings_at)?,
        at: HEADER_BYTES,
    };
    for index in 0..u32::try_from(rows).ok()? {
        let from = row.at;
        // Every event starts with its kind, time, and sequence number.
        row.shape()?;
        row.string()?;
        let (t_ms, seq) = (row.unsigned()?, row.unsigned()?);
        if start.is_none() {
            start = Some((t_ms, seq));
            last_time = t_ms;
        }
        let (_, first_seq) = start?;
        // The reader counts the sequence numbers up from the first one.
        (seq == first_seq + u64::from(index)).then_some(())?;
        columns.unsigned(TIME, t_ms.checked_sub(last_time)?);
        last_time = t_ms;
        row.at = from;
        if let Some(movement) = known.movement(&mut row) {
            debug_assert_eq!(movement.t_ms, t_ms);
            columns.unsigned(KIND, 0);
            push_movement(&mut columns, &mut tracks, &mut facts, &movement);
            continue;
        }
        row.at = from;
        if let Some(stat) = known.stat(&mut row) {
            debug_assert_eq!(stat.t_ms, t_ms);
            columns.unsigned(KIND, 1);
            push_stat(&mut columns, &mut subjects, &stat);
            continue;
        }
        row.at = from;
        row.skip(&sizes)?;
        columns.unsigned(KIND, 2);
        rest.extend_from_slice(&chunk[from..row.at]);
        rest_rows += 1;
    }

    let tables = rest.len();
    rest.extend_from_slice(&chunk[strings_at..]);
    let shapes_at = tables + shapes_at - strings_at;
    let header = [rest.len(), rest_rows as usize, tables, shapes_at];
    for (slot, value) in header.into_iter().enumerate() {
        rest[slot * 4..slot * 4 + 4].copy_from_slice(&u32::try_from(value).ok()?.to_le_bytes());
    }
    let (first_time, first_seq) = start?;
    let head = [rows as u64, first_time, first_seq, COLUMNS as u64 + 1];
    let parts = || columns.0.iter().chain(std::iter::once(&rest));
    let mut out = Vec::with_capacity(chunk.len());
    for value in head
        .into_iter()
        .chain(parts().map(|part| part.len() as u64))
    {
        out.extend_from_slice(&u32::try_from(value).ok()?.to_le_bytes());
    }
    for part in parts() {
        out.extend_from_slice(part);
    }
    Some(out)
}

fn push_stat(columns: &mut Columns, subjects: &mut FxHashMap<[u64; 2], u64>, stat: &Stat) {
    columns.unsigned(STATS, stat.name);
    let next = subjects.len() as u64;
    let subject = *subjects.entry(stat.subject).or_insert(next);
    columns.unsigned(STATS + 1, subject);
    if subject == next {
        columns.unsigned(STATS + 4, stat.subject[0]);
        columns.unsigned(STATS + 4, stat.subject[1]);
    }
    columns.unsigned(STATS + 2, stat.kind);
    columns.unsigned(STATS + 3, stat.value);
}

fn push_movement(
    columns: &mut Columns,
    tracks: &mut FxHashMap<u64, Track>,
    facts: &mut FxHashMap<[u64; 4], u64>,
    movement: &Movement,
) {
    let next = tracks.len() as u64;
    let track = tracks.entry(movement.entity).or_insert(Track {
        id: next,
        segment: 0,
        last: [Decimal {
            digits: 0,
            power: 0,
        }; 6],
    });
    columns.unsigned(ENTITY, track.id);
    if track.id == next {
        columns.unsigned(ENTITY_NAMES, movement.entity);
    }
    let bits = u64::from(movement.discontinuity)
        | u64::from(movement.numbers[0].is_some()) << 1
        | u64::from(movement.numbers[1].is_some()) << 2;
    let fact = [
        bits,
        movement.space,
        movement.sources[0],
        movement.sources[1],
    ];
    let next = facts.len() as u64;
    let id = *facts.entry(fact).or_insert(next);
    columns.unsigned(SHAPE, id);
    if id == next {
        for value in fact {
            columns.unsigned(SHAPE_FACTS, value);
        }
    }
    let segment = movement.segment.cast_signed();
    columns.signed(SEGMENT, segment - track.segment);
    track.segment = segment;
    for (group, numbers) in movement.numbers.iter().enumerate() {
        for (axis, number) in numbers.iter().flatten().enumerate() {
            let slot = group * 3 + axis;
            columns.signed(SCALES + slot, number.power);
            if number.power == NEGATIVE_ZERO {
                continue;
            }
            columns.signed(
                DIGITS + slot,
                number.digits - predict(track.last[slot], number.power),
            );
            track.last[slot] = *number;
        }
    }
}
