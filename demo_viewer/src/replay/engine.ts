import type { ActivityEvent, AdvanceDelta, ChatEvent, EntityState, EngineTiming, PoseEndpoint, ReplayEvent, ReplayState, Snapshot, TimelineEntryIndex, Transform } from './types.ts';
import type { ReplaySource } from './source.ts';
import { integer, requireValue } from './checks.ts';
import { CHECKPOINT_INTERVAL_MS } from './limits.ts';
import { POSE_LOOKAHEAD_MS, POSE_NEIGHBOUR_MS } from './pose.ts';
import { PoseWindow } from './poseWindow.ts';
import { applyEvent, commitState, copyState, emptyState, knownReferences, recordSample, workingState } from './reducer.ts';
import { sameValue } from '../utils.ts';
import { yieldControl } from './yield.ts';

/** Bounded retained chat and activity window. */
const LOG_WINDOW = 100;
/** How far ahead of the playhead (ms) the engine keeps decode-look-ahead warm
 * across event entries. */
export const PREFETCH_AHEAD_MS = 10_000;
/** Maximum events one advance applies on any path; larger same-timestamp bursts
 * or high-speed skips are split across successive advances, so no single worker
 * reply outlives the clock. */
export const MAX_ADVANCE_EVENTS = 12_000;
/** Fastest playback that draws movements between samples. Above it, one frame
 * spans more time than two samples. */
const SMOOTH_SPEED = 10;
/** Samples this long before a checkpoint can still shape a movement after it. */
const SAMPLE_LOOKBACK_MS = POSE_LOOKAHEAD_MS + POSE_NEIGHBOUR_MS;
/** Events or log rows processed between cooperative yields on a seek. */
const APPLY_YIELD_EVENTS = 2_048;

