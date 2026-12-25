// Reader for the compact rows that the launcher sends for a live demo. The
// writer is crates/core/src/replay/export/pipeline/live/pack.rs, and
// docs/live-playback.md describes the layout. The rows are plain objects, equal
// to the parsed JSON rows of a .rustreplay entry.

import { requireValue } from './checks.ts';

const HEADER_BYTES = 16;
/** Deepest value nesting; replay rows stay far below it. */
const MAX_DEPTH = 32;
/** Powers of ten that a double holds exactly, so the division below gives the
 * same double as parsing the decimal text. */
const POW10 = Array.from({ length: 23 }, (_, power) => Number(`1e${power}`));

const UTF8 = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });

type Fields = Record<string, unknown>;

export class RowReader {
  private readonly bytes: Uint8Array;
  private readonly view: DataView;
  private readonly strings: readonly string[];
  private readonly shapes: readonly (readonly string[])[];
  position = HEADER_BYTES;

  constructor(bytes: Uint8Array, strings: readonly string[], shapes: readonly (readonly string[])[]) {
    this.bytes = bytes;
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    this.strings = strings;
    this.shapes = shapes;
  }

  private varint(): number {
    let value = 0, scale = 1;
    for (let i = 0; i < 8; i++) {
      const byte = this.view.getUint8(this.position++);
      value += (byte & 0x7f) * scale;
      if (byte < 0x80) {
        requireValue(Number.isSafeInteger(value), 'Packed integer is out of range');
        return value;
      }
      scale *= 128;
    }
    throw new Error('Packed integer is not terminated');
  }

  private text(index: number): string {
    const text = this.strings[index];
    if (text === undefined) throw new Error('Packed string index is out of range');
    return text;
  }

  private list(length: number, depth: number): unknown[] {
    requireValue(length <= this.bytes.length - this.position, 'Packed list exceeds the chunk');
    const items: unknown[] = [];
    for (let i = 0; i < length; i++) items.push(this.value(depth));
    return items;
  }

  value(depth = 0): unknown {
    const tag = this.bytes[this.position++];
    if (tag >= 0x80) return tag & 0x7f;
    if (tag >= 0x40) return this.text(tag & 0x3f);
    if (tag >= 0x10) {
      const digits = this.view.getInt32(this.position, true);
      this.position += 4;
      const scale = POW10[tag - 0x10];
      if (scale === undefined) throw new Error('Unknown packed number');
      // A whole number stays a small integer, which copies faster to the page.
      return scale === 1 ? digits : digits / scale;
    }
    requireValue(depth < MAX_DEPTH, 'Packed value is nested too deeply');
    switch (tag) {
      case 0: return null;
      case 1: return false;
      case 2: return true;
      case 3: return this.varint();
      case 4: return -this.varint();
      case 5: {
        const value = this.view.getFloat64(this.position, true);
        this.position += 8;
        return value;
      }
      case 6: return this.text(this.varint());
      case 7: return this.list(this.varint(), depth + 1);
      case 8: {
        const names = this.shapes[this.view.getUint16(this.position, true)];
        if (names === undefined) throw new Error('Packed shape index is out of range');
        this.position += 2;
        const fields: Fields = {};
        for (let i = 0; i < names.length; i++) fields[names[i]] = this.value(depth + 1);
        return fields;
      }
      case 9: return [this.value(depth + 1), this.value(depth + 1), this.value(depth + 1)];
      default: throw new Error('Unknown packed value');
    }
  }
}

function table(bytes: Uint8Array): unknown[] {
  const parsed: unknown = JSON.parse(UTF8.decode(bytes));
  requireValue(Array.isArray(parsed), 'Packed table is not a list');
  return parsed as unknown[];
}

/** Check the header and tables of one chunk, and start reading its rows. */
export function openChunk(chunk: Uint8Array): { reader: RowReader; count: number; end: number; strings: readonly string[] } {
  requireValue(chunk.length >= HEADER_BYTES, 'Packed chunk is too short');
  const head = new DataView(chunk.buffer, chunk.byteOffset, HEADER_BYTES);
  const total = head.getUint32(0, true), count = head.getUint32(4, true);
  const stringsAt = head.getUint32(8, true), shapesAt = head.getUint32(12, true);
  requireValue(total === chunk.length && stringsAt >= HEADER_BYTES && stringsAt <= shapesAt && shapesAt <= total, 'Packed chunk header is invalid');
  const strings = table(chunk.subarray(stringsAt, shapesAt)) as string[];
  const shapes = table(chunk.subarray(shapesAt)) as string[][];
  const reader = new RowReader(chunk.subarray(0, stringsAt), strings, shapes);
  return { reader, count, end: stringsAt, strings };
}

/** Decode every row of one chunk. */
export function unpackRows(chunk: Uint8Array): unknown[] {
  const { reader, count, end } = openChunk(chunk);
  const rows: unknown[] = [];
  for (let i = 0; i < count; i++) rows.push(reader.value());
  requireValue(reader.position === end, 'Packed rows do not fill the chunk');
  return rows;
}

/** Split a response into its chunks. Each chunk starts with its size. */
export function splitChunks(body: Uint8Array): Uint8Array[] {
  const view = new DataView(body.buffer, body.byteOffset, body.byteLength), chunks: Uint8Array[] = [];
  let start = 0;
  while (start < body.length) {
    requireValue(body.length - start >= HEADER_BYTES, 'Packed response is cut off');
    const end = start + view.getUint32(start, true);
    requireValue(end - start >= HEADER_BYTES && end <= body.length, 'Packed response is cut off');
    chunks.push(body.subarray(start, end));
    start = end;
  }
  return chunks;
}
