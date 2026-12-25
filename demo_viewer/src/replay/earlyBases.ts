// Finds the building parts and placed objects that stood in the world before the
// recording began. The server sends the surroundings of the recorder over the
// first seconds, so a base appears in pieces although all of it existed. The
// page may show such an object before its row arrives.

import type { EventReader } from './source.ts';
import type { EarlyEntity, ReplayEvent, SpawnEvent, TimelineEntryIndex } from './types.ts';

/** Longest streaming phase. */
export const EARLY_LIMIT_MS = 60_000;
/** The streaming phase ends with the first interval that is nearly empty. */
export const INTERVAL_MS = 2_000;
const QUIET_SHARE = 0.1;
/** Entities of this first moment set the highest ID that the server had used. */
const PROOF_MS = 100;
/** IDs grow with time, but not strictly: fires came with IDs up to 20,407 below
 * an older entity. An ID this far below the highest one is surely older. */
export const ID_MARGIN = 65_536;

/** Reads the first events in order and reports the objects that provably existed
 * before the recording. */
export class EarlyBaseFinder implements EventReader {
  private first = -1;
  private highest = 0;
  private interval = 0;
  private peak = 0;
  private fresh = new Map<string, EarlyEntity>();
  private found: EarlyEntity[] = [];
  /** True when the streaming phase is over; later events change nothing. */
  done = false;

  read(event: ReplayEvent): void {
    if (this.done || !('entity' in event)) return;
    if (this.first < 0) this.first = event.tMs;
    this.reach(event.tMs);
    if (this.done) return;
    if (event.kind === 'entity.spawn') this.spawn(event);
    // An object that moves is no fixed part of a base.
    else if (event.kind === 'entity.patch' && (event.set.transform || event.set.parent)) this.fresh.delete(event.entity);
  }

  /** True while a patch of this entity can matter. */
  watches(entity: string): boolean { return this.fresh.has(entity); }

  /** The objects of the intervals that ended since the last call. */
  take(): EarlyEntity[] {
    const { found } = this;
    this.found = [];
    return found;
  }

  /** Every event before `tMs` has been read. */
  reach(tMs: number): void {
    if (this.first < 0) return;
    const interval = Math.floor((tMs - this.first) / INTERVAL_MS);
    while (this.interval < interval && !this.done) {
      const rows = [...this.fresh.values()].filter(row => networkId(row.entity) <= this.highest - ID_MARGIN);
      this.fresh.clear();
      this.interval++;
      if (rows.length < this.peak * QUIET_SHARE) { this.done = true; return; }
      this.peak = Math.max(this.peak, rows.length);
      this.found.push(...rows);
      if (this.interval * INTERVAL_MS >= EARLY_LIMIT_MS) this.done = true;
    }
  }

  private spawn(event: SpawnEvent): void {
    if (event.tMs <= this.first + PROOF_MS) this.highest = Math.max(this.highest, networkId(event.entity));
    const { network, transform, building, skin, combat, parent } = event.components;
    // A second lifetime means that the recording has shown the first one end.
    if (!event.entity.endsWith(':0') || network.prefabId === null || !transform || !combat || parent) return;
    this.fresh.set(event.entity, {
      entity: event.entity,
      components: { network, transform, ...(building && { building }), ...(skin && { skin }) },
      tMs: event.tMs,
      seq: event.seq,
    });
  }
}

function networkId(entity: string): number {
  return Number(entity.slice(0, entity.indexOf(':')));
}

/** The timeline parts that `readEarlyBases` needs. */
export interface EarlySource {
  readonly manifest: { readonly durationMs: number; readonly events: readonly TimelineEntryIndex[] };
  scan(index: TimelineEntryIndex, reader: EventReader): Promise<void>;
  waitFor?(tMs: number): Promise<void> | undefined;
}

/** Read the start of a recording in the background and send what was found. A
 * live demo grows while this reads it. `open` turns false when the page closes
 * the recording. */
export async function readEarlyBases(source: EarlySource, send: (rows: EarlyEntity[]) => void, open: () => boolean): Promise<void> {
  const finder = new EarlyBaseFinder();
  const { events, durationMs } = source.manifest;
  const report = (rows: EarlyEntity[]): void => { if (rows.length) send(rows); };
  let known = 0;
  for (let position = 0; !finder.done && open(); position++) {
    while (position >= events.length && known < durationMs && !finder.done) {
      known = Math.min(known + INTERVAL_MS, durationMs);
      await source.waitFor?.(known);
      if (!open()) return;
      if (position >= events.length) finder.reach(known);
      report(finder.take());
    }
    if (position >= events.length) break;
    const index = events[position];
    known = Math.max(known, index.lastTMs);
    await source.scan(index, finder);
    if (!open()) return;
    finder.reach(index.lastTMs);
    report(finder.take());
  }
  // A recording that ends during the phase has nothing after it to prove its end.
  if (!finder.done) finder.reach(known + INTERVAL_MS);
  if (open()) report(finder.take());
}
