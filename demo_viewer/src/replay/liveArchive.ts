// A demo that plays while the launcher decodes it. The launcher's viewer server
// holds the decoded timeline; docs/live-playback.md describes the requests. The
// data comes from the same program version as this page, so it is checked for
// its structure, not against the whole replay format. A .rustpack file holds the
// same data, so it plays here too, and PackedFile checks its content.

import type { LookCollector } from './looks.ts';
import type { ActivityEvent, CheckpointIndex, DecorPlacement, EntityState, Manifest, PlayerCatalog, ReplayEvent, TerrainData, TerrainMetadata, TimelineEntryIndex } from './types.ts';
import type { CheckpointChange, EventReader, LiveDemoRef, ReplayInput, ReplaySource } from './source.ts';
import { EntryCache } from './archiveCache.ts';
import { requireValue } from './checks.ts';
import { CHECKPOINT_INTERVAL_MS } from './limits.ts';
import { POSE_LOOKAHEAD_MS } from './pose.ts';
import { splitChunks, unpackRows } from './packedRows.ts';
import { type PackSource, PackedFile, fileSource, isPackName } from './packedFile.ts';

/** A packed row takes about a sixth of its JSON text, which the cache budget
 * counts because it predicts the memory of the decoded row. */
const JSON_BYTES_PER_PACKED = 6;

/** Entry of a part that has its own request instead of an archive path. */
const NO_ENTRY = { path: '', bytes: 0, records: 0 };

/** One line of the update stream. */
export type LiveUpdate =
  /** The session is a pack file of this size. */
  | { type: 'file'; bytes: number }
  | { type: 'open'; manifest: Manifest }
  | { type: 'events'; entries: [number, number, number, number, number, number][]; chat: ReplayEvent[] }
  | { type: 'activity'; rows: ActivityEvent[] }
  | { type: 'checkpoint'; tMs: number; afterSeq: number; entities: number }
  | { type: 'players'; players: PlayerCatalog['players']; recorderId: string | null }
  | { type: 'terrain'; present: boolean; decor: DecorPlacement[]; warnings: string[] }
  | { type: 'done'; coverage: Manifest['coverage'] }
  | { type: 'error'; message: string };

/** Sends one request to the launcher; tests replace it. */
export type LiveFetch = (path: string, init?: RequestInit) => Promise<Response>;

const browserFetch: LiveFetch = (path, init) => globalThis.fetch(new URL(path, globalThis.location.origin), init);

const NO_LAUNCHER = 'A .dem file plays only in the viewer that the launcher starts. Start the viewer in Rust Demo Preview, or export the demo to a .rustreplay file.';

/** Error of a failed reply, with the launcher's text when it sent one. */
async function failure(response: Response): Promise<Error> {
  if (response.headers.get('content-type')?.startsWith('application/json')) {
    const reply = await response.json() as { error?: unknown };
    if (typeof reply.error === 'string') return new Error(reply.error);
  }
  return new Error(`${NO_LAUNCHER} (HTTP ${response.status})`);
}

/** Open the update stream, which keeps the session. */
async function connect(session: string, fetch: LiveFetch, signal: AbortSignal): Promise<AsyncGenerator<LiveUpdate>> {
  const stream = await fetch(`/api/live/${session}/updates?from=0`, { signal });
  if (!stream.ok || !stream.body) throw await failure(stream);
  return readLines(stream.body);
}

/** Bytes of a pack file that the launcher serves. */
function serverSource(session: string, bytes: number, fetch: LiveFetch, signal: AbortSignal): PackSource {
  return {
    size: bytes,
    read: async (from, to) => {
      const response = await fetch(`/api/live/${session}/file?from=${from}&to=${to}`, { signal });
      if (!response.ok) throw await failure(response);
      return new Uint8Array(await response.arrayBuffer());
    },
  };
}

/** Update lines that are known already. */
async function* replay(updates: readonly LiveUpdate[]): AsyncGenerator<LiveUpdate> {
  await Promise.resolve();
  yield* updates;
}

