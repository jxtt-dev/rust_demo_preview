// Reader of the view section of a .rustpack file. The writer is
// crates/core/src/replay/export/pipeline/live/view_file.rs, and
// docs/rustpack-format.md describes the layout. The section holds what a live
// session sends, so LiveArchive plays it. A pack file can come from anywhere,
// so its sizes and rows are checked like those of a .rustreplay file.

import type { ActivityEvent, EntityState, Manifest, PlayerCatalog, ReplayEvent } from './types.ts';
import type { CheckpointChange } from './source.ts';
import type { LiveUpdate } from './liveArchive.ts';
import { isFloat32, requireValue } from './checks.ts';
import { CHECKPOINT_INTERVAL_MS, MAX_ARCHIVE_BYTES, MAX_ENTRY_BYTES } from './limits.ts';
import { openChunk, unpackRows } from './packedRows.ts';
import { validateManifest, validatePlayers } from './manifestValidation.ts';
import { validateActivity, validateEntity, validateEvent } from './validation.ts';

/** Offset, stored length, and decoded length of a block. */
type Block = [at: number, stored: number, raw: number];
interface ViewIndex {
  version: number;
  durationMs: number;
  updates: Block;
  versions: Block;
  states: Block[];
  events: Block[];
  terrain: [Block, Block, Block] | null;
}
interface VersionTable { births: number[]; ends: number[]; entities: string[] }

/** Random access to the bytes of a pack file. */
export interface PackSource {
  readonly size: number;
  read(from: number, to: number): Promise<Uint8Array<ArrayBuffer>>;
}

export function fileSource(file: Blob): PackSource {
  return { size: file.size, read: async (from, to) => new Uint8Array(await file.slice(from, to).arrayBuffer()) };
}

/** Check for the name of a pack file. */
export const isPackName = (name: string): boolean => /\.rustpack$/i.test(name);

const MAGIC = 'RUSTPACK', VERSION = 1, VIEW_VERSION = 1;
const HEADER_BYTES = 12, FOOTER_BYTES = 24;
/** Entity versions in one block. */
const VERSION_ROWS = 512;
/** The last column holds the packed rows that fit no other column. */
const COLUMNS = 25;
/** First of six columns with powers of ten, and of six with digits. */
const COLUMN_SCALE = 7, COLUMN_DIGITS = 13;
/** First of five stat columns. */
const COLUMN_STAT = 19;
/** Power of ten that marks -0, which has no digits. */
const NEGATIVE_ZERO = -100;
const POW10 = Array.from({ length: 23 }, (_, power) => Number(`1e${power}`));

const DAMAGED = 'The .rustpack file is damaged';

/** Heights as little-endian float32. A file holds the different heights once,
 * and for each cell of the grid the difference of its height number from the
 * one that its neighbours predict. */
export function unpackHeights(packed: Uint8Array<ArrayBuffer>): Uint8Array<ArrayBuffer> {
  requireValue(packed.length >= 8, DAMAGED);
  const head = new DataView(packed.buffer, packed.byteOffset), count = head.getUint32(0, true), width = head.getUint32(4, true);
  if (count === 0) return packed.slice(8);
  const cells = width * width, low = 8 + count * 4, high = low + cells;
  requireValue(packed.length === high + cells, DAMAGED);
  // The heights are only copied, so their byte order does not matter here.
  const levels = new Uint32Array(packed.slice(8, low).buffer), out = new Uint32Array(cells), numbers = new Uint16Array(cells);
  for (let cell = 0, row = 0; row < width; row++) {
    for (let column = 0; column < width; column++, cell++) {
      const stored = packed[low + cell]! | packed[high + cell]! << 8;
      const left = column ? numbers[cell - 1]! : 0, up = row ? numbers[cell - width]! : 0, corner = column && row ? numbers[cell - width - 1]! : 0;
      numbers[cell] = left + up - corner + (stored >>> 1 ^ -(stored & 1));
      const level = levels[numbers[cell]!];
      requireValue(level !== undefined, DAMAGED);
      out[cell] = level;
    }
  }
  return new Uint8Array(out.buffer);
}

