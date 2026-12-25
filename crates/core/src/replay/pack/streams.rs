//! Lossless split of demo records into streams that compress better.
//!
//! A demo stores its packets one after the other, so equal parts lie far apart.
//! [`split`] sorts the bytes of whole records by meaning: record types, times,
//! and the bodies of each packet type. Position packets have a fixed layout,
//! so their numbers become differences to the last packet of the same entity.
//! [`join`] builds the same bytes again. `docs/rustpack-format.md` describes
//! the streams.

use rustc_hash::FxHashMap;

/// Bytes of one record around its body: the leading zero, the size, the time,
/// the type, and the trailing zero.
const FRAME_BYTES: usize = 15;
/// Type of an entity position packet.
const POSITION: u8 = 150;
/// Body sizes of a position packet: without and with a parent.
const POSITION_SIZES: [usize; 2] = [36, 44];
/// Bytes of the entity ID at the start of a position packet.
const ID_BYTES: usize = 8;
/// Column of a position packet that holds the server time. It follows the
/// packet order, the other columns follow the entity.
const TIME_COLUMN: usize = 6;

/// Body and frame values of one record.
struct Record<'a> {
    t_ms: u64,
    raw_type: u8,
    body: &'a [u8],
}

/// First record of `bytes`, or `None` when they do not start with a complete one.
fn record(bytes: &[u8]) -> Option<Record<'_>> {
    let size = u32::from_le_bytes(*bytes.get(1..)?.first_chunk()?);
    // The size counts the type byte.
    let body_len = usize::try_from(size).ok()?.checked_sub(1)?;
    let body = bytes.get(FRAME_BYTES - 1..)?.get(..body_len)?;
    let last = *bytes.get(FRAME_BYTES - 1 + body_len)?;
    (bytes[0] == 0 && last == 0).then(|| Record {
        t_ms: u64::from_le_bytes(*bytes[5..].first_chunk().expect("the frame is complete")),
        raw_type: bytes[FRAME_BYTES - 2],
        body,
    })
}

/// Length of the whole records at the start of `bytes`: at least `wanted`
/// bytes, unless the records end before that.
pub(super) fn whole_records(bytes: &[u8], wanted: usize) -> usize {
    let mut end = 0;
    while end < wanted {
        let Some(record) = record(&bytes[end..]) else {
            break;
        };
        end += record.body.len() + FRAME_BYTES;
    }
    end
}

fn put(out: &mut Vec<u8>, mut value: u64) {
    while value > 0x7f {
        out.push(value.to_le_bytes()[0] | 0x80);
        value >>= 7;
    }
    out.push(value.to_le_bytes()[0]);
}

fn put_len(out: &mut Vec<u8>, value: usize) {
    put(out, value as u64);
}

/// Signed difference as an unsigned number that is small for small changes.
fn zigzag(value: u32, before: u32) -> u32 {
    let change = value.wrapping_sub(before);
    (change << 1) ^ 0u32.wrapping_sub(change >> 31)
}

fn unzigzag(code: u32, before: u32) -> u32 {
    before.wrapping_add((code >> 1) ^ 0u32.wrapping_sub(code & 1))
}

/// Append `values` as four byte planes, lowest byte first.
fn put_planes(out: &mut Vec<u8>, values: &[u32]) {
    for plane in 0..4 {
        out.extend(values.iter().map(|value| value.to_le_bytes()[plane]));
    }
}

/// Reads one stream from the front.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(len)?;
        self.0 = tail;
        Some(head)
    }

    fn number(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let (byte, tail) = self.0.split_first()?;
            self.0 = tail;
            value |= u64::from(byte & 0x7f) << shift;
            if *byte < 0x80 {
                return Some(value);
            }
        }
        None
    }

    fn len(&mut self) -> Option<usize> {
        usize::try_from(self.number()?).ok()
    }

    fn planes(&mut self, count: usize) -> Option<Vec<u32>> {
        let bytes = self.take(count.checked_mul(4)?)?;
        Some(
            (0..count)
                .map(|row| {
                    u32::from_le_bytes(std::array::from_fn(|plane| bytes[plane * count + row]))
                })
                .collect(),
        )
    }
}

