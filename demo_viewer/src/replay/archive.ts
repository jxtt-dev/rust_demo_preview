import { BlobReader, ZipReader, type FileEntry } from '@zip.js/zip.js';
import type { ActivityEvent, EntryIndex, Manifest, PlayerCatalog, TimelineEntryIndex, ReplayEvent, EntityState, TerrainData, TerrainMetadata } from './types.ts';
import type { CheckpointChange, EventReader, ReplaySource } from './source.ts';
import { EntryCache } from './archiveCache.ts';
import type { LookCollector } from './looks.ts';
import { integer, literal, object, parseJson, parseJsonLine, requireValue, validatePath, vector } from './checks.ts';
import { validateActivity, validateEntity, validateEvent } from './validation.ts';
import { validateManifest, validatePlayers } from './manifestValidation.ts';
import { yieldControl } from './yield.ts';
import {
  MAX_ARCHIVE_BYTES,
  MAX_COLLECTION,
  MAX_ENTRIES,
  MAX_ENTRY_BYTES,
  MAX_MANIFEST_BYTES,
  MAX_PLAYER_CATALOG_BYTES,
  MAX_RECORD_BYTES,
  MAX_TERRAIN_HEIGHT_SIDE,
  MAX_TERRAIN_SURFACE,
  MAX_TOTAL_ENTRY_BYTES,
  ZIP_METADATA_BYTES,
} from './limits.ts';

/** Rows a JSONL chunk parses or validates before yielding to the event loop,
 * so a background prefetch decode never blocks queued advance messages. */
export const DECODE_YIELD_ROWS = 512;
/** Wall-clock budget for one decode batch; oversized rows yield on time too. */
const DECODE_YIELD_MS = 16;
/** Shared UTF-8 decoder for JSONL rows; fatal rejects bad sequences. */
const UTF8_DECODER = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });

const NEWLINE = 10, QUOTE = 34, COLON = 58, BACKSLASH = 92;

/** Text of the rows in one half of `KnownRows`. One checkpoint of a large
 * world has about 25 MB. */
const KNOWN_ROW_CHARS = 32 * 1024 * 1024;

/** Prefix an error with the entry path and record number it came from. */
function atRecord(path: string, record: number, error: unknown): Error {
  return new Error(`${path}:${record}: ${error instanceof Error ? error.message : String(error)}`);
}

// Reject the zip central-directory range before allocation.
export class BoundedBlobReader extends BlobReader {
  private fileSize: number;
  constructor(blob: Blob) { super(blob); this.fileSize = blob.size; }
  override async readUint8Array(index: number, length: number): Promise<Uint8Array> {
    requireValue(Number.isSafeInteger(index) && Number.isSafeInteger(length) && index >= 0 && length >= 0 && length <= ZIP_METADATA_BYTES && index <= this.fileSize - length, 'ZIP metadata read outside bounds');
    return super.readUint8Array(index, length);
  }
}
export function boundedSink(path: string, expected: number, maximum: number, chunks: Uint8Array[], signal: AbortSignal): WritableStream<Uint8Array> {
  let bytes = 0;
  return new WritableStream({
    write(chunk) {
      signal.throwIfAborted();
      requireValue(chunk instanceof Uint8Array && bytes + chunk.byteLength <= expected && bytes + chunk.byteLength <= maximum, `${path}: Decoded entry exceeds byte limit`);
      bytes += chunk.byteLength;
      chunks.push(chunk.slice());
    },
    close() { requireValue(bytes === expected, `${path}: Decoded entry byte count mismatch`); },
  });
}
async function decodeEntry(entry: FileEntry, index: EntryIndex, maximum: number, signal: AbortSignal): Promise<Uint8Array> {
  signal.throwIfAborted();
  requireValue(index.bytes <= maximum, `Entry exceeds role limit: ${index.path}`);
  const chunks: Uint8Array[] = [];
  await entry.getData(boundedSink(index.path, index.bytes, maximum, chunks, signal), { signal, checkCrc32: true, strictness: 'strict', checkOverlappingEntry: true, useWebWorkers: false });
  signal.throwIfAborted();
  const output = new Uint8Array(index.bytes);
  let offset = 0;
  for (const chunk of chunks) {
    output.set(chunk, offset);
    offset += chunk.length;
  }
  return output;
}
/** Checked checkpoint rows by their text. Most entities do not change between two
 * checkpoints, so their rows are read once and shared. Rows are never edited.
 * The older half is dropped when the text exceeds the limit. */
