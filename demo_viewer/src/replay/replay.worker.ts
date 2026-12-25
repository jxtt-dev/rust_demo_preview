import { ReplayArchive } from './archive.ts';
import { readEarlyBases } from './earlyBases.ts';
import { LiveArchive } from './liveArchive.ts';
import { LookCollector } from './looks.ts';
import { RowMirror } from './rowMirror.ts';
import { isLiveInput, type LiveDemoRef, type ReplaySource } from './source.ts';
import { ReplayEngine } from './engine.ts';
import type {
  AdvanceDelta, ChatEvent, EngineTiming, EntityState, ReplyTiming, Snapshot, TimelineEntryIndex, WorkerReply, WorkerRequest,
} from './types.ts';

type WorkerHost = { onmessage: ((event: MessageEvent<WorkerRequest>) => void) | null; postMessage: (data: WorkerReply, transfer?: Transferable[]) => void };
// Use globalThis so postMessage keeps its native binding.
const host = globalThis as unknown as WorkerHost;
/** Rows buffered before one log-export message. */
const LOG_FLUSH_ROWS = 50_000;
/** Rows in one message to the page. Unpacking this many takes about one frame. */
const ROWS_PER_MESSAGE = 2000;
/** Longest wait of the early bases for the terrain of a live demo. */
const TERRAIN_WAIT_MS = 1500;
/** Requests that may queue for the engine. Control messages act at once. */
type PendingRequest = Exclude<WorkerRequest, { type: 'close' } | { type: 'timing' } | { type: 'cancel' }>;

/** The archive surface the worker uses. */
export type WorkerArchive = Pick<ReplaySource, 'manifest' | 'timingStats' | 'close' | 'terrain' | 'players' | 'events' | 'activity' | 'scan'> & Partial<Pick<ReplaySource, 'waitFor' | 'session' | 'listen' | 'looks' | 'terrainSettled'>>;

/** The engine surface the worker uses. ReplayEngine satisfies it. */
export interface WorkerEngine {
  readonly afterSeq: number;
  canAdvance(target: number): boolean;
  enableTiming(on: boolean): void;
  takeTiming(): EngineTiming;
  seek(target: number, signal?: AbortSignal): Promise<Snapshot>;
  advance(target: number, signal?: AbortSignal, speed?: number): Promise<AdvanceDelta>;
}

export interface WorkerDeps<A extends WorkerArchive> {
  openArchive(file: Blob | LiveDemoRef, signal: AbortSignal): Promise<A>;
  createEngine(archive: A): WorkerEngine;
  post(reply: WorkerReply, transfer?: Transferable[]): void;
}

/** Message pump of the replay worker. The archive and engine factories are
 * injected so tests can hold or abort one request. */
export class WorkerCore<A extends WorkerArchive = ReplaySource> {
  private readonly deps: WorkerDeps<A>;
  private archive: A | undefined;
  private engine: WorkerEngine | undefined;
  private active: AbortController | undefined;
  private pending: PendingRequest | undefined;
  private running = false;
  private closed = false;
  private timingEnabled = false;

  constructor(deps: WorkerDeps<A>) {
    this.deps = deps;
  }

  private takeReplyTiming(): ReplyTiming | undefined {
    if (!this.timingEnabled) return undefined;
    return {
      engine: this.engine?.takeTiming() ?? { reduceMs: 0, chatMs: 0, endpointsMs: 0, checkpointMs: 0, activityMs: 0 },
      archive: this.archive?.timingStats ?? { coldDecodes: 0, decodeMs: 0 },
    };
  }