/// Split whole records into streams.
///
/// Returns `None` when `bytes` are not exactly a run of whole records.
pub(super) fn split(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut types = Vec::new();
    let mut times = Vec::new();
    let mut bodies: Vec<TypeBodies<'_>> = Vec::new();
    let mut slots = [None::<usize>; 256];
    let mut rest = bytes;
    let mut t_ms = 0u64;
    while !rest.is_empty() {
        let record = record(rest)?;
        rest = &rest[record.body.len() + FRAME_BYTES..];
        types.push(record.raw_type);
        put(&mut times, record.t_ms.wrapping_sub(t_ms));
        t_ms = record.t_ms;
        let slot = *slots[usize::from(record.raw_type)].get_or_insert_with(|| {
            bodies.push(TypeBodies::new(record.raw_type));
            bodies.len() - 1
        });
        bodies[slot].push(record.body);
    }
    let mut streams = vec![types, times];
    for body in bodies {
        body.finish(&mut streams);
    }
    Some(streams)
}

/// Bodies of one packet type.
struct TypeBodies<'a> {
    sizes: Vec<u8>,
    plain: Vec<u8>,
    /// Position packets of each size, or `None` for another type.
    positions: Option<[Vec<&'a [u8]>; 2]>,
}

impl<'a> TypeBodies<'a> {
    fn new(raw_type: u8) -> Self {
        Self {
            sizes: Vec::new(),
            plain: Vec::new(),
            positions: (raw_type == POSITION).then(Default::default),
        }
    }

    fn push(&mut self, body: &'a [u8]) {
        put_len(&mut self.sizes, body.len());
        let group = POSITION_SIZES.iter().position(|size| *size == body.len());
        match (&mut self.positions, group) {
            (Some(positions), Some(group)) => positions[group].push(body),
            _ => self.plain.extend_from_slice(body),
        }
    }

    fn finish(self, streams: &mut Vec<Vec<u8>>) {
        streams.push(self.sizes);
        streams.push(self.plain);
        for (rows, size) in self.positions.iter().flatten().zip(POSITION_SIZES) {
            split_positions(rows, size, streams);
        }
    }
}

/// Order of the rows of a position group: by entity, then by time.
struct EntityOrder {
    /// First sorted row of each entity.
    starts: Vec<usize>,
    /// Sorted row of each packet.
    places: Vec<usize>,
}

impl EntityOrder {
    /// `entities` holds the entity number of each packet.
    fn new(entities: &[usize], count: usize) -> Self {
        let mut starts = vec![0; count + 1];
        for entity in entities {
            starts[entity + 1] += 1;
        }
        for entity in 0..count {
            starts[entity + 1] += starts[entity];
        }
        let mut next = starts.clone();
        let places = entities
            .iter()
            .map(|entity| {
                let place = next[*entity];
                next[*entity] += 1;
                place
            })
            .collect();
        Self { starts, places }
    }

    /// Ranges of a column whose values follow each other. The time column has
    /// packet order, so all of its `rows` are one range.
    fn runs(&self, column: usize, rows: usize) -> impl Iterator<Item = std::ops::Range<usize>> {
        let whole = (column == TIME_COLUMN).then_some(0..rows);
        let starts = if whole.is_some() {
            &[]
        } else {
            &self.starts[..]
        };
        let each = starts.windows(2).map(|pair| pair[0]..pair[1]);
        whole.into_iter().chain(each)
    }
}

/// Streams of one group: entity numbers, entity IDs, and one per number column.
fn split_positions(rows: &[&[u8]], size: usize, streams: &mut Vec<Vec<u8>>) {
    let mut numbers = Vec::with_capacity(rows.len() * 2);
    let mut ids = Vec::new();
    let mut known: FxHashMap<&[u8], usize> = FxHashMap::default();
    let entities: Vec<usize> = rows
        .iter()
        .map(|row| {
            let id = &row[..ID_BYTES];
            let next = known.len();
            let number = *known.entry(id).or_insert_with(|| {
                ids.extend_from_slice(id);
                next
            });
            put_len(&mut numbers, number);
            number
        })
        .collect();
    let order = EntityOrder::new(&entities, known.len());
    streams.push(numbers);
    streams.push(ids);
    let mut values = vec![0u32; rows.len()];
    for column in 0..(size - ID_BYTES) / 4 {
        let at = ID_BYTES + column * 4;
        for (row, (body, place)) in rows.iter().zip(&order.places).enumerate() {
            let place = if column == TIME_COLUMN { row } else { *place };
            values[place] =
                u32::from_le_bytes(*body[at..].first_chunk().expect("the group has one size"));
        }
        for run in order.runs(column, rows.len()) {
            let mut before = 0;
            for value in &mut values[run] {
                let code = zigzag(*value, before);
                before = std::mem::replace(value, code);
            }
        }
        let mut stream = Vec::with_capacity(values.len() * 4);
        put_planes(&mut stream, &values);
        streams.push(stream);
    }
}

