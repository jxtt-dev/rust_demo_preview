import type { Components, EntityState, ReplayEvent, ReplayState, RowMap, Transform } from './types.ts';
import { requireValue } from './checks.ts';
import type { PoseSample } from './pose.ts';
import { referenceEntries } from './validation.ts';

export function emptyState(): ReplayState {
  return { tMs: 0, afterSeq: -1, entities: new Map(), generations: new Map(), sampleTimes: new Map(), previousSamples: new Map(), restored: false };
}
export function copyState(state: ReplayState): ReplayState {
  return { ...state, entities: new Map(state.entities), generations: new Map(state.generations), sampleTimes: new Map(state.sampleTimes), previousSamples: new Map(state.previousSamples) };
}
/** Copy-on-write view of a Map for one playback transaction. Only the operations
 * the reducer uses are provided, so a caller can never reach an unimplemented
 * Map method through a cast. */
class OverlayMap<K, V> implements RowMap<K, V> {
  private readonly base: RowMap<K, V>;
  private readonly writes = new Map<K, V>();
  private readonly deletions = new Set<K>();
  constructor(base: RowMap<K, V>) { this.base = base; }
  delete(key: K): boolean {
    if (!this.has(key)) return false;
    this.writes.delete(key);
    this.deletions.add(key);
    return true;
  }
  get(key: K): V | undefined {
    if (this.deletions.has(key)) return undefined;
    if (this.writes.has(key)) return this.writes.get(key);
    return this.base.get(key);
  }
  has(key: K): boolean {
    if (this.deletions.has(key)) return false;
    if (this.writes.has(key)) return true;
    return this.base.has(key);
  }
  set(key: K, value: V): void {
    this.deletions.delete(key);
    this.writes.set(key, value);
  }
  *keys(): IterableIterator<K> {
    for (const [key] of this.rows()) yield key;
  }
  *values(): IterableIterator<V> {
    for (const [, value] of this.rows()) yield value;
  }
  [Symbol.iterator](): IterableIterator<[K, V]> {
    return this.rows()[Symbol.iterator]();
  }
  commit(): void {
    for (const key of this.deletions) this.base.delete(key);
    for (const [key, value] of this.writes) this.base.set(key, value);
  }
  private rows(): [K, V][] {
    const rows: [K, V][] = [];
    for (const [key, value] of this.base) {
      if (this.deletions.has(key)) continue;
      const staged = this.writes.get(key);
      rows.push([key, staged !== undefined ? staged : value]);
    }
    for (const [key, value] of this.writes) if (!this.base.has(key)) rows.push([key, value]);
    return rows;
  }
}
/** Staged view over an applied base for one advance. */
interface WorkingState {
  view: ReplayState;
  entities: OverlayMap<string, EntityState>;
  generations: OverlayMap<string, number>;
  sampleTimes: OverlayMap<string, number>;
  previousSamples: OverlayMap<string, PoseSample>;
}
export function workingState(base: ReplayState): WorkingState {
  const entities = new OverlayMap(base.entities);
  const generations = new OverlayMap(base.generations);
  const sampleTimes = new OverlayMap(base.sampleTimes);
  const previousSamples = new OverlayMap(base.previousSamples);
  return { view: { tMs: base.tMs, afterSeq: base.afterSeq, entities, generations, sampleTimes, previousSamples, restored: base.restored }, entities, generations, sampleTimes, previousSamples };
}
export function commitState(base: ReplayState, working: WorkingState): void {
  base.tMs = working.view.tMs;
  base.afterSeq = working.view.afterSeq;
  working.entities.commit();
  working.generations.commit();
  working.sampleTimes.commit();
  working.previousSamples.commit();
}
/** True when an event invalidates the recorded transform sample time. */
export function invalidatesTransform(event: ReplayEvent): boolean {
  if (event.kind === 'entity.remove' || event.kind === 'entity.spawn') return true;
  return event.kind === 'entity.patch' && (event.set.parent !== undefined || event.clear.includes('parent') || event.clear.includes('transform'));
}
/** True when an event records a new transform sample time. */
export function setsTransform(event: ReplayEvent): boolean {
  if (event.kind === 'entity.spawn') return event.components.transform !== undefined;
  return event.kind === 'entity.patch' && event.set.transform !== undefined;
}
export function knownReferences(state: ReplayState, components: Components, spawning?: string): void {
  for (const key of referenceEntries(components)) {
    const [network, generation] = key.split(':');
    const known = state.generations.get(network);
    requireValue(key === spawning || (known === undefined && state.restored) || Number(generation) <= (known ?? -1), 'Reference points to an unknown or future lifetime');
  }
}
/** Note when a transform was recorded and which one it replaced. */
export function recordSample(state: ReplayState, event: Extract<ReplayEvent, { entity: string }>, before: Transform | undefined): void {
  const { entity } = event;
  if (invalidatesTransform(event)) {
    state.sampleTimes.delete(entity);
    state.previousSamples.delete(entity);
  }
  if (!setsTransform(event)) return;
  const tMs = state.sampleTimes.get(entity);
  // Two samples of one moment are one sample; the older neighbour stays.
  if (tMs !== event.tMs) {
    if (before && tMs !== undefined) state.previousSamples.set(entity, { tMs, transform: before });
    else state.previousSamples.delete(entity);
  }
  state.sampleTimes.set(entity, event.tMs);
}
export function applyEvent(state: ReplayState, event: ReplayEvent): void {
  const before = 'entity' in event ? state.entities.get(event.entity)?.components.transform : undefined;
  requireValue(event.seq === state.afterSeq + 1 && event.tMs >= state.tMs, 'Event sequence/time regression or gap');
  if (event.kind === 'entity.spawn') {
    const [network, generation] = event.entity.split(':');
    const previous = state.generations.get(network);
    requireValue((previous === undefined && state.restored || Number(generation) === (previous ?? -1) + 1) && !state.entities.has(`${network}:${previous}`), 'Invalid spawn lifetime');
    knownReferences(state, event.components, event.entity);
    state.generations.set(network, Number(generation));
    state.entities.set(event.entity, { entity: event.entity, components: event.components });
  } else if (event.kind === 'entity.patch') {
    const old = state.entities.get(event.entity);
    requireValue(old, 'Patch requires active lifetime');
    const components = { ...old.components, ...event.set };
    for (const key of event.clear) delete components[key];
    knownReferences(state, event.set);
    state.entities.set(event.entity, { entity: event.entity, components });
  } else if (event.kind === 'entity.remove') {
    requireValue(state.entities.delete(event.entity), 'Removal requires active lifetime');
  }
  if ('entity' in event) recordSample(state, event, before);
  state.afterSeq = event.seq;
  state.tMs = event.tMs;
}