  /** Stream one aux log to the client as JSONL messages. */
  private async exportLog(
    file: Blob | LiveDemoRef,
    generation: number,
    signal: AbortSignal,
    reply: 'chat-log' | 'activity-log',
    entries: (opened: A) => readonly TimelineEntryIndex[],
    rows: (opened: A, index: TimelineEntryIndex, signal: AbortSignal) => Promise<string[]>,
  ): Promise<void> {
    const end = reply === 'chat-log' ? 'chat-log-end' : 'activity-log-end';
    const opened = await this.deps.openArchive(file, signal);
    try {
      // A live demo has all rows only after its decode.
      await opened.waitFor?.(opened.manifest.durationMs, signal);
      const lines: string[] = [];
      const flush = (): void => {
        if (lines.length < LOG_FLUSH_ROWS) return;
        this.deps.post({ type: reply, generation, text: `${lines.join('\n')}\n` });
        lines.length = 0;
      };
      for (const index of entries(opened)) {
        signal.throwIfAborted();
        lines.push(...await rows(opened, index, signal));
        flush();
      }
      if (lines.length) this.deps.post({ type: reply, generation, text: `${lines.join('\n')}\n` });
      this.deps.post({ type: end, generation });
    } finally {
      await opened.close();
    }
  }

  private chatLog(file: Blob | LiveDemoRef, generation: number, signal: AbortSignal): Promise<void> {
    return this.exportLog(
      file, generation, signal, 'chat-log',
      opened => opened.manifest.aux.chat,
      async (opened, index, request) => (await opened.events(index, request))
        .filter((event): event is ChatEvent => event.kind === 'chat.message')
        .map(event => JSON.stringify({ tMs: event.tMs, seq: event.seq, channel: event.channel, steamId: event.sender.steamId, name: event.sender.name, text: event.text })),
    );
  }

  private activityLog(file: Blob | LiveDemoRef, generation: number, signal: AbortSignal): Promise<void> {
    return this.exportLog(
      file, generation, signal, 'activity-log',
      opened => opened.manifest.aux.activity,
      async (opened, index, request) => (await opened.activity(index, request))
        .map(event => JSON.stringify({ tMs: event.tMs, seq: event.seq, kind: event.kind, steamId: event.steamId, name: event.name, clanId: event.clanId })),
    );
  }

  /** Forward the late parts of a live demo while it stays open. */
  private listen(opened: A): void {
    opened.listen?.({
      terrain: terrain => {
        if (this.archive !== opened) return;
        const transfer = terrain ? [terrain.heights.buffer, terrain.surface.buffer] as ArrayBuffer[] : [];
        this.deps.post({ type: 'terrain', terrain, decor: opened.manifest.decor }, transfer);
      },
      details: (manifest, players) => {
        if (this.archive === opened) this.deps.post({ type: 'details', manifest, players });
      },
    });
  }

  /** Report the parts of a base that stood before the recording. */
  private async earlyBases(opened: A): Promise<void> {
    const open = (): boolean => this.archive === opened && !this.closed;
    try {
      await opened.terrainSettled?.(TERRAIN_WAIT_MS);
      if (!open()) return;
      await readEarlyBases(opened, rows => {
        for (let start = 0; start < rows.length; start += ROWS_PER_MESSAGE) this.deps.post({ type: 'early-bases', rows: rows.slice(start, start + ROWS_PER_MESSAGE) });
      }, open);
    } catch (error) {
      // Playback reads the same entries and reports what is wrong with them.
      if (open()) console.warn('early bases are not available', error);
    }
  }

  /** Send all but the last rows of a state ahead of its reply, and return the
   * last ones. The reply must follow at once. */
  private lastRows(rows: EntityState[]): EntityState[] {
    let start = 0;
    for (; rows.length - start > ROWS_PER_MESSAGE; start += ROWS_PER_MESSAGE) this.deps.post({ type: 'rows', rows: rows.slice(start, start + ROWS_PER_MESSAGE) });
    return start === 0 ? rows : rows.slice(start);
  }

  /** Rows that the client holds. Every posted state updates it. */
  private readonly sent = new RowMirror();