/// Build the record bytes of [`split`] again.
///
/// Returns `None` when the streams are damaged or do not give `raw_len` bytes.
pub(super) fn join(streams: &[&[u8]], raw_len: usize) -> Option<Vec<u8>> {
    let mut streams = streams.iter().copied();
    let types = streams.next()?;
    let mut times = Reader(streams.next()?);
    let mut groups: Vec<Option<JoinedType<'_>>> =
        std::iter::repeat_with(|| None).take(256).collect();
    let mut out = Vec::with_capacity(raw_len);
    let mut t_ms = 0u64;
    for raw_type in types {
        let group = match &mut groups[usize::from(*raw_type)] {
            Some(group) => group,
            empty => empty.insert(JoinedType::new(*raw_type, &mut streams, raw_len)?),
        };
        t_ms = t_ms.wrapping_add(times.number()?);
        let body = group.next()?;
        if body.len() + FRAME_BYTES > raw_len - out.len() {
            return None;
        }
        out.push(0);
        out.extend_from_slice(&u32::try_from(body.len() + 1).ok()?.to_le_bytes());
        out.extend_from_slice(&t_ms.to_le_bytes());
        out.push(*raw_type);
        out.extend_from_slice(body);
        out.push(0);
    }
    (out.len() == raw_len).then_some(out)
}

/// Bodies of one packet type while the records are built again.
struct JoinedType<'a> {
    sizes: Reader<'a>,
    plain: Reader<'a>,
    /// Joined position bodies of each size, and the next one to read.
    positions: Option<[(Vec<u8>, usize); 2]>,
}

impl<'a> JoinedType<'a> {
    fn new(
        raw_type: u8,
        streams: &mut impl Iterator<Item = &'a [u8]>,
        raw_len: usize,
    ) -> Option<Self> {
        Some(Self {
            sizes: Reader(streams.next()?),
            plain: Reader(streams.next()?),
            positions: if raw_type == POSITION {
                let [first, second] = POSITION_SIZES;
                Some([
                    (join_positions(first, streams, raw_len)?, 0),
                    (join_positions(second, streams, raw_len)?, 0),
                ])
            } else {
                None
            },
        })
    }

    fn next(&mut self) -> Option<&[u8]> {
        let size = self.sizes.len()?;
        let group = POSITION_SIZES.iter().position(|known| *known == size);
        match (&mut self.positions, group) {
            (Some(positions), Some(group)) => {
                let (bodies, at) = &mut positions[group];
                let body = bodies.get(*at..*at + size)?;
                *at += size;
                Some(body)
            }
            _ => self.plain.take(size),
        }
    }
}