/** Decode one gzip block, which must give exactly `raw` bytes. The stream
 * checks the checksum of the block. */
async function inflate(stored: Uint8Array<ArrayBuffer>, raw: number): Promise<Uint8Array<ArrayBuffer>> {
  const out = new Uint8Array(raw);
  let length = 0;
  try {
    const reader = new Blob([stored]).stream().pipeThrough(new DecompressionStream('gzip')).getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (length + value.length > raw) {
        void reader.cancel();
        throw new Error('A block is too long');
      }
      out.set(value, length);
      length += value.length;
    }
  } catch (error) {
    throw new Error(DAMAGED, { cause: error });
  }
  requireValue(length === raw, DAMAGED);
  return out;
}

function parse(bytes: Uint8Array): unknown {
  try {
    return JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(bytes));
  } catch (error) {
    throw new Error(DAMAGED, { cause: error });
  }
}

const isCount = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) >= 0;

/** Digits of a number after its power of ten changed; 0 when they get too long. */
export function rescale(digits: number, by: number): number {
  const scale = POW10[Math.abs(by)];
  if (scale === undefined) return 0;
  // One exact operand each way, so the writer gets the same result.
  const scaled = Math.floor((by > 0 ? digits * scale : digits / scale) + 0.5);
  return Math.abs(scaled) < 2 ** 40 ? scaled : 0;
}

/** Decode an event block whose movement and stat rows are stored as columns.
 *
 * Header: row count, first time, first sequence number, column count, column
 * lengths. The last column is a normal packed chunk with the other rows; its
 * string table also serves the columns. `check` gets every row whose fields come
 * from the file; the numbers of a repeated movement shape are checked here. */
