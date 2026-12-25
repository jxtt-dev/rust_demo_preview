// Movements at the playhead. The next samples of every entity are kept, so one
// step reads only the events that come into view and not the whole look-ahead.

import type { PoseEndpoint, ReplayEvent, ReplayState } from './types.ts';
import type { ReplaySource } from './source.ts';
import { POSE_LOOKAHEAD_MS, POSE_NEIGHBOUR_MS, poseEndpoint, type PoseSample } from './pose.ts';
import { invalidatesTransform } from './reducer.ts';
import { yieldControl } from './yield.ts';

/** Events read between cooperative yields. */
const YIELD_EVENTS = 2048;

/** The next sample of an entity, or the end of its movement (`sample` null). */
interface Future { seq: number; tMs: number; sample: PoseSample | null }
interface Held { seq: number; from: object; endpoint: PoseEndpoint | null }

export class PoseWindow {
  private readonly archive: Pick<ReplaySource, 'manifest' | 'events'>;
  private readonly futures = new Map<string, Future[]>();
  private readonly held = new Map<string, Held>();
  private startSeq = -1;
  private scannedSeq = -1;

  constructor(archive: Pick<ReplaySource, 'manifest' | 'events'>) { this.archive = archive; }

  /** Movements that are under way at `target`. An unchanged one keeps its object. */
  async at(state: ReplayState, target: number, signal: AbortSignal): Promise<PoseEndpoint[]> {
    if (state.afterSeq < this.startSeq) {
      this.futures.clear();
      this.held.clear();
      this.scannedSeq = -1;
    }
    this.startSeq = state.afterSeq;
    this.scannedSeq = Math.max(this.scannedSeq, state.afterSeq);
    await this.read(target + POSE_LOOKAHEAD_MS + POSE_NEIGHBOUR_MS, signal);
    const result: PoseEndpoint[] = [];
    for (const [entity, futures] of this.futures) {
      let passed = 0;
      while (passed < futures.length && futures[passed].seq <= state.afterSeq) passed++;
      if (passed) futures.splice(0, passed);
      const next = futures.at(0);
      if (!next) {
        this.futures.delete(entity);
        this.held.delete(entity);
        continue;
      }
      if (!next.sample || next.tMs > target + POSE_LOOKAHEAD_MS) continue;
      const from = state.entities.get(entity)?.components.transform;
      if (!from) continue;
      let held = this.held.get(entity);
      if (held?.seq !== next.seq || held.from !== from) {
        held = { seq: next.seq, from, endpoint: poseEndpoint(entity, from, state.sampleTimes.get(entity), next.sample, state.previousSamples.get(entity), futures.at(1)?.sample ?? undefined) };
        this.held.set(entity, held);
      }
      if (held.endpoint && held.endpoint.fromMs <= target) result.push(held.endpoint);
    }
    return result;
  }

  private async read(until: number, signal: AbortSignal): Promise<void> {
    const { events } = this.archive.manifest;
    let low = 0, high = events.length, sinceYield = 0;
    while (low < high) {
      const mid = (low + high) >>> 1;
      if (events[mid].lastSeq <= this.scannedSeq) low = mid + 1;
      else high = mid;
    }
    for (let position = low; position < events.length && events[position].firstTMs <= until; position++) {
      const rows = await this.archive.events(events[position], signal);
      // Sequence numbers have no gaps, so the first unread row is known.
      for (let row = Math.max(0, this.scannedSeq + 1 - events[position].firstSeq); row < rows.length; row++) {
        const event = rows[row];
        if (event.tMs > until) return;
        this.add(event);
        this.scannedSeq = event.seq;
        if (++sinceYield >= YIELD_EVENTS) {
          sinceYield = 0;
          signal.throwIfAborted();
          await yieldControl();
          signal.throwIfAborted();
        }
      }
    }
  }

  private add(event: ReplayEvent): void {
    if (event.kind !== 'entity.patch' && event.kind !== 'entity.remove') return;
    const transform = event.kind === 'entity.patch' ? event.set.transform : undefined, ends = invalidatesTransform(event);
    if (!ends && !transform) return;
    const future: Future = { seq: event.seq, tMs: event.tMs, sample: ends ? null : { tMs: event.tMs, transform: transform! } };
    const list = this.futures.get(event.entity);
    if (list) list.push(future);
    else this.futures.set(event.entity, [future]);
  }
}