// Only one validated checkpoint, current state, and decoded entries (bounded
// cache) are retained. Playback advances contiguously across 30 s checkpoint
// buckets; a non-forward move and a seek across a bucket restore a checkpoint.
// Long seeks yield to the worker message queue so a cancel can abort them.
export class ReplayEngine {
  private archive: ReplaySource;
  private checkpointId = 0;
  private checkpointState = emptyState();
  private current = emptyState();
  private currentTarget = -1;
  private chatCache: ChatEvent[] = [];
  private chatSeq = -1;
  private activityCache: ActivityEvent[] = [];
  private activitySeq = -1;
  private readonly advanceCap: number;
  private readonly poses: PoseWindow;
  private timingEnabled = false;
  private mark = 0;
  private timing: EngineTiming = { reduceMs: 0, chatMs: 0, endpointsMs: 0, checkpointMs: 0, activityMs: 0 };
  /** `advanceCap` bounds one advance; tests lower it to exercise splitting. */
  constructor(archive: ReplaySource, advanceCap = MAX_ADVANCE_EVENTS) {
    this.archive = archive;
    this.poses = new PoseWindow(archive);
    this.advanceCap = advanceCap;
  }
  /** True when a forward advance can continue the applied canonical state.
   * Contiguous playback advances across 30 s checkpoint buckets; only non-forward
   * moves (or the first move) need a checkpoint restore. */
  canAdvance(target: number): boolean {
    return this.currentTarget >= 0 && target >= this.currentTarget;
  }
  /** Cursor the applied canonical state holds, or -1 before the first seek. */
  get afterSeq(): number { return this.current.afterSeq; }
  enableTiming(on: boolean): void {
    this.timingEnabled = on;
    // A warm mark keeps the first hit from charging time before this enable.
    this.mark = performance.now();
    this.timing = { reduceMs: 0, chatMs: 0, endpointsMs: 0, checkpointMs: 0, activityMs: 0 };
  }
  takeTiming(): EngineTiming {
    const result = { ...this.timing };
    this.timing = { reduceMs: 0, chatMs: 0, endpointsMs: 0, checkpointMs: 0, activityMs: 0 };
    return result;
  }
  /** Start a timing phase. `hit` also starts the next phase. */
  private start(): void { if (this.timingEnabled) this.mark = performance.now(); }
  /** Add the phase that ends now to `part` and start the next phase. */
  private hit(part: keyof EngineTiming): void {
    if (!this.timingEnabled) return;
    const now = performance.now();
    this.timing[part] += now - this.mark;
    this.mark = now;
  }
  /** Binary-search start: first entry whose lastSeq is greater than `seq`. */
  private indexAfter<T extends { lastSeq: number }>(entries: readonly T[], seq: number): number {
    let low = 0, high = entries.length;
    while (low < high) {
      const mid = (low + high) >>> 1;
      if (entries[mid].lastSeq <= seq) low = mid + 1;
      else high = mid;
    }
    return low;
  }
  /** Warm the bounded decode cache ahead of the playhead. A high playback rate
   * reads further ahead (speed x 3 s) so a chunk crossing a checkpoint boundary
   * is decoded before the playhead reaches it. */
  prefetchAhead(target: number, checkpoints = true, speed = 1): void {
    const aheadMs = speed > 1 ? Math.max(PREFETCH_AHEAD_MS, speed * 3_000) : PREFETCH_AHEAD_MS;
    const eventBudget = speed > 1 ? (speed >= 15 ? 12 : 8) : 6;
    const afterSeq = this.current.afterSeq;
    let scheduled = 0;
    const events = this.archive.manifest.events;
    for (let position = this.indexAfter(events, afterSeq); position < events.length; position++) {
      const index = events[position];
      if (index.firstTMs > target + aheadMs) break;
      if (this.archive.prefetch(index)) scheduled++;
      if (scheduled >= eventBudget) break;
    }
    if (checkpoints) this.archive.prefetchCheckpoint(this.bucket(target) + 1);
  }
  /** Checkpoint that a move to `target` starts from. A demo that ends early has
   * no checkpoints after its end. */
  private bucket(target: number): number {
    return Math.min(Math.floor(target / CHECKPOINT_INTERVAL_MS), this.archive.manifest.checkpoints.length - 1);
  }
  /** Apply events through `target` (up to `limit`); true when truncated. */
  private async applyEvents(state: ReplayState, target: number, signal: AbortSignal, limit: number, changed?: Set<string>, removed?: Set<string>): Promise<boolean> {
    const events = this.archive.manifest.events;
    let applied = 0, sinceYield = 0;
    for (let position = this.indexAfter(events, state.afterSeq); position < events.length; position++) {
      const index = events[position];
      signal.throwIfAborted();
      if (index.lastSeq <= state.afterSeq) continue;
      if (index.firstTMs > target) break;
      for (const event of await this.archive.events(index, signal)) {
        if (event.seq <= state.afterSeq) continue;
        if (event.tMs > target) break;
        if (applied >= limit) return true;
        // A long seek must let a queued cancel run before it finishes.
        if (++sinceYield >= APPLY_YIELD_EVENTS) {
          sinceYield = 0;
          signal.throwIfAborted();
          await yieldControl();
          signal.throwIfAborted();
        }
        const key = 'entity' in event ? event.entity : null;
        if (key && event.kind === 'entity.remove') {
          changed?.delete(key);
          removed?.add(key);
        } else if (key) {
          changed?.add(key);
          removed?.delete(key);
        }
        try {
          applyEvent(state, event);
        } catch (error) {
          throw new Error(`${index.path}:${event.seq}: ${error instanceof Error ? error.message : String(error)}`, { cause: error });
        }
        applied++;
      }
    }
    return false;
  }
  private async restoreCheckpoint(id: number, signal: AbortSignal): Promise<ReplayState> {
    if (this.checkpointId === id) return copyState(this.checkpointState);
    if (id === 0) {
      this.checkpointId = 0;
      this.checkpointState = emptyState();
      return emptyState();
    }
    const cp = this.archive.manifest.checkpoints[id];
    const boundary = async (seq: number): Promise<ReplayEvent | undefined> => {
      if (seq < 0 || seq > (this.archive.manifest.events.at(-1)?.lastSeq ?? -1)) return undefined;
      const index = this.archive.manifest.events.find(index => index.firstSeq <= seq && seq <= index.lastSeq);
      requireValue(index, 'Checkpoint cursor has no event entry');
      const event = (await this.archive.events(index, signal)).find(event => event.seq === seq);
      requireValue(event, 'Checkpoint cursor event is missing');
      return event;
    };
    const previous = await boundary(cp.afterSeq), next = await boundary(cp.afterSeq + 1);
    requireValue((!previous || previous.tMs <= cp.tMs) && (!next || next.tMs > cp.tMs), 'Checkpoint cursor does not include exactly its timestamp');
    const change = await this.archive.checkpoint(id, signal, this.checkpointId);
    // The state at the held checkpoint is the start of a change from it.
    const entities = new Map(change.from === 0 ? [] : this.checkpointState.entities);
    const generations = new Map(change.from === 0 ? [] : this.checkpointState.generations);
    let restored: ReplayState = { ...emptyState(), entities, generations };
    const rows = change.changed;
    restored.restored = cp.afterSeq >= 0;
    restored.tMs = cp.tMs;
    restored.afterSeq = cp.afterSeq;
    for (const key of change.removed) {
      requireValue(entities.delete(key), 'Checkpoint change removes an unknown entity');
      generations.delete(key.split(':')[0]);
    }
    for (const row of rows) {
      entities.set(row.entity, row);
      const [network, generation] = row.entity.split(':');
      generations.set(network, Number(generation));
    }
    requireValue(entities.size === cp.entities, 'Checkpoint entity count mismatch');
    // An archive lists checkpoint rows by key, so every other source does too.
    let previousKey = '';
    for (const key of entities.keys()) {
      if (key < previousKey) {
        restored = { ...restored, entities: new Map([...entities].sort(([a], [b]) => a < b ? -1 : 1)) };
        break;
      }
      previousKey = key;
    }
    // All active keys must be loaded before references can be checked. Missing
    // pre-checkpoint lifetimes are unknown, not proof of an invalid reference.
    for (const row of rows) knownReferences(restored, row.components);
    const samples = new Map<string, Transform>();
    for (const index of this.archive.manifest.events) {
      if (index.lastTMs < cp.tMs - SAMPLE_LOOKBACK_MS) continue;
      if (index.firstTMs > cp.tMs || index.firstSeq > cp.afterSeq) break;
      for (const event of await this.archive.events(index, signal)) {
        if (event.tMs < cp.tMs - SAMPLE_LOOKBACK_MS || event.seq > cp.afterSeq || !('entity' in event) || !restored.entities.has(event.entity)) continue;
        recordSample(restored, event, samples.get(event.entity));
        const sample = event.kind === 'entity.spawn' ? event.components.transform : event.kind === 'entity.patch' ? event.set.transform : undefined;
        if (sample) samples.set(event.entity, sample);
      }
    }
    signal.throwIfAborted();
    this.checkpointId = id;
    this.checkpointState = restored;
    return copyState(restored);
  }
  /** Backward window read: fill the bounded tail from the aux log in reverse. */
  private async backwardWindow<T extends { tMs: number }>(entries: readonly TimelineEntryIndex[], target: number, signal: AbortSignal, load: (index: TimelineEntryIndex, signal: AbortSignal) => Promise<T[]>, window: number): Promise<T[]> {
    const result: T[] = [];
    for (const index of [...entries].reverse()) {
      if (index.firstTMs > target) continue;
      const rows = (await load(index, signal)).filter(event => event.tMs <= target);
      // Prepend newer chunks first, so the retained rows stay chronological.
      for (let end = rows.length; end > 0; end -= APPLY_YIELD_EVENTS) {
        const start = Math.max(0, end - APPLY_YIELD_EVENTS);
        result.unshift(...rows.slice(start, end));
        if (start > 0) {
          signal.throwIfAborted();
          await yieldControl();
          signal.throwIfAborted();
        }
      }
      if (result.length >= window) break;
    }
    return result.slice(-window);
  }
  /** Forward window read: append only newly decoded rows and keep the bounded
   * tail; older rows are dropped, not re-read. */
  private async forwardWindow<T extends { tMs: number; seq: number }>(entries: readonly TimelineEntryIndex[], cache: readonly T[], cacheSeq: number, target: number, signal: AbortSignal, load: (index: TimelineEntryIndex, signal: AbortSignal) => Promise<T[]>, window: number): Promise<{ events: T[]; seq: number }> {
    const rows = cache.slice();
    let seq = cacheSeq, sinceYield = 0;
    for (let position = this.indexAfter(entries, seq); position < entries.length; position++) {
      const index = entries[position];
      signal.throwIfAborted();
      if (index.lastSeq <= seq) continue;
      if (index.firstTMs > target) break;
      for (const event of await load(index, signal)) {
        if (event.seq > seq && event.tMs <= target) {
          rows.push(event);
          seq = event.seq;
        }
        if (++sinceYield >= APPLY_YIELD_EVENTS) {
          sinceYield = 0;
          signal.throwIfAborted();
          await yieldControl();
          signal.throwIfAborted();
        }
      }
    }
    return { events: rows.slice(-window), seq };
  }
  private chat(target: number, signal: AbortSignal): Promise<ChatEvent[]> {
    return this.backwardWindow(this.archive.manifest.aux.chat, target, signal, (index, request) => this.chatEvents(index, request), LOG_WINDOW);
  }
  private chatForward(target: number, signal: AbortSignal): Promise<{ events: ChatEvent[]; seq: number }> {
    return this.forwardWindow(this.archive.manifest.aux.chat, this.chatCache, this.chatSeq, target, signal, (index, request) => this.chatEvents(index, request), LOG_WINDOW);
  }
  private chatEvents(index: TimelineEntryIndex, signal: AbortSignal): Promise<ChatEvent[]> {
    return this.archive.events(index, signal).then(rows => rows.filter((event): event is ChatEvent => event.kind === 'chat.message'));
  }
  private activityBackward(target: number, signal: AbortSignal): Promise<ActivityEvent[]> {
    return this.backwardWindow(this.archive.manifest.aux.activity, target, signal, (index, request) => this.archive.activity(index, request), LOG_WINDOW);
  }
  private activityForward(target: number, signal: AbortSignal): Promise<{ events: ActivityEvent[]; seq: number }> {
    return this.forwardWindow(this.archive.manifest.aux.activity, this.activityCache, this.activitySeq, target, signal, (index, request) => this.archive.activity(index, request), LOG_WINDOW);
  }
  async seek(target: number, signal = new AbortController().signal): Promise<Snapshot> {
    integer(0, this.archive.manifest.durationMs)(target);
    signal.throwIfAborted();
    const waiting = this.archive.waitFor(target, signal);
    if (waiting) await waiting;
    const id = this.bucket(target);
    this.start();
    let state: ReplayState;
    if (target >= this.currentTarget && this.currentTarget >= 0 && this.bucket(this.currentTarget) === id && this.checkpointId === id) state = copyState(this.current);
    else state = await this.restoreCheckpoint(id, signal);
    this.hit('checkpointMs');
    await this.applyEvents(state, target, signal, Number.MAX_SAFE_INTEGER);
    this.hit('reduceMs');
    const chat = await this.chat(target, signal);
    this.hit('chatMs');
    const endpoints = await this.poses.at(state, target, signal);
    this.hit('endpointsMs');
    const activityRows = await this.activityBackward(target, signal);
    this.hit('activityMs');
    signal.throwIfAborted();
    this.current = state;
    this.currentTarget = target;
    this.chatCache = chat.slice();
    this.chatSeq = chat.at(-1)?.seq ?? -1;
    this.activityCache = activityRows;
    this.activitySeq = activityRows.at(-1)?.seq ?? -1;
    this.prefetchAhead(target);
    return { tMs: target, afterSeq: state.afterSeq, entities: [...state.entities.values()], chat, endpoints, activity: this.activityCache };
  }
  async advance(target: number, signal = new AbortController().signal, speed = 1): Promise<AdvanceDelta> {
    integer(0, this.archive.manifest.durationMs)(target);
    signal.throwIfAborted();
    requireValue(this.canAdvance(target), 'Advance requires a forward time from the applied state');
    const waiting = this.archive.waitFor(target, signal);
    if (waiting) await waiting;
    if (speed >= 15 && target - this.currentTarget >= 90_000) {
      const targetId = this.bucket(target);
      const currentId = this.bucket(this.currentTarget);
      if (targetId > currentId && targetId > 0) {
        this.start();
        const state = await this.restoreCheckpoint(targetId, signal);
        this.hit('checkpointMs');
        const truncated = await this.applyEvents(state, target, signal, this.advanceCap);
        this.hit('reduceMs');
        const reached = truncated ? state.tMs : target;
        const chat = await this.chat(reached, signal);
        this.hit('chatMs');
        const changedRows: EntityState[] = [];
        for (const [key, row] of state.entities) {
          if (!sameValue(this.current.entities.get(key), row)) changedRows.push(row);
        }
        const removedKeys: string[] = [];
        for (const key of this.current.entities.keys()) if (!state.entities.has(key)) removedKeys.push(key);
        const endpoints: PoseEndpoint[] = [];
        const activityRows = await this.activityBackward(reached, signal);
        this.hit('activityMs');
        signal.throwIfAborted();
        this.current = state;
        this.currentTarget = reached;
        this.chatCache = chat.slice();
        this.chatSeq = chat.at(-1)?.seq ?? -1;
        this.activityCache = activityRows;
        this.activitySeq = activityRows.at(-1)?.seq ?? -1;
        this.prefetchAhead(target, true, speed);
        return { tMs: reached, afterSeq: state.afterSeq, changed: changedRows, removed: removedKeys, chat, endpoints, activity: this.activityCache };
      }
    }
    this.start();
    // The working view stages every write against the committed state; a thrown
    // abort (or any error) discards it and leaves the committed state unchanged.
    const next = workingState(this.current), changed = new Set<string>(), removed = new Set<string>();
    const truncated = await this.applyEvents(next.view, target, signal, this.advanceCap, changed, removed);
    this.hit('reduceMs');
    const reached = truncated ? next.view.tMs : target;
    const chat = await this.chatForward(reached, signal);
    this.hit('chatMs');
    const endpoints: PoseEndpoint[] = speed > SMOOTH_SPEED ? [] : await this.poses.at(next.view, reached, signal);
    this.hit('endpointsMs');
    const act = await this.activityForward(reached, signal);
    this.hit('activityMs');
    signal.throwIfAborted();
    commitState(this.current, next);
    this.currentTarget = reached;
    this.chatCache = chat.events;
    this.chatSeq = chat.seq;
    this.activityCache = act.events;
    this.activitySeq = act.seq;
    const changedRows: EntityState[] = [];
    for (const key of changed) {
      const row = next.view.entities.get(key);
      if (row !== undefined) changedRows.push(row);
    }
    const removedKeys = [...removed].filter(key => !next.view.entities.has(key));
    this.prefetchAhead(target, false, speed);
    return { tMs: reached, afterSeq: next.view.afterSeq, changed: changedRows, removed: removedKeys, chat: chat.events, endpoints, activity: this.activityCache };
  }
}