export function unpackEvents(bytes: Uint8Array, check: (row: unknown) => void = () => undefined): ReplayEvent[] {
  requireValue(bytes.length >= 16 + COLUMNS * 4, 'Event block is too short');
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const count = view.getUint32(0, true);
  requireValue(view.getUint32(12, true) === COLUMNS, 'Unknown event columns');
  let tMs = view.getUint32(4, true), at = 16 + COLUMNS * 4;
  const firstSeq = view.getUint32(8, true);
  const positions = new Uint32Array(COLUMNS), ends = new Uint32Array(COLUMNS);
  for (let i = 0; i < COLUMNS; i++) {
    positions[i] = at;
    at += view.getUint32(16 + i * 4, true);
    ends[i] = at;
  }
  requireValue(at === bytes.length, 'Event block columns do not fill the block');
  const unsigned = (column: number): number => {
    let value = 0, scale = 1;
    for (;;) {
      requireValue(positions[column] < ends[column], 'Event column is too short');
      const byte = bytes[positions[column]++];
      value += (byte & 0x7f) * scale;
      if (byte < 0x80) return value;
      scale *= 128;
    }
  };
  const signed = (column: number): number => {
    const value = unsigned(column);
    return value % 2 ? -(value + 1) / 2 : value / 2;
  };
  const { reader: rest, strings } = openChunk(bytes.subarray(positions[COLUMNS - 1]));
  const text = (index: number): string => {
    const value = strings[index];
    if (value === undefined) throw new Error('Event string index is out of range');
    return value;
  };
  // Last digits and power of ten of each entity's six numbers, and its segment.
  interface Track { entity: string; segment: number; digits: number[]; scales: number[] }
  const tracks: Track[] = [], shapes: { space: string; from: string | null; turn: string | null; jump: boolean; position: boolean; rotation: boolean }[] = [];
  const subjects: Record<string, unknown>[] = [];
  const triple = (track: Track, first: number): [number, number, number] => {
    const values: [number, number, number] = [0, 0, 0];
    for (let i = 0; i < 3; i++) {
      const slot = first + i, scale = signed(COLUMN_SCALE + slot);
      if (scale === NEGATIVE_ZERO) {
        values[i] = -0;
        continue;
      }
      const before = track.scales[slot] === scale ? track.digits[slot] : rescale(track.digits[slot], scale - track.scales[slot]);
      const digits = before + signed(COLUMN_DIGITS + slot);
      track.digits[slot] = digits;
      track.scales[slot] = scale;
      const value = scale === 0 ? digits : scale > 0 && scale <= 22 ? digits / POW10[scale] : Number(`${digits}e${-scale}`);
      requireValue(isFloat32(value), 'Movement number is out of range');
      values[i] = value;
    }
    return values;
  };
  const rows: unknown[] = [];
  for (let i = 0; i < count; i++) {
    tMs += unsigned(1);
    const kind = unsigned(0);
    if (kind === 2) {
      const row = rest.value();
      check(row);
      rows.push(row);
      continue;
    }
    if (kind === 1) {
      const name = text(unsigned(COLUMN_STAT)), subject = unsigned(COLUMN_STAT + 1);
      if (subject === subjects.length) {
        const id = unsigned(COLUMN_STAT + 4), label = unsigned(COLUMN_STAT + 4);
        subjects.push({ steamId: id ? text(id - 1) : null, name: label ? text(label - 1) : null });
      }
      const type = text(unsigned(COLUMN_STAT + 2)), value = text(unsigned(COLUMN_STAT + 3));
      const known = subjects[subject];
      if (known === undefined) throw new Error('Unknown stat subject');
      const row = { kind: 'stat.event', tMs, seq: firstSeq + i, name, subject: { ...known }, value: { type, value } };
      check(row);
      rows.push(row);
      continue;
    }
    const id = unsigned(2), shapeId = unsigned(3), fresh = id === tracks.length || shapeId === shapes.length;
    if (id === tracks.length) tracks.push({ entity: text(unsigned(5)), segment: 0, digits: [0, 0, 0, 0, 0, 0], scales: [0, 0, 0, 0, 0, 0] });
    if (shapeId === shapes.length) {
      const bits = unsigned(6), space = text(unsigned(6)), from = unsigned(6), turn = unsigned(6);
      shapes.push({ space, from: from ? text(from - 1) : null, turn: turn ? text(turn - 1) : null, jump: (bits & 1) > 0, position: (bits & 2) > 0, rotation: (bits & 4) > 0 });
    }
    const track = tracks[id], shape = shapes[shapeId];
    if (track === undefined || shape === undefined) throw new Error('Unknown movement entity or shape');
    track.segment += signed(4);
    requireValue(isCount(track.segment), 'Movement segment is out of range');
    const position = shape.position ? triple(track, 0) : null, rotation = shape.rotation ? triple(track, 3) : null;
    const row = {
      kind: 'entity.patch', tMs, seq: firstSeq + i, entity: track.entity,
      set: { transform: { position, rotation, space: shape.space, positionSource: shape.from, rotationSource: shape.turn, segment: track.segment, discontinuity: shape.jump } },
      clear: [],
    };
    if (fresh) check(row);
    rows.push(row);
  }
  return rows as ReplayEvent[];
}

/** Check that a value is a list of blocks within the first `end` bytes. */
function checkBlocks(blocks: unknown, end: number): asserts blocks is Block[] {
  requireValue(Array.isArray(blocks) && blocks.every(block => Array.isArray(block) && block.length === 3 && block.every(isCount)), DAMAGED);
  for (const [at, stored, raw] of blocks as Block[]) requireValue(at >= HEADER_BYTES && at + stored <= end && stored <= MAX_ENTRY_BYTES && raw <= MAX_ENTRY_BYTES, DAMAGED);
}

async function read(source: PackSource, [at, stored, raw]: Block): Promise<Uint8Array<ArrayBuffer>> {
  return inflate(await source.read(at, at + stored), raw);
}