/** Late parts of an open demo, for the page. */
export interface LiveListener {
  /** The terrain load ended. `null` means that the demo plays without terrain. */
  terrain(data: TerrainData | null): void;
  /** Coverage, recorder, or the player catalog changed. */
  details(manifest: Manifest, players: PlayerCatalog): void;
}

export class LiveArchive implements ReplaySource {
  readonly manifest: Manifest;
  looks?: LookCollector;
  /** Session id for a second worker of this page; a picked file needs none. */
  readonly session: string | undefined;
  private readonly fetch: LiveFetch;
  private readonly controller: AbortController;
  private readonly cache: EntryCache;
  private readonly inline = new Map<string, readonly unknown[]>();
  private readonly chunkOf = new Map<string, number>();
  private catalog: PlayerCatalog = { players: [] };
  private catalogReady = false;
  private readonly file: PackedFile | undefined;
  private terrainState: 'pending' | 'present' | 'absent' = 'pending';
  /** The first frame already had the terrain. */
  private terrainSent = false;
  private terrainEnd: () => void = () => undefined;
  private readonly terrainReported = new Promise<void>(resolve => { this.terrainEnd = resolve; });
  /** Event time up to which every row of every kind has arrived. */
  private complete = -1;
  private ended = false;
  private failed: Error | undefined;
  private waiting: { test: () => boolean; resolve: () => void }[] = [];
  private listener: LiveListener | undefined;

  private constructor(manifest: Manifest, session: string | undefined, fetch: LiveFetch, controller: AbortController, file?: PackedFile) {
    this.manifest = manifest;
    this.session = session;
    this.fetch = fetch;
    this.controller = controller;
    this.file = file;
    this.cache = new EntryCache(controller.signal);
  }

  /** Open a demo and wait for its first frame. */
  static async open(input: ReplayInput, signal?: AbortSignal, fetch: LiveFetch = browserFetch): Promise<LiveArchive> {
    const controller = new AbortController();
    const abort = (): void => controller.abort(signal?.reason);
    signal?.addEventListener('abort', abort, { once: true });
    if (signal?.aborted) abort();
    try {
      const picked = input instanceof File && isPackName(input.name) ? input : undefined;
      const session = picked ? undefined : await LiveArchive.start(input, fetch, controller.signal);
      let file = picked && await PackedFile.open(fileSource(picked));
      let lines = session === undefined ? undefined : await connect(session, fetch, controller.signal);
      let first = await lines?.next();
      if (session !== undefined && lines && first?.value?.type === 'file') {
        // Nothing follows this line, but reading on keeps the session open.
        void lines.next().catch(() => undefined);
        file = await PackedFile.open(serverSource(session, first.value.bytes, fetch, controller.signal));
      }
      if (file) {
        lines = replay(file.updates);
        first = await lines.next();
      }
      if (!lines || !first) throw new Error('The launcher sent no demo header');
      if (first.done || first.value.type !== 'open') throw new Error('The launcher sent no demo header');
      const { manifest } = first.value;
      manifest.events = [];
      manifest.checkpoints = [{ tMs: 0, afterSeq: -1, entities: 0, entries: [] }];
      manifest.aux = { players: NO_ENTRY, chat: [], stats: [], activity: [] };
      // The page reads null as "map not found", which is not known yet.
      manifest.terrain = { metadata: NO_ENTRY, heights: NO_ENTRY, surface: NO_ENTRY };
      const archive = new LiveArchive(manifest, session, fetch, controller, file);
      void archive.follow(lines);
      await archive.until(() => archive.catalogReady);
      // A demo without a single playable event cannot show anything.
      if (archive.failed && !manifest.events.length) throw archive.failed;
      return archive;
    } catch (error) {
      controller.abort();
      throw error;
    } finally {
      signal?.removeEventListener('abort', abort);
    }
  }