export class KnownRows<T> {
  private readonly limit: number;
  private recent = new Map<string, T>();
  private older = new Map<string, T>();
  private length = 0;
  constructor(limit = KNOWN_ROW_CHARS) { this.limit = limit; }

  get size(): number { return this.recent.size + this.older.size; }

  get(text: string): T | undefined {
    const row = this.recent.get(text);
    if (row !== undefined) return row;
    const old = this.older.get(text);
    if (old !== undefined) this.set(text, old);
    return old;
  }

  set(text: string, row: T): void {
    if (this.length + text.length > this.limit) {
      this.older = this.recent;
      this.recent = new Map();
      this.length = 0;
    }
    this.recent.set(text, row);
    this.length += text.length;
  }

  clear(): void {
    this.recent.clear();
    this.older.clear();
    this.length = 0;
  }
}

/** Colons outside strings in one JSON row, or -1 when the row has escapes. */
export function countColons(bytes: Uint8Array, start: number, end: number): number {
  let colons = 0, outside = 1, escapes = 0;
  for (let i = start; i < end; i++) {
    const byte = bytes[i];
    outside ^= +(byte === QUOTE);
    colons += +(byte === COLON) & outside;
    escapes |= +(byte === BACKSLASH);
  }
  return escapes ? -1 : colons;
}

/** Entity key of the event row that starts at `start`. */
function entityIn(text: string, start: number): string {
  const from = text.indexOf('"entity":"', start) + 10;
  return text.slice(from, text.indexOf('"', from));
}