async function readIndex(source: PackSource): Promise<ViewIndex> {
  const { size } = source, text = new TextDecoder('latin1');
  requireValue(size >= HEADER_BYTES, 'This is not a .rustpack file');
  const head = await source.read(0, HEADER_BYTES);
  requireValue(text.decode(head.subarray(0, 8)) === MAGIC, 'This is not a .rustpack file');
  const newer = 'This .rustpack file needs a newer Rust Demo Preview';
  requireValue(new DataView(head.buffer, head.byteOffset).getUint32(8, true) === VERSION, newer);
  requireValue(size <= MAX_ARCHIVE_BYTES, 'The .rustpack file is too large');
  const cut = 'The end of the .rustpack file is missing, so it is incomplete';
  requireValue(size >= HEADER_BYTES + FOOTER_BYTES, cut);
  const footer = await source.read(size - FOOTER_BYTES, size), view = new DataView(footer.buffer, footer.byteOffset);
  requireValue(text.decode(footer.subarray(16)) === MAGIC, cut);
  const at = Number(view.getBigUint64(0, true)), place = [[at, view.getUint32(8, true), view.getUint32(12, true)]];
  checkBlocks(place, size - FOOTER_BYTES);
  const index = parse(await read(source, place[0])) as { view?: ViewIndex | null } | null;
  const section = index?.view;
  requireValue(section, 'This .rustpack file holds the recorded demo only. Restore the .dem file in the launcher to play it.');
  requireValue(section.version === VIEW_VERSION, newer);
  requireValue(isCount(section.durationMs), DAMAGED);
  checkBlocks([section.updates, section.versions], at);
  checkBlocks(section.states, at);
  checkBlocks(section.events, at);
  if (section.terrain !== null) {
    checkBlocks(section.terrain, at);
    requireValue(section.terrain.length === 3, DAMAGED);
  }
  return section;
}

/** Check the parts of the update lines that the viewer shows. */
function checkUpdates(updates: readonly LiveUpdate[], durationMs: number): void {
  const open = updates[0], last = updates.at(-1);
  requireValue(open?.type === 'open' && last !== undefined, DAMAGED);
  let { decor, coverage } = open.manifest, checkpoints = 1, terrain = false, done = false;
  for (const update of updates) {
    if (update.type === 'events') for (const row of update.chat) validateEvent(row, durationMs);
    else if (update.type === 'activity') for (const row of update.rows as ActivityEvent[]) validateActivity(row, durationMs);
    else if (update.type === 'players') validatePlayers({ players: update.players } satisfies PlayerCatalog);
    else if (update.type === 'checkpoint') checkpoints++;
    else if (update.type === 'terrain') { ({ decor } = update); terrain = true; }
    else if (update.type === 'done') { ({ coverage } = update); done = true; }
  }
  requireValue(terrain && done, DAMAGED);
  // The entry lists of a .rustreplay file do not exist here, so the check gets
  // empty ones.
  const entry = { path: 'aux/players.json', bytes: 1, records: 0 };
  validateManifest({
    ...open.manifest, durationMs, decor, terrain: null, events: [],
    coverage: { ...coverage, warnings: [...coverage.warnings, 'checked'] },
    checkpoints: Array.from({ length: checkpoints }, (_, i) => ({ tMs: i * CHECKPOINT_INTERVAL_MS, afterSeq: -1, entities: 0, entries: [] })),
    aux: { players: entry, chat: [], stats: [], activity: [] },
  } satisfies Manifest);
}

/** Blocks that a jump reads in one request even when it needs only the outer ones. */
const JOINED_BLOCKS = 4;

export class PackedFile {
  /** Update lines of the finished session. */
  readonly updates: readonly LiveUpdate[];
  private readonly source: PackSource;
  private readonly index: ViewIndex;
  /** First checkpoint with each version, and the first one without it. */
  private readonly starts: Uint16Array;
  private readonly ends: Uint16Array;
  private readonly entities: readonly string[];