  private static async start(input: ReplayInput, fetch: LiveFetch, signal: AbortSignal): Promise<string> {
    let request: [string, BodyInit | undefined];
    if (input instanceof Blob) request = ['/api/live', input];
    else {
      const { demo, session } = input satisfies LiveDemoRef;
      if (session !== undefined) return session;
      request = [`/api/live?demo=${encodeURIComponent(demo ?? input.name)}`, undefined];
    }
    let response: Response;
    try {
      response = await fetch(request[0], { method: 'POST', body: request[1] ?? null, signal });
    } catch (error) {
      if (signal.aborted) throw error;
      throw new Error(NO_LAUNCHER, { cause: error });
    }
    if (!response.ok) throw await failure(response);
    const reply = await response.json() as { id?: unknown };
    if (typeof reply.id !== 'string' || !/^[0-9a-f]{32}$/.test(reply.id)) throw new Error(NO_LAUNCHER);
    return reply.id;
  }

  /** Apply updates until the stream ends. The open stream keeps the session, so
   * it is also read after the last update. */
  private async follow(lines: AsyncGenerator<LiveUpdate>): Promise<void> {
    try {
      for await (const update of lines) {
        this.apply(update);
        this.wake();
      }
      if (!this.ended) throw new Error('The launcher closed the demo');
    } catch (error) {
      if (this.controller.signal.aborted || this.ended) return;
      this.stop(error instanceof Error ? error : new Error(String(error)));
      this.wake();
    }
  }

  private apply(update: LiveUpdate): void {
    const { events, checkpoints, aux, coverage } = this.manifest;
    switch (update.type) {
      case 'file':
      case 'open': throw new Error('The launcher sent two demo headers');
      case 'events': {
        this.markComplete();
        for (const [firstTMs, lastTMs, firstSeq, lastSeq, records, bytes] of update.entries) {
          const last = events.at(-1);
          requireValue(firstSeq === (last?.lastSeq ?? -1) + 1 && lastSeq - firstSeq === records - 1 && firstTMs >= (last?.lastTMs ?? 0) && lastTMs >= firstTMs, 'The launcher sent events out of order');
          const path = `live/events/${events.length}`;
          this.chunkOf.set(path, events.length);
          events.push({ path, bytes: bytes * JSON_BYTES_PER_PACKED, records, firstTMs, lastTMs, firstSeq, lastSeq });
        }
        this.addInline(aux.chat, 'chat', update.chat);
        return;
      }
      case 'activity':
        this.addInline(aux.activity, 'activity', update.rows);
        this.markComplete();
        return;
      case 'checkpoint': {
        this.markComplete();
        const { tMs, afterSeq, entities } = update;
        requireValue(tMs === checkpoints.length * CHECKPOINT_INTERVAL_MS, 'The launcher sent a checkpoint out of order');
        checkpoints.push({ tMs, afterSeq, entities, entries: [] } satisfies CheckpointIndex);
        return;
      }
      case 'players':
        this.catalog = { players: update.players };
        this.manifest.demo.recorderId = update.recorderId;
        this.catalogReady = true;
        return;
      case 'terrain':
        this.terrainState = update.present ? 'present' : 'absent';
        if (!update.present) this.manifest.terrain = null;
        this.manifest.decor = update.decor;
        coverage.warnings.push(...update.warnings);
        void this.sendTerrain();
        return;
      case 'done':
        this.manifest.coverage = { ...update.coverage, warnings: [...update.coverage.warnings, ...coverage.warnings] };
        this.markComplete();
        this.ended = true;
        this.sendDetails();
        return;
      case 'error':
        this.stop(new Error(update.message));
        return;
    }
  }

  /** Every row before the newest event has arrived. One decode step sends its
   * events before its activity rows, so the next update confirms the events. */
  private markComplete(): void {
    this.complete = this.manifest.events.at(-1)?.lastTMs ?? this.complete;
  }

  /** The decode ended early. The part before it stays playable. */
  private stop(error: Error): void {
    this.failed = error;
    this.markComplete();
    this.ended = this.catalogReady = true;
    this.manifest.coverage.warnings.push(`The demo is incomplete: ${error.message}`);
    this.sendDetails();
  }

