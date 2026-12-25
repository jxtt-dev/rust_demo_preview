import { requireValue } from './checks.ts';
import type { EntryIndex } from './types.ts';

/** Decoded-entry cache budget in encoded entry bytes. One entry is at most
 * MAX_ENTRY_BYTES, so every entry fits and only older entries are evicted. */
export const CACHE_LIMIT = 268_435_456;
/** Concurrent prefetch decodes allowed ahead of the playhead. */
export const MAX_PENDING_DECODES = 2;

/** Decoded rows of one archive: a byte-bounded LRU, one shared decode per path,
 * and background prefetches that yield to urgent reads. `abort` is the archive's
 * lifetime signal; once it aborts, no decode result is cached. */
export class EntryCache {
  private readonly abort: AbortSignal;
  private readonly limit: number;
  private readonly rows = new Map<string, { rows: unknown[]; bytes: number }>();
  private readonly pending = new Map<string, Promise<unknown[]>>();
  private readonly urgentKeys = new Set<string>();
  private cachedBytes = 0;
  private coldDecodes = 0;
  private decodeMs = 0;

  constructor(abort: AbortSignal, limit = CACHE_LIMIT) {
    this.abort = abort;
    this.limit = limit;
  }

  get stats(): { bytes: number; entries: number; limit: number; pending: number } {
    return { bytes: this.cachedBytes, entries: this.rows.size, limit: this.limit, pending: this.pending.size };
  }

  get timing(): { coldDecodes: number; decodeMs: number } {
    return { coldDecodes: this.coldDecodes, decodeMs: this.decodeMs };
  }

  isUrgent(path: string): boolean {
    return this.urgentKeys.has(path);
  }

  hasUrgent(): boolean {
    return this.urgentKeys.size > 0;
  }

  /** Cached rows for `index`, decoding them once. A read with `signal` is urgent. */
  async load<T>(index: EntryIndex, decode: () => Promise<T[]>, signal?: AbortSignal): Promise<T[]> {
    this.abort.throwIfAborted(); signal?.throwIfAborted();
    const key = index.path;
    const hit = this.rows.get(key);
    if (hit) { this.rows.delete(key); this.rows.set(key, hit); return hit.rows as T[]; }
    const existing = this.pending.get(key) as Promise<T[]> | undefined;
    if (existing) {
      if (signal === undefined) return existing;
      this.urgentKeys.add(key);
      return existing.finally(() => { this.urgentKeys.delete(key); });
    }
    const started = performance.now();
    const task = decode().then(rows => {
      this.abort.throwIfAborted(); signal?.throwIfAborted();
      this.coldDecodes++; this.decodeMs += performance.now() - started;
      this.remember(key, rows as unknown[], index.bytes);
      return rows;
    }).finally(() => { this.pending.delete(key); });
    this.pending.set(key, task as Promise<unknown[]>);
    if (signal === undefined) return task;
    this.urgentKeys.add(key);
    return task.finally(() => { this.urgentKeys.delete(key); });
  }

  /** Run a read while background decodes pause. */
  async first<T>(key: string, read: () => Promise<T>): Promise<T> {
    this.urgentKeys.add(key);
    try { return await read(); } finally { this.urgentKeys.delete(key); }
  }

  /** Cached rows of `index`, without a decode. */
  peek<T>(index: EntryIndex): T[] | undefined {
    return this.rows.get(index.path)?.rows as T[] | undefined;
  }

  /** Start a background decode without waiting; false when it was skipped. */
  prefetch<T>(index: EntryIndex, decode: () => Promise<T[]>): boolean {
    if (this.rows.has(index.path) || this.pending.has(index.path) || this.pending.size >= MAX_PENDING_DECODES) return false;
    void this.load(index, decode).catch(error => {
      // A close aborts every pending decode; that is not a prefetch failure.
      if ((error as { name?: string } | null)?.name === 'AbortError') return;
      console.warn(`prefetch failed: ${index.path}`, error);
    });
    return true;
  }

  clear(): void {
    this.rows.clear();
    this.pending.clear();
    this.urgentKeys.clear();
    this.cachedBytes = 0;
    this.coldDecodes = 0;
    this.decodeMs = 0;
  }

  private remember(key: string, rows: unknown[], bytes: number): void {
    this.rows.delete(key);
    while (this.cachedBytes + bytes > this.limit && this.rows.size) {
      const oldest = this.rows.entries().next();
      requireValue(!oldest.done, 'Cache eviction found no entry');
      const [evictedKey, evicted] = oldest.value;
      this.cachedBytes -= evicted.bytes;
      this.rows.delete(evictedKey);
    }
    this.rows.set(key, { rows, bytes });
    this.cachedBytes += bytes;
  }
}