export class ReplayArchive implements ReplaySource {
  readonly manifest: Manifest;
  looks?: LookCollector;
  private reader: ZipReader<Blob>;
  private entries: Map<string, FileEntry>;
  private controller: AbortController;
  private cache: EntryCache;
  private readonly knownRows = new KnownRows<EntityState>();
  private constructor(manifest: Manifest, reader: ZipReader<Blob>, entries: Map<string, FileEntry>, controller: AbortController) {
    this.manifest = manifest;
    this.reader = reader;
    this.entries = entries;
    this.controller = controller;
    this.cache = new EntryCache(controller.signal);
  }
  static async open(blob: Blob, signal?: AbortSignal): Promise<ReplayArchive> {
    requireValue(blob.size <= MAX_ARCHIVE_BYTES, 'Replay exceeds the archive byte limit');
    const controller = new AbortController();
    const abort = () => controller.abort(signal?.reason);
    signal?.addEventListener('abort', abort, { once: true });
    if (signal?.aborted) abort();
    const reader = new ZipReader(new BoundedBlobReader(blob), { strictness: 'strict', filenameValidation: 'strict', checkCrc32: true, checkOverlappingEntry: true, signal: controller.signal, useWebWorkers: false });
    const entries = new Map<string, FileEntry>();
    try {
      controller.signal.throwIfAborted();
      for await (const item of reader.getEntriesGenerator()) {
        controller.signal.throwIfAborted();
        validatePath(item.filename);
        requireValue(entries.size < MAX_ENTRIES && !entries.has(item.filename), 'Duplicate or excess ZIP entries');
        requireValue(!item.directory && !item.symlink && !item.encrypted && (item.compressionMethod === 0 || item.compressionMethod === 8), 'Unsupported ZIP entry');
        requireValue(Number.isSafeInteger(item.offset) && item.offset >= 0 && item.offset < blob.size && Number.isSafeInteger(item.compressedSize) && item.compressedSize >= 0 && item.compressedSize <= blob.size - item.offset && Number.isSafeInteger(item.uncompressedSize) && item.uncompressedSize >= 0 && item.uncompressedSize <= MAX_ENTRY_BYTES, `Invalid ZIP entry sizes: ${item.filename} (offset ${item.offset}, compressed ${item.compressedSize}, decoded ${item.uncompressedSize})`);
        requireValue(item.version <= 45 && item.diskNumberStart === 0, `Unsupported ZIP version or split volume: ${item.filename}`);
        entries.set(item.filename, item as FileEntry);
      }
      requireValue(!(reader.warnings?.length), `ZIP metadata warning: ${(reader.warnings ?? []).map(warning => warning.filename ? `${warning.reason} (${warning.filename})` : warning.reason).join('; ')}`);
      const raw = entries.get('manifest.json');
      requireValue(raw && raw.uncompressedSize <= MAX_MANIFEST_BYTES, 'Missing or oversized manifest');
      const manifestBytes = raw.uncompressedSize;
      const bytes = await decodeEntry(raw, { path: 'manifest.json', bytes: manifestBytes, records: 1 }, MAX_MANIFEST_BYTES, controller.signal);
      let manifest: Manifest;
      try {
        const document = parseJson(bytes);
        validateManifest(document, manifestBytes);
        manifest = document;
      } catch (error) {
        throw atRecord('manifest.json', 0, error);
      }
      const archive = new ReplayArchive(manifest, reader, entries, controller);
      const declared = archive.indexes();
      requireValue(entries.size === declared.length + 1, `Unlisted or missing ZIP entries: ${entries.size} files, ${declared.length} listed`);
      requireValue(declared.reduce((total, index) => total + index.bytes, manifestBytes) <= MAX_TOTAL_ENTRY_BYTES, 'Archive decoded byte budget exceeded');
      for (const index of declared) requireValue(entries.get(index.path)?.uncompressedSize === index.bytes, `Missing entry or size mismatch: ${index.path}`);
      return archive;
    } catch (error) {
      controller.abort();
      entries.clear();
      // Keep the decode or validation error that caused the failure.
      try { await reader.close(); } catch { /* the original failure is the useful one */ }
      throw error;
    } finally {
      signal?.removeEventListener('abort', abort);
    }
  }
  private indexes(): EntryIndex[] {
    const m = this.manifest;
    return [...m.events, ...m.checkpoints.flatMap(cp => cp.entries), m.aux.players, ...m.aux.chat, ...m.aux.stats, ...m.aux.activity, ...Object.values(m.terrain ?? {})];
  }
  async bytes(index: EntryIndex, maximum = MAX_ENTRY_BYTES, signal = this.controller.signal): Promise<Uint8Array> {
    this.controller.signal.throwIfAborted();
    signal.throwIfAborted();
    const entry = this.entries.get(index.path);
    requireValue(entry, `Missing entry: ${index.path}`);
    return decodeEntry(entry, index, maximum, AbortSignal.any([signal, this.controller.signal]));
  }
  async json(index: EntryIndex, signal?: AbortSignal, maximum = MAX_ENTRY_BYTES): Promise<unknown> {
    return parseJson(await this.bytes(index, maximum, signal));
  }
  /** Records of a JSONL entry. With `rows`, a record whose text was read before
   * is the same object, and `check` runs only on the others. */
  async lines<T>(index: EntryIndex, signal?: AbortSignal, check?: (value: T) => void, rows?: KnownRows<T>): Promise<T[]> {
    const bytes = await this.bytes(index, MAX_ENTRY_BYTES, signal);
    const ends: number[] = [];
    let lineStart = 0;
    for (let end = bytes.indexOf(NEWLINE); end !== -1; end = bytes.indexOf(NEWLINE, lineStart)) {
      requireValue(end > lineStart && end - lineStart <= MAX_RECORD_BYTES && ends.length < MAX_COLLECTION, `${index.path}: Invalid JSONL record size/count`);
      ends.push(end);
      lineStart = end + 1;
    }
    requireValue(lineStart === bytes.length && ends.length === index.records, `${index.path}: JSONL line ending/record mismatch`);
    const text = UTF8_DECODER.decode(bytes);
    requireValue(text.charCodeAt(0) !== 0xfeff, 'JSON BOM is not permitted');
    const records: T[] = [];
    const context = signal ?? this.controller.signal;
    let start = 0, batch = 0, batchStart = performance.now();
    while (start < text.length) {
      const end = text.indexOf('\n', start), record = records.length;
      const line = text.slice(start, end), known = rows?.get(line);
      if (known !== undefined) records.push(known);
      else try {
        const value = parseJsonLine(line, countColons(bytes, record === 0 ? 0 : ends[record - 1] + 1, ends[record])) as T;
        check?.(value);
        rows?.set(line, value);
        records.push(value);
      } catch (error) {
        throw atRecord(index.path, record, error);
      }
      start = end + 1;
      batch++;
      if (this.shouldYield(index.path, signal, batch, batchStart)) {
        await this.pauseDecode(index.path, signal, context);
        batch = 0;
        batchStart = performance.now();
      }
    }
    return records;
  }
  /** Decode rows in bounded batches, yielding between batches. */
  private async decodeRows<T>(path: string, rows: readonly T[], signal: AbortSignal | undefined, step: (row: T, index: number) => void): Promise<void> {
    const context = signal ?? this.controller.signal;
    let batch = 0, batchStart = performance.now();
    for (let i = 0; i < rows.length; i++) {
      try {
        step(rows[i], i);
      } catch (error) {
        throw atRecord(path, i, error);
      }
      batch++;
      if (this.shouldYield(path, signal, batch, batchStart)) {
        await this.pauseDecode(path, signal, context);
        batch = 0;
        batchStart = performance.now();
      }
    }
  }
  /** True when the current batch used its row or time budget, or when an urgent
   * read must run before background prefetch continues. */
  private shouldYield(path: string, signal: AbortSignal | undefined, batch: number, batchStart: number): boolean {
    const urgent = signal !== undefined || this.cache.isUrgent(path);
    const pausedByUrgent = !urgent && this.cache.hasUrgent();
    return pausedByUrgent || (!urgent && batch >= DECODE_YIELD_ROWS) || performance.now() - batchStart >= DECODE_YIELD_MS;
  }
  private async pauseDecode(path: string, signal: AbortSignal | undefined, context: AbortSignal): Promise<void> {
    this.looks?.flush();
    this.controller.signal.throwIfAborted();
    context.throwIfAborted();
    do {
      await yieldControl();
      this.controller.signal.throwIfAborted();
      context.throwIfAborted();
    } while (signal === undefined && !this.cache.isUrgent(path) && this.cache.hasUrgent());
  }
  get cacheStats(): { bytes: number; entries: number; limit: number; pending: number } {
    return this.cache.stats;
  }
  get timingStats(): { coldDecodes: number; decodeMs: number } {
    return this.cache.timing;
  }
  async events(index: TimelineEntryIndex, signal?: AbortSignal): Promise<ReplayEvent[]> {
    return this.cache.load<ReplayEvent>(index, () => this.loadEvents(index, signal), signal);
  }
  async scan(index: TimelineEntryIndex, reader: EventReader): Promise<void> {
    const cached = this.cache.peek<ReplayEvent>(index);
    if (cached) { for (const event of cached) reader.read(event); return; }
    // The page waits for this, and playback needs the next entries only later.
    await this.cache.first(`scan ${index.path}`, () => this.scanRows(index, reader));
  }
  private async scanRows(index: TimelineEntryIndex, reader: EventReader): Promise<void> {
    const text = UTF8_DECODER.decode(await this.bytes(index)), signal = this.controller.signal;
    let batchStart = performance.now(), end: number;
    for (let start = 0; start < text.length; start = end + 1) {
      end = text.indexOf('\n', start);
      if (end < 0) end = text.length;
      // The exporter writes the kind first. A row with another order is parsed.
      if (text.startsWith('{"kind":"', start) && !text.startsWith('entity.spawn"', start + 9)
        && !(text.startsWith('entity.patch"', start + 9) && reader.watches(entityIn(text, start)))) continue;
      const event: unknown = JSON.parse(text.slice(start, end));
      validateEvent(event, this.manifest.durationMs);
      if (event.kind === 'entity.spawn') this.looks?.add(event.components);
      reader.read(event);
      if (performance.now() - batchStart >= DECODE_YIELD_MS) {
        await this.pauseDecode(index.path, signal, signal);
        batchStart = performance.now();
      }
    }
    this.looks?.flush();
  }
  prefetch(index: TimelineEntryIndex): boolean {
    return this.cache.prefetch(index, () => this.loadEvents(index));
  }
  prefetchCheckpoint(id: number): number {
    const shards = this.manifest.checkpoints[id]?.entries ?? [];
    return shards.filter(shard => this.cache.prefetch(shard, () => this.loadShard(shard))).length;
  }
  /** Every entry of a finished archive is there. */
  waitFor(): undefined { return undefined; }
  async activity(index: TimelineEntryIndex, signal?: AbortSignal): Promise<ActivityEvent[]> {
    return this.cache.load<ActivityEvent>(index, () => this.loadActivity(index, signal), signal);
  }
  private async loadActivity(index: TimelineEntryIndex, signal?: AbortSignal): Promise<ActivityEvent[]> {
    const records = await this.lines<ActivityEvent>(index, signal);
    // Activity rows carry their own contiguous sequence, independent of the
    // event cursors they describe.
    let previousSeq = index.firstSeq - 1, previousTime = 0;
    await this.decodeRows(index.path, records, signal, record => {
      validateActivity(record, this.manifest.durationMs);
      requireValue(record.seq === previousSeq + 1 && record.tMs >= previousTime, 'Entry activity sequence/time regression');
      previousSeq = record.seq;
      previousTime = record.tMs;
    });
    const first = records[0], last = records.at(-1);
    requireValue(first && last && first.seq === index.firstSeq && last.seq === index.lastSeq && first.tMs === index.firstTMs && last.tMs === index.lastTMs, `${index.path}: Entry bounds mismatch`);
    return records;
  }
  private async loadEvents(index: TimelineEntryIndex, signal?: AbortSignal): Promise<ReplayEvent[]> {
    const records = await this.lines<ReplayEvent>(index, signal);
    let previousSeq = -1, previousTime = 0;
    await this.decodeRows(index.path, records, signal, record => {
      validateEvent(record, this.manifest.durationMs);
      if (record.kind === 'entity.spawn') this.looks?.add(record.components);
      requireValue(record.seq > previousSeq && record.tMs >= previousTime, 'Entry event sequence/time regression');
      if (index.path.startsWith('events/') && previousSeq !== -1) requireValue(record.seq === previousSeq + 1, 'Entry sequence gap');
      if (index.path.startsWith('aux/chat/')) requireValue(record.kind === 'chat.message', 'Wrong chat entry kind');
      if (index.path.startsWith('aux/stats/')) requireValue(record.kind === 'stat.event', 'Wrong stat entry kind');
      previousSeq = record.seq;
      previousTime = record.tMs;
    });
    this.looks?.flush();
    const first = records[0], last = records.at(-1);
    requireValue(first && last && first.seq === index.firstSeq && last.seq === index.lastSeq && first.tMs === index.firstTMs && last.tMs === index.lastTMs, `${index.path}: Entry bounds mismatch`);
    return records;
  }
  async players(signal?: AbortSignal): Promise<PlayerCatalog> {
    // Rust caps this one-document entry at MAX_PLAYER_CATALOG_BYTES (64 MiB).
    const catalog = await this.json(this.manifest.aux.players, signal, MAX_PLAYER_CATALOG_BYTES);
    try {
      validatePlayers(catalog);
    } catch (error) {
      throw atRecord('aux/players.json', 0, error);
    }
    const players = catalog as PlayerCatalog;
    requireValue(players.players.length === this.manifest.aux.players.records, 'Player catalog count differs from the manifest');
    const lastSeq = this.manifest.events.at(-1)?.lastSeq ?? -1;
    for (const player of players.players) for (const observation of player.observations) {
      requireValue(observation.tMs <= this.manifest.durationMs && observation.seq <= lastSeq, 'Player observation outside timeline');
    }
    return players;
  }
  async checkpoint(index: number, signal?: AbortSignal): Promise<CheckpointChange> {
    const rows: EntityState[] = [], networks = new Set<string>();
    let previous = '';
    for (const shard of this.manifest.checkpoints[index].entries) {
      const shardRows = await this.cache.load<EntityState>(shard, () => this.loadShard(shard, signal), signal);
      await this.decodeRows(shard.path, shardRows, signal, row => {
        const network = row.entity.split(':')[0];
        requireValue(row.entity > previous && !networks.has(network), 'Checkpoint keys/networks not sorted and unique');
        previous = row.entity;
        networks.add(network);
        rows.push(row);
      });
    }
    return { from: 0, changed: rows, removed: [] };
  }
  private async loadShard(shard: EntryIndex, signal?: AbortSignal): Promise<EntityState[]> {
    const rows = await this.lines<EntityState>(shard, signal, row => {
      validateEntity(row);
      this.looks?.add(row.components);
    }, this.knownRows);
    this.looks?.flush();
    return rows;
  }
  async terrain(signal?: AbortSignal): Promise<TerrainData | null> {
    const t = this.manifest.terrain;
    if (!t) return null;
    const metadata = await this.json(t.metadata, signal, MAX_RECORD_BYTES) as TerrainMetadata;
    try {
      object({
        version: literal(1),
        width: integer(2, MAX_TERRAIN_HEIGHT_SIDE),
        height: integer(2, MAX_TERRAIN_HEIGHT_SIDE),
        origin: vector(3),
        stepX: vector(3),
        stepZ: vector(3),
        heightEncoding: literal('float32-le-metres'),
        heightOrder: literal('row-z-column-x'),
        surfaceWidth: integer(1, MAX_TERRAIN_SURFACE),
        surfaceHeight: integer(1, MAX_TERRAIN_SURFACE),
        surfaceOrder: literal('row-z-column-x'),
      })(metadata);
    } catch (error) {
      throw atRecord('terrain/metadata.json', 0, error);
    }
    requireValue(t.heights.bytes === metadata.width * metadata.height * 4, `${t.heights.path}: Terrain height byte count mismatch`);
    const raw = await this.bytes(t.heights, MAX_ENTRY_BYTES, signal), heights = new Float32Array(metadata.width * metadata.height), view = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
    for (let i = 0; i < heights.length; i++) {
      const h = view.getFloat32(i * 4, true);
      requireValue(Number.isFinite(h), `${t.heights.path}: Nonfinite terrain height`);
      heights[i] = h;
    }
    // The writer stores the PNG uncompressed; the reader keeps that rule.
    requireValue(this.entries.get(t.surface.path)?.compressionMethod === 0, `${t.surface.path}: Terrain surface must be STORED`);
    const surface = await this.bytes(t.surface, MAX_ENTRY_BYTES, signal), png = new DataView(surface.buffer, surface.byteOffset, surface.byteLength);
    requireValue(surface.length >= 33 && png.getUint32(0) === 0x89504e47 && png.getUint32(4) === 0x0d0a1a0a && png.getUint32(8) === 13 && png.getUint32(12) === 0x49484452 && png.getUint32(16) === metadata.surfaceWidth && png.getUint32(20) === metadata.surfaceHeight && surface[24] === 8 && [2, 6].includes(surface[25]) && surface[26] === 0 && surface[27] === 0 && surface[28] === 0, `${t.surface.path}: Unsupported PNG terrain surface`);
    return { metadata, heights, surface };
  }
  async close(): Promise<void> {
    this.controller.abort();
    this.cache.clear();
    this.knownRows.clear();
    this.entries.clear();
    await this.reader.close();
  }
}