  private addInline(list: TimelineEntryIndex[], kind: string, rows: readonly { tMs: number; seq: number }[]): void {
    const first = rows[0], last = rows.at(-1);
    if (!first || !last) return;
    const path = `live/${kind}/${list.length}`;
    this.inline.set(path, rows);
    list.push({ path, bytes: 0, records: rows.length, firstTMs: first.tMs, lastTMs: last.tMs, firstSeq: first.seq, lastSeq: last.seq });
  }

  // ---------------------- waiting ----------------------

  private wake(): void {
    const waiting = this.waiting;
    this.waiting = [];
    for (const entry of waiting) {
      if (entry.test()) entry.resolve();
      else this.waiting.push(entry);
    }
  }

  private async until(test: () => boolean, signal?: AbortSignal): Promise<void> {
    const abort = signal ? AbortSignal.any([signal, this.controller.signal]) : this.controller.signal;
    abort.throwIfAborted();
    if (test()) return;
    await new Promise<void>((resolve, reject) => {
      const cancel = (): void => {
        this.waiting = this.waiting.filter(other => other !== entry);
        reject(abort.reason as Error);
      };
      const entry = {
        test,
        resolve: (): void => {
          abort.removeEventListener('abort', cancel);
          resolve();
        },
      };
      abort.addEventListener('abort', cancel, { once: true });
      this.waiting.push(entry);
    });
  }

  /** True when the state at `tMs`, with its look-ahead, needs no further data. */
  private covers(tMs: number): boolean {
    return this.ended || (this.complete > tMs + POSE_LOOKAHEAD_MS && this.manifest.checkpoints.length > Math.floor(tMs / CHECKPOINT_INTERVAL_MS));
  }

  waitFor(tMs: number, signal?: AbortSignal): Promise<void> | undefined {
    return this.covers(tMs) ? undefined : this.until(() => this.covers(tMs), signal);
  }

  // ---------------------- rows ----------------------

  get timingStats(): { coldDecodes: number; decodeMs: number } { return this.cache.timing; }

  private async body(path: string, signal: AbortSignal | undefined): Promise<Uint8Array<ArrayBuffer>> {
    const abort = signal ? AbortSignal.any([signal, this.controller.signal]) : this.controller.signal;
    const response = await this.fetch(`/api/live/${this.session}/${path}`, { signal: abort });
    if (!response.ok) throw await failure(response);
    return new Uint8Array(await response.arrayBuffer());
  }

  private async loadChunk(index: TimelineEntryIndex, signal?: AbortSignal): Promise<ReplayEvent[]> {
    const chunk = this.chunkOf.get(index.path);
    if (chunk === undefined) throw new Error(`Unknown live entry: ${index.path}`);
    const rows = this.file ? await this.file.events(chunk) : unpackRows(await this.body(`events?from=${chunk}&to=${chunk}`, signal)) as ReplayEvent[];
    requireValue(rows.length === index.records && rows[0]?.seq === index.firstSeq && rows.at(-1)?.seq === index.lastSeq, `${index.path}: Entry bounds mismatch`);
    for (const row of rows) if (row.kind === 'entity.spawn') this.looks?.add(row.components);
    this.looks?.flush();
    return rows;
  }

  async events(index: TimelineEntryIndex, signal?: AbortSignal): Promise<ReplayEvent[]> {
    const rows = this.inline.get(index.path);
    if (rows) return rows as ReplayEvent[];
    return this.cache.load<ReplayEvent>(index, () => this.loadChunk(index, signal), signal);
  }

  /** Packed rows unpack fast, and playback needs them soon. */
  async scan(index: TimelineEntryIndex, reader: EventReader): Promise<void> {
    for (const event of await this.events(index)) reader.read(event);
  }

  activity(index: TimelineEntryIndex): Promise<ActivityEvent[]> {
    return Promise.resolve((this.inline.get(index.path) ?? []) as ActivityEvent[]);
  }

  prefetch(index: TimelineEntryIndex): boolean {
    return this.cache.prefetch(index, () => this.loadChunk(index));
  }