  private constructor(source: PackSource, index: ViewIndex, updates: readonly LiveUpdate[], { births, ends, entities }: VersionTable) {
    this.source = source;
    this.index = index;
    this.updates = updates;
    this.entities = entities;
    this.ends = Uint16Array.from(ends);
    this.starts = new Uint16Array(ends.length);
    let at = 0;
    births.forEach((count, id) => {
      this.starts.fill(id, at, at + count);
      at += count;
    });
  }

  static async open(source: PackSource): Promise<PackedFile> {
    const index = await readIndex(source);
    const [lines, tableBytes] = await Promise.all([read(source, index.updates), read(source, index.versions)]);
    const updates = parse(new TextEncoder().encode(`[${new TextDecoder().decode(lines).trimEnd().replaceAll('\n', ',')}]`)) as LiveUpdate[];
    checkUpdates(updates, index.durationMs);
    const table = parse(tableBytes) as VersionTable, { births, ends, entities } = table;
    requireValue([births, ends, entities].every(Array.isArray) && births.every(isCount) && ends.every(end => isCount(end) && end <= births.length), DAMAGED);
    requireValue(births.length < 65_536 && births.reduce((sum, count) => sum + count, 0) === ends.length && entities.length === ends.length && index.states.length === Math.ceil(ends.length / VERSION_ROWS), DAMAGED);
    return new PackedFile(source, index, updates, table);
  }

  /** One terrain file. */
  async terrain(part: 0 | 1 | 2): Promise<Uint8Array<ArrayBuffer>> {
    requireValue(this.index.terrain, DAMAGED);
    const bytes = await read(this.source, this.index.terrain[part]);
    return part === 1 ? unpackHeights(bytes) : bytes;
  }

  /** Rows of one event block. */
  async events(chunk: number): Promise<ReplayEvent[]> {
    const block = this.index.events[chunk];
    if (block === undefined) throw new Error(DAMAGED);
    return unpackEvents(await read(this.source, block), row => validateEvent(row, this.index.durationMs));
  }

  async checkpoint(id: number, base: number): Promise<CheckpointChange> {
    const { starts, ends, entities, index: { states } } = this;
    const alive = (version: number, at: number): boolean => starts[version] <= at && ends[version] > at;
    const gone: string[] = [], fresh = new Set<string>();
    // Row numbers to read, by block.
    const wanted = new Map<number, number[]>();
    for (let version = 0; version < ends.length; version++) {
      const before = base > 0 && alive(version, base), after = alive(version, id);
      if (before === after) continue;
      if (before) {
        gone.push(entities[version]);
        continue;
      }
      fresh.add(entities[version]);
      const block = Math.floor(version / VERSION_ROWS), rows = wanted.get(block);
      if (rows) rows.push(version % VERSION_ROWS);
      else wanted.set(block, [version % VERSION_ROWS]);
    }
    // One read for each run of blocks that lie close to each other.
    const runs: number[][] = [];
    for (const number of wanted.keys()) {
      const run = runs.at(-1);
      if (run && number - (run.at(-1) ?? 0) <= JOINED_BLOCKS && states[number][0] + states[number][1] - states[run[0]][0] <= MAX_ENTRY_BYTES) run.push(number);
      else runs.push([number]);
    }
    const parts = await Promise.all(runs.map(async run => {
      const start = states[run[0]][0], [lastAt, lastLength] = states[run.at(-1) ?? run[0]];
      requireValue(lastAt >= start, DAMAGED);
      const bytes = await this.source.read(start, lastAt + lastLength);
      return Promise.all(run.map(async number => {
        const [at, stored, raw] = states[number], all = unpackRows(await inflate(bytes.slice(at - start, at - start + stored), raw));
        return (wanted.get(number) ?? []).map((row): EntityState => {
          const state = all[row];
          validateEntity(state);
          requireValue(state.entity === entities[number * VERSION_ROWS + row], DAMAGED);
          return state;
        });
      }));
    }));
    return { from: base, changed: parts.flat(2), removed: gone.filter(entity => !fresh.has(entity)) };
  }
}
