import { ReplayArchive } from './archive.ts';
import { ReplayEngine } from './engine.ts';
import type {
  ActivityEvent, AdvanceDelta, ChatEvent, EngineTiming, Manifest, PlayerCatalog, ReplyTiming,
  ReplayEvent, Snapshot, TerrainData, TimelineEntryIndex, WorkerReply, WorkerRequest,
} from './types.ts';

type WorkerHost = { onmessage: ((event: MessageEvent<WorkerRequest>) => void) | null; postMessage: (data: WorkerReply, transfer?: Transferable[]) => void };
// Use globalThis so postMessage keeps its native binding.
const host = globalThis as unknown as WorkerHost;
/** Rows buffered before one log-export message. */
const LOG_FLUSH_ROWS = 50_000;
/** Requests that may queue for the engine. Control messages act at once. */
type PendingRequest = Exclude<WorkerRequest, { type: 'close' } | { type: 'timing' } | { type: 'cancel' }>;

/** The archive surface the worker uses. ReplayArchive satisfies it. */
export interface WorkerArchive {
  readonly manifest: Manifest;
  readonly timingStats: { coldDecodes: number; decodeMs: number };
  close(): Promise<void>;
  terrain(signal?: AbortSignal): Promise<TerrainData | null>;
  players(signal?: AbortSignal): Promise<PlayerCatalog>;
  events(index: TimelineEntryIndex, signal?: AbortSignal): Promise<ReplayEvent[]>;
  activity(index: TimelineEntryIndex, signal?: AbortSignal): Promise<ActivityEvent[]>;
}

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
  openArchive(file: Blob, signal: AbortSignal): Promise<A>;
  createEngine(archive: A): WorkerEngine;
  post(reply: WorkerReply, transfer?: Transferable[]): void;
}

/** Message pump of the replay worker. The archive and engine factories are
 * injected so tests can hold or abort one request. */
export class WorkerCore<A extends WorkerArchive = ReplayArchive> {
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
    file: Blob,
    generation: number,
    signal: AbortSignal,
    reply: 'chat-log' | 'activity-log',
    entries: (opened: A) => readonly TimelineEntryIndex[],
    rows: (opened: A, index: TimelineEntryIndex, signal: AbortSignal) => Promise<string[]>,
  ): Promise<void> {
    const end = reply === 'chat-log' ? 'chat-log-end' : 'activity-log-end';
    const opened = await this.deps.openArchive(file, signal);
    try {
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

  private chatLog(file: Blob, generation: number, signal: AbortSignal): Promise<void> {
    return this.exportLog(
      file, generation, signal, 'chat-log',
      opened => opened.manifest.aux.chat,
      async (opened, index, request) => (await opened.events(index, request))
        .filter((event): event is ChatEvent => event.kind === 'chat.message')
        .map(event => JSON.stringify({ tMs: event.tMs, seq: event.seq, channel: event.channel, steamId: event.sender.steamId, name: event.sender.name, text: event.text })),
    );
  }

  private activityLog(file: Blob, generation: number, signal: AbortSignal): Promise<void> {
    return this.exportLog(
      file, generation, signal, 'activity-log',
      opened => opened.manifest.aux.activity,
      async (opened, index, request) => (await opened.activity(index, request))
        .map(event => JSON.stringify({ tMs: event.tMs, seq: event.seq, kind: event.kind, steamId: event.steamId, name: event.name, clanId: event.clanId })),
    );
  }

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
            const terrain = await opened.terrain(controller.signal);
            const players = await opened.players(controller.signal);
            this.engine = this.deps.createEngine(opened);
            this.engine.enableTiming(this.timingEnabled);
            const snapshot = await this.engine.seek(0, controller.signal);
            controller.signal.throwIfAborted();
            const transfer = terrain ? [terrain.heights.buffer, terrain.surface.buffer] as ArrayBuffer[] : [];
            this.deps.post({ type: 'ready', generation: request.generation, manifest: opened.manifest, terrain, snapshot, players }, transfer);
          } else {
            if (!this.engine) throw new Error('Open a replay before seeking');
            const forward = request.type === 'advance' && this.engine.canAdvance(request.tMs) && this.engine.afterSeq === request.afterSeq;
            if (request.type === 'advance' && forward) {
              const delta = await this.engine.advance(request.tMs, controller.signal, request.speed);
              controller.signal.throwIfAborted();
              this.deps.post({ type: 'advance', generation: request.generation, delta, timing: this.takeReplyTiming() });
            } else {
              const snapshot = await this.engine.seek(request.tMs, controller.signal);
              controller.signal.throwIfAborted();
              this.deps.post({ type: 'snapshot', generation: request.generation, snapshot, timing: this.takeReplyTiming() });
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

const core = new WorkerCore<ReplayArchive>({
  openArchive: (file, signal) => ReplayArchive.open(file, signal),
  createEngine: archive => new ReplayEngine(archive),
  post: (reply, transfer) => host.postMessage(reply, transfer),
});

host.onmessage = event => core.handle(event.data);