  /** The launcher answers a checkpoint as a small change, so none is read ahead. */
  prefetchCheckpoint(): number { return 0; }

  async checkpoint(id: number, signal?: AbortSignal, base = 0): Promise<CheckpointChange> {
    const change = this.file ? await this.file.checkpoint(id, base) : await this.serverCheckpoint(id, base, signal);
    for (const row of change.changed) this.looks?.add(row.components);
    this.looks?.flush();
    return change;
  }

  private async serverCheckpoint(id: number, base: number, signal: AbortSignal | undefined): Promise<CheckpointChange> {
    const [removed, ...changed] = splitChunks(await this.body(`checkpoint?base=${base}&index=${id}`, signal)).map(unpackRows);
    if (removed === undefined) throw new Error('The launcher sent an empty checkpoint');
    return { from: base, removed: removed as string[], changed: changed.flat() as EntityState[] };
  }

  players(): Promise<PlayerCatalog> { return Promise.resolve(this.catalog); }

  // ---------------------- late parts ----------------------

  /** Report the terrain and later details to `listener`. */
  listen(listener: LiveListener): void {
    this.listener = listener;
    void this.sendTerrain();
    if (this.ended) this.sendDetails();
  }

  private sendDetails(): void {
    this.listener?.details(this.manifest, this.catalog);
  }

  private async sendTerrain(): Promise<void> {
    const { listener } = this;
    if (this.terrainSent) this.terrainEnd();
    if (!listener || this.terrainState === 'pending' || this.terrainSent) return;
    let data: TerrainData | null = null;
    try {
      data = await this.terrain();
    } catch (error) {
      if (this.controller.signal.aborted) return;
      this.manifest.terrain = null;
      this.manifest.coverage.warnings.push(`Terrain could not load: ${error instanceof Error ? error.message : String(error)}`);
    }
    listener.terrain(data);
    this.sendDetails();
    this.terrainEnd();
  }

  /** Settles when the terrain was reported, or after `maximumMs`. Work that can
   * wait leaves the worker and the connection to the terrain until then. */
  terrainSettled(maximumMs: number): Promise<void> {
    return Promise.race([this.terrainReported, new Promise<void>(resolve => { setTimeout(resolve, maximumMs); })]);
  }

  /** Terrain that has loaded so far; null while it is pending or absent. */
  async terrain(signal?: AbortSignal): Promise<TerrainData | null> {
    if (this.terrainState !== 'present') return null;
    this.terrainSent = true;
    const { file } = this;
    const [metadata, heights, surface] = await Promise.all((['metadata', 'heights', 'surface'] as const).map((part, i) => file ? file.terrain(i as 0 | 1 | 2) : this.body(`terrain/${part}`, signal)));
    const facts = JSON.parse(new TextDecoder().decode(metadata)) as TerrainMetadata;
    requireValue(heights.byteLength === facts.width * facts.height * 4, 'Terrain height byte count mismatch');
    // The heights are little-endian, as is every platform that runs the viewer.
    return { metadata: facts, heights: new Float32Array(heights.buffer), surface };
  }

  close(): Promise<void> {
    this.controller.abort();
    this.cache.clear();
    this.inline.clear();
    return Promise.resolve();
  }
}

/** Parse the update stream, one JSON object per line. */
async function* readLines(body: ReadableStream<Uint8Array<ArrayBuffer>>): AsyncGenerator<LiveUpdate> {
  const reader = body.getReader(), decoder = new TextDecoder('utf-8', { fatal: true });
  // A long line arrives in many pieces; joining them once keeps this linear.
  let pieces: string[] = [];
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return;
    const text = decoder.decode(value, { stream: true });
    let start = 0;
    for (let end = text.indexOf('\n'); end !== -1; end = text.indexOf('\n', start)) {
      const line = pieces.join('') + text.slice(start, end);
      pieces = [];
      start = end + 1;
      yield JSON.parse(line) as LiveUpdate;
    }
    if (start < text.length) pieces.push(text.slice(start));
  }
}
