import { BlobReader, ZipReader, type FileEntry } from '@zip.js/zip.js';
import type { ActivityEvent, EntryIndex, Manifest, PlayerCatalog, TimelineEntryIndex, ReplayEvent, EntityState, TerrainData, TerrainMetadata } from './types.ts';
import { EntryCache } from './archiveCache.ts';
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
export class ReplayArchive {
  readonly manifest: Manifest;
  private reader: ZipReader<Blob>;
  private entries: Map<string, FileEntry>;
  private controller: AbortController;
  private cache: EntryCache;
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
  async lines<T>(index: EntryIndex, signal?: AbortSignal): Promise<T[]> {
    const bytes = await this.bytes(index, MAX_ENTRY_BYTES, signal);
    let lineStart = 0, lineCount = 0;
    for (let i = 0; i < bytes.length; i++) if (bytes[i] === 10) {
      requireValue(i > lineStart && i - lineStart <= MAX_RECORD_BYTES && ++lineCount <= MAX_COLLECTION, `${index.path}: Invalid JSONL record size/count`);
      lineStart = i + 1;
    }
    requireValue(lineStart === bytes.length && lineCount === index.records, `${index.path}: JSONL line ending/record mismatch`);
    const text = UTF8_DECODER.decode(bytes);
    requireValue(text.charCodeAt(0) !== 0xfeff, 'JSON BOM is not permitted');
    const records: T[] = [];
    const context = signal ?? this.controller.signal;
    let start = 0, batch = 0, batchStart = performance.now();
    while (start < text.length) {
      const end = text.indexOf('\n', start);
      try {
        records.push(parseJsonLine(text.slice(start, end)) as T);
      } catch (error) {
        throw atRecord(index.path, records.length, error);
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
  prefetch(index: TimelineEntryIndex): boolean {
    return this.cache.prefetch(index, () => this.loadEvents(index));
  }
  /** Prefetch a checkpoint shard and cache it. */
  prefetchShard(shard: EntryIndex): boolean {
    return this.cache.prefetch(shard, () => this.loadShard(shard));
  }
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
      requireValue(record.seq > previousSeq && record.tMs >= previousTime, 'Entry event sequence/time regression');
      if (index.path.startsWith('events/') && previousSeq !== -1) requireValue(record.seq === previousSeq + 1, 'Entry sequence gap');
      if (index.path.startsWith('aux/chat/')) requireValue(record.kind === 'chat.message', 'Wrong chat entry kind');
      if (index.path.startsWith('aux/stats/')) requireValue(record.kind === 'stat.event', 'Wrong stat entry kind');
      previousSeq = record.seq;
      previousTime = record.tMs;
    });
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
  async checkpoint(index: number, signal?: AbortSignal): Promise<EntityState[]> {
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
    return rows;
  }
  private async loadShard(shard: EntryIndex, signal?: AbortSignal): Promise<EntityState[]> {
    const records = await this.lines<EntityState>(shard, signal);
    await this.decodeRows(shard.path, records, signal, (row) => validateEntity(row));
    return records;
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
    this.entries.clear();
    await this.reader.close();
  }
}
