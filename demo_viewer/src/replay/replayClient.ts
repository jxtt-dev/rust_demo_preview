import type { ReplayInput } from './source.ts';
import { RowMirror } from './rowMirror.ts';
import type { EntityState, ReplyTiming, Snapshot, WorkerReply, WorkerRequest } from './types.ts';

type WithoutGeneration<T> = Omit<T, 'generation'>;
/** One decoded playback event delivered to client subscribers. */
export type ReplayClientEvent =
  | WithoutGeneration<Extract<WorkerReply, { type: 'ready' }>>
  | { type: 'snapshot'; snapshot: Snapshot; timing?: ReplyTiming }
  | WithoutGeneration<Extract<WorkerReply, { type: 'advance' }>>
  | Extract<WorkerReply, { type: 'terrain' }>
  | Extract<WorkerReply, { type: 'details' }>
  | Extract<WorkerReply, { type: 'looks' }>
  | Extract<WorkerReply, { type: 'early-bases' }>
  | { type: 'error'; message: string };

/** Latest-request-wins gate for transport requests: only the newest generation
 * may publish a result. */
export class LatestRequestGate {
  private value = 0;
  get generation(): number { return this.value; }
  begin(): number { return ++this.value; }
  accept(generation: number): boolean { return generation === this.value; }
  cancel(): void { this.value++; }
}

/** Typed wrapper around the replay worker (latest-request-wins generation gate). */
export class ReplayClient {
  readonly gate = new LatestRequestGate();
  private worker: Worker | undefined;
  private readonly listeners = new Set<(event: ReplayClientEvent) => void>();
  private timingEnabled = false;
  /** Rows of the last state that the worker sent. */
  private readonly rows = new RowMirror();
  /** Rows that came ahead of their reply. */
  private early: EntityState[] = [];

  subscribe(listener: (event: ReplayClientEvent) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }
  private emit(event: ReplayClientEvent): void {
    for (const listener of this.listeners) listener(event);
  }

  setTimingEnabled(enabled: boolean): void {
    this.timingEnabled = enabled;
    this.worker?.postMessage({ type: 'timing', enabled } satisfies WorkerRequest);
  }

  open(file: Blob | ReplayInput): void {
    this.close();
    this.gate.cancel();
    let worker: Worker;
    try {
      worker = new Worker(new URL('./replay.worker.ts', import.meta.url), { type: 'module' });
    } catch (error) {
      // A blocked or unsupported worker must fail the open, not throw at the caller.
      this.emit({ type: 'error', message: error instanceof Error ? error.message : String(error) });
      return;
    }
    this.worker = worker;
    if (this.timingEnabled) worker.postMessage({ type: 'timing', enabled: true } satisfies WorkerRequest);
    worker.onmessage = (event: MessageEvent<WorkerReply>) => this.receive(worker, event.data);
    worker.onerror = (event: ErrorEvent) => {
      if (worker !== this.worker) return;
      this.emit({ type: 'error', message: event.message || 'Replay worker failed' });
    };
    this.gate.begin();
    worker.postMessage({ type: 'open', file, generation: this.gate.generation } satisfies WorkerRequest);
  }

  seek(tMs: number): void {
    this.send({ type: 'seek', tMs, generation: this.gate.begin() });
  }

  advance(tMs: number, afterSeq: number, speed?: number): void {
    this.send(speed === undefined
      ? { type: 'advance', tMs, afterSeq, generation: this.gate.begin() }
      : { type: 'advance', tMs, afterSeq, speed, generation: this.gate.begin() });
  }

  /** Supersede the in-flight request and gate its reply out; the worker may
   * finish the work. Only for a pending seek/open, never for a pending advance. */
  cancelPending(): void {
    this.gate.cancel();
    this.send({ type: 'cancel' });
  }

  private send(request: WorkerRequest): void {
    this.worker?.postMessage(request);
  }

  private receive(worker: Worker, reply: WorkerReply): void {
    if (worker !== this.worker) return;
    // Late parts and looks belong to the open demo, whatever request is newest.
    if (reply.type === 'terrain' || reply.type === 'details' || reply.type === 'looks' || reply.type === 'early-bases') {
      this.emit(reply);
      return;
    }
    if (reply.type === 'rows') {
      this.early.push(...reply.rows);
      return;
    }
    if (this.early.length && (reply.type === 'ready' || reply.type === 'advance' || reply.type === 'snapshot')) {
      // The rows are this reply's own copy, so the lists can be joined in place.
      if (reply.type === 'ready') reply.snapshot.entities = this.early.concat(reply.snapshot.entities);
      else reply.delta.changed = this.early.concat(reply.delta.changed);
      this.early = [];
    }
    // Every state updates the rows, also one that a newer request replaces,
    // because the next change builds on it.
    let snapshot: Snapshot | undefined;
    if (reply.type === 'ready') this.rows.reset(reply.snapshot.entities);
    else if (reply.type === 'advance') this.rows.apply(reply.delta);
    else if (reply.type === 'snapshot') snapshot = this.rows.snapshot(reply.delta);
    // A close reply has no generation; close() handles it on its own listener.
    if (!('generation' in reply) || !this.gate.accept(reply.generation)) return;
    switch (reply.type) {
      case 'ready':
        this.emit({ type: 'ready', manifest: reply.manifest, terrain: reply.terrain, snapshot: reply.snapshot, players: reply.players, ...(reply.session === undefined ? {} : { session: reply.session }) });
        break;
      case 'snapshot':
        if (snapshot) this.emit(reply.timing === undefined ? { type: 'snapshot', snapshot } : { type: 'snapshot', snapshot, timing: reply.timing });
        break;
      case 'advance':
        this.emit(reply.timing === undefined
          ? { type: 'advance', delta: reply.delta }
          : { type: 'advance', delta: reply.delta, timing: reply.timing });
        break;
      case 'error':
        this.emit({ type: 'error', message: reply.message });
        break;
      case 'chat-log':
      case 'chat-log-end':
      case 'activity-log':
      case 'activity-log-end':
        break;
    }
  }

  /** Close the worker gracefully. Safe to call when already closed. */
  close(): void {
    const worker = this.worker;
    if (!worker) return;
    this.worker = undefined;
    this.early = [];
    worker.onerror = null;
    const timer = globalThis.setTimeout(() => worker.terminate(), 500);
    worker.onmessage = (event: MessageEvent<WorkerReply>) => {
      if (event.data.type === 'closed') {
        globalThis.clearTimeout(timer);
        worker.terminate();
      }
    };
    worker.postMessage({ type: 'close' } satisfies WorkerRequest);
  }
}