/// Bodies of one group of position packets, one after the other.
fn join_positions<'a>(
    size: usize,
    streams: &mut impl Iterator<Item = &'a [u8]>,
    raw_len: usize,
) -> Option<Vec<u8>> {
    let mut numbers = Reader(streams.next()?);
    let (ids, _) = streams.next()?.as_chunks::<ID_BYTES>();
    let mut entities = Vec::new();
    while !numbers.0.is_empty() {
        let entity = numbers.len()?;
        // Each packet takes `size` bytes of the result.
        if entity >= ids.len() || (entities.len() + 1) * size > raw_len {
            return None;
        }
        entities.push(entity);
    }
    let order = EntityOrder::new(&entities, ids.len());
    let mut bodies = vec![0u8; entities.len() * size];
    for (body, entity) in bodies.chunks_exact_mut(size).zip(&entities) {
        body[..ID_BYTES].copy_from_slice(&ids[*entity]);
    }
    for column in 0..(size - ID_BYTES) / 4 {
        let at = ID_BYTES + column * 4;
        let mut values = Reader(streams.next()?).planes(entities.len())?;
        for run in order.runs(column, entities.len()) {
            let mut before = 0;
            for value in &mut values[run] {
                before = unzigzag(*value, before);
                *value = before;
            }
        }
        for (row, (body, place)) in bodies.chunks_exact_mut(size).zip(&order.places).enumerate() {
            let place = if column == TIME_COLUMN { row } else { *place };
            body[at..at + 4].copy_from_slice(&values[place].to_le_bytes());
        }
    }
    Some(bodies)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Random numbers without a dependency; the seed names the case.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, limit: usize) -> usize {
            usize::try_from(self.next() % limit as u64).expect("below a usize")
        }
    }

    fn push_record(out: &mut Vec<u8>, t_ms: u64, raw_type: u8, body: &[u8]) {
        out.push(0);
        out.extend_from_slice(&u32::try_from(body.len() + 1).expect("size").to_le_bytes());
        out.extend_from_slice(&t_ms.to_le_bytes());
        out.push(raw_type);
        out.extend_from_slice(body);
        out.push(0);
    }

    /// Records with few entities, all position sizes, and odd times.
    fn records(random: &mut Random) -> Vec<u8> {
        let mut out = Vec::new();
        let mut t_ms = 0;
        for _ in 0..random.below(400) {
            // A time that goes back is not valid, but the bytes must survive.
            t_ms = if random.below(50) == 0 {
                random.next()
            } else {
                t_ms + 7
            };
            let raw_type = [POSITION, POSITION, 145, 155, 0][random.below(5)];
            let size = [36, 44, 0, 1, 300][random.below(5)];
            let mut body: Vec<u8> = (0..size).map(|_| random.next().to_le_bytes()[0]).collect();
            if size >= ID_BYTES {
                body[..ID_BYTES].copy_from_slice(&(random.below(6) as u64).to_le_bytes());
            }
            push_record(&mut out, t_ms, raw_type, &body);
        }
        out
    }

    fn views(streams: &[Vec<u8>]) -> Vec<&[u8]> {
        streams.iter().map(Vec::as_slice).collect()
    }

    #[test]
    fn random_records_come_back_byte_for_byte() {
        for seed in 1..200 {
            let bytes = records(&mut Random(seed));
            let streams = split(&bytes).expect("whole records");
            assert_eq!(
                join(&views(&streams), bytes.len()),
                Some(bytes),
                "seed {seed}"
            );
        }
    }

    #[test]
    fn damaged_streams_never_panic() {
        for seed in 1..400 {
            let random = &mut Random(seed);
            let bytes = records(random);
            let mut streams = split(&bytes).expect("whole records");
            for _ in 0..3 {
                let stream = random.below(streams.len());
                let stream = &mut streams[stream];
                if stream.is_empty() {
                    continue;
                }
                let at = random.below(stream.len());
                match random.below(3) {
                    0 => stream[at] ^= 0xff,
                    1 => stream.truncate(at),
                    _ => stream.insert(at, 0xff),
                }
            }
            let _ = join(&views(&streams), bytes.len());
            let few = random.below(streams.len());
            assert!(join(&views(&streams)[..few], bytes.len() + 1).is_none());
        }
    }

    #[test]
    fn only_whole_records_are_split() {
        let mut bytes = Vec::new();
        push_record(&mut bytes, 5, 145, b"abc");
        let first = bytes.len();
        push_record(&mut bytes, 6, 146, b"");
        assert_eq!(whole_records(&bytes, 1), first);
        assert_eq!(whole_records(&bytes, first + 1), bytes.len());
        // The end byte of a demo and a cut record stay outside.
        assert_eq!(
            whole_records(&[&bytes[..], &[0]].concat(), usize::MAX),
            bytes.len()
        );
        assert_eq!(whole_records(&bytes[..bytes.len() - 1], usize::MAX), first);
        assert!(split(&bytes[..bytes.len() - 1]).is_none());
        assert_eq!(
            split(&bytes).map(|streams| streams[0].clone()),
            Some(vec![145, 146])
        );
    }
}