  private async pump(): Promise<void> {
    if (this.running) return;
    this.running = true;
    try {
      while (this.pending && !this.closed) {
        const request = this.pending;
        this.pending = undefined;
        const controller = new AbortController();
        this.active = controller;
        try {
          if (request.type === 'chat-log') {
            await this.chatLog(request.file, request.generation, controller.signal);
          } else if (request.type === 'activity-log') {
            await this.activityLog(request.file, request.generation, controller.signal);
          } else if (request.type === 'open') {
            await this.archive?.close();
            this.archive = undefined;
            this.engine = undefined;
            const opened = await this.deps.openArchive(request.file, controller.signal);
            this.archive = opened;
            opened.looks = new LookCollector(looks => { if (this.archive === opened) this.deps.post({ type: 'looks', looks }); });
            const terrain = await opened.terrain(controller.signal);
            const players = await opened.players(controller.signal);
            this.engine = this.deps.createEngine(opened);
            this.engine.enableTiming(this.timingEnabled);
            const snapshot = await this.engine.seek(0, controller.signal);
            controller.signal.throwIfAborted();
            const transfer = terrain ? [terrain.heights.buffer, terrain.surface.buffer] as ArrayBuffer[] : [];
            this.sent.reset(snapshot.entities);
            this.deps.post({ type: 'ready', generation: request.generation, manifest: opened.manifest, terrain, snapshot: { ...snapshot, entities: this.lastRows(snapshot.entities) }, players, ...(opened.session === undefined ? {} : { session: opened.session }) }, transfer);
            this.listen(opened);
            void this.earlyBases(opened);
          } else {
            if (!this.engine) throw new Error('Open a replay before seeking');
            const forward = request.type === 'advance' && this.engine.canAdvance(request.tMs) && this.engine.afterSeq === request.afterSeq;
            if (request.type === 'advance' && forward) {
              const delta = await this.engine.advance(request.tMs, controller.signal, request.speed);
              controller.signal.throwIfAborted();
              this.sent.apply(delta);
              this.deps.post({ type: 'advance', generation: request.generation, delta: { ...delta, changed: this.lastRows(delta.changed) }, timing: this.takeReplyTiming() });
            } else {
              const snapshot = await this.engine.seek(request.tMs, controller.signal);
              controller.signal.throwIfAborted();
              const delta = this.sent.changeTo(snapshot);
              this.deps.post({ type: 'snapshot', generation: request.generation, delta: { ...delta, changed: this.lastRows(delta.changed) }, timing: this.takeReplyTiming() });
            }
          }
        } catch (error) {
          if (!controller.signal.aborted && !this.closed) this.deps.post({ type: 'error', generation: request.generation, message: error instanceof Error ? error.message : String(error) });
        } finally {
          if (this.active === controller) this.active = undefined;
        }
      }
    } finally {
      this.running = false;
    }
  }

  handle(request: WorkerRequest): void {
    // Control messages act immediately; they never queue behind a decode.
    if (request.type === 'close') {
      this.closed = true;
      this.pending = undefined;
      this.active?.abort();
      this.engine = undefined;
      void this.archive?.close().catch(error => console.warn('replay archive close failed', error)).finally(() => {
        this.archive = undefined;
        this.deps.post({ type: 'closed' });
      });
      if (!this.archive) this.deps.post({ type: 'closed' });
      return;
    }
    if (request.type === 'timing') {
      this.timingEnabled = request.enabled;
      this.engine?.enableTiming(this.timingEnabled);
      return;
    }
    if (request.type === 'cancel') {
      this.active?.abort();
      this.pending = undefined;
      return;
    }
    if (this.closed) return;
    this.pending = request;
    this.active?.abort();
    void this.pump();
  }
}

const core = new WorkerCore({
  openArchive: (file, signal): Promise<ReplaySource> => isLiveInput(file) ? LiveArchive.open(file, signal) : ReplayArchive.open(file, signal),
  createEngine: archive => new ReplayEngine(archive),
  post: (reply, transfer) => host.postMessage(reply, transfer),
});

host.onmessage = event => core.handle(event.data);
