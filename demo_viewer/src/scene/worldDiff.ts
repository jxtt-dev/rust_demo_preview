import type { AdvanceDelta, EntityState, PoseEndpoint, Snapshot } from '../replay/types.ts';
import { sameValue } from '../utils.ts';
import { resolvePoseOf } from './poses.ts';
import type { Pose, PoseResolver } from './poses.ts';

export const EMPTY: Snapshot = { tMs: 0, afterSeq: -1, entities: [], endpoints: [], chat: [], activity: [] };

/** Rows the diff changed, plus the connection topology the caller must relay. */
export interface WorldDelta {
  removed: string[];
  ioChanged: EntityState[];
  topology: boolean;
  promoted: boolean;
  recompute: ReadonlySet<string>;
}

/** Snapshot and delta reconciliation with the pose and parent caches. It owns
 * row state only; the caller renders every row the diff reports as invalid. */
export class WorldDiff {
  private snapshotValue: Omit<Snapshot, 'entities'> = EMPTY;
  private rowMap = new Map<string, EntityState>();
  private endpointMap = new Map<string, PoseEndpoint>();
  private readonly poseCache = new Map<string, Pose>();
  private readonly failedCache = new Set<string>();
  private readonly transientVisiting = new Set<string>();
  private readonly childrenIndex = new Map<string, Set<string>>();
  private readonly warn: (code: string, entity: string, message: string) => void;
  private readonly isExcluded: (row: EntityState) => boolean;

  constructor(
    warn: (code: string, entity: string, message: string) => void,
    isExcluded: (row: EntityState) => boolean,
  ) {
    this.warn = warn;
    this.isExcluded = isExcluded;
  }

  get rows(): Map<string, EntityState> { return this.rowMap; }

  get snapshot(): Omit<Snapshot, 'entities'> { return this.snapshotValue; }

  get poses(): ReadonlyMap<string, Pose> { return this.poseCache; }

  row(key: string): EntityState | undefined { return this.rowMap.get(key); }

  has(key: string): boolean { return this.rowMap.has(key); }

  pose(key: string): Pose | undefined { return this.poseCache.get(key); }

  /** Replace every cache and resolve all poses. Returns the new rows in order. */
  reset(snapshot: Snapshot): readonly EntityState[] {
    this.snapshotValue = snapshot;
    this.rowMap = new Map(snapshot.entities.map(row => [row.entity, row]));
    this.endpointMap = new Map(snapshot.endpoints.map(value => [value.entity, value]));
    this.poseCache.clear();
    this.failedCache.clear();
    this.transientVisiting.clear();
    this.childrenIndex.clear();
    for (const row of snapshot.entities) {
      const parent = row.components.parent?.entity;
      if (parent) this.linkChild(parent, row.entity);
    }
    const resolver = this.resolver();
    for (const row of snapshot.entities) resolvePoseOf(row.entity, 0, resolver);
    return snapshot.entities;
  }

  /** Apply one delta, rebuild the affected pose caches, and report the rows to
   * recompute. `prepare` runs after the rows change but before pose resolution,
   * so the caller can drop the caches and visuals that the old poses fed. */
  apply(delta: AdvanceDelta, prepare?: (state: WorldDelta) => void): WorldDelta {
    const invalid = new Set<string>();
    const removed = this.removeRows(delta.removed, invalid);
    const { ioChanged, topology, promoted } = this.changeRows(delta.changed, invalid);
    this.replaceEndpoints(delta, invalid);
    const recompute = this.dependantsOf(invalid);
    const state: WorldDelta = { removed, ioChanged, topology, promoted, recompute };
    this.evict(recompute);
    prepare?.(state);
    this.transientVisiting.clear();
    const resolver = this.resolver();
    for (const key of recompute) {
      if (!this.rowMap.has(key)) continue;
      resolvePoseOf(key, 0, resolver);
    }
    return state;
  }

  clear(): void {
    this.snapshotValue = EMPTY;
    this.rowMap = new Map();
    this.endpointMap = new Map();
    this.poseCache.clear();
    this.failedCache.clear();
    this.transientVisiting.clear();
    this.childrenIndex.clear();
  }

  /** Drop removed rows and every cache entry they own. */
  private removeRows(keys: readonly string[], invalid: Set<string>): string[] {
    const removed: string[] = [];
    for (const key of keys) {
      const row = this.rowMap.get(key);
      if (row) this.unlinkParent(key, row.components.parent?.entity ?? null);
      for (const child of this.childrenIndex.get(key) ?? []) invalid.add(child);
      // Keep a non-empty child set: a later row with the same key is the parent
      // again, and its children must move with it.
      if (this.childrenIndex.get(key)?.size === 0) this.childrenIndex.delete(key);
      this.rowMap.delete(key);
      this.endpointMap.delete(key);
      this.poseCache.delete(key);
      this.failedCache.delete(key);
      invalid.add(key);
      removed.push(key);
    }
    return removed;
  }

  /** Apply changed rows to the row map and parent links. `ioChanged` lists rows
   * whose IO slots changed, `topology` is true when any did, and `promoted` is
   * true when an excluded row became a visual. */
  private changeRows(rows: readonly EntityState[], invalid: Set<string>): { ioChanged: EntityState[]; topology: boolean; promoted: boolean } {
    const ioChanged: EntityState[] = [];
    let topology = false, promoted = false;
    for (const row of rows) {
      const old = this.rowMap.get(row.entity);
      if (old?.components.parent?.entity !== row.components.parent?.entity) this.unlinkParent(row.entity, old?.components.parent?.entity ?? null);
      this.rowMap.set(row.entity, row);
      this.linkChild(row.components.parent?.entity ?? null, row.entity);
      if (!sameValue(old?.components.io, row.components.io)) { ioChanged.push(row); topology = true; }
      if (old && !this.isExcluded(row) && this.isExcluded(old)) promoted = true;
      invalid.add(row.entity);
    }
    return { ioChanged, topology, promoted };
  }

  /** Replace the endpoint map and the cursor. Keys that had or have an endpoint
   * are invalid, because their poses may move. */
  private replaceEndpoints(delta: AdvanceDelta, invalid: Set<string>): void {
    const previousEndpoints = this.endpointMap;
    const newEndpoints = new Map<string, PoseEndpoint>();
    for (const endpoint of delta.endpoints) newEndpoints.set(endpoint.entity, endpoint);
    for (const key of previousEndpoints.keys()) invalid.add(key);
    for (const key of newEndpoints.keys()) invalid.add(key);
    this.endpointMap = newEndpoints;
    this.snapshotValue = { tMs: delta.tMs, afterSeq: delta.afterSeq, chat: delta.chat, endpoints: delta.endpoints, activity: delta.activity };
  }

  /** The invalid keys plus every entity that reads them through parent links. */
  private dependantsOf(invalid: ReadonlySet<string>): Set<string> {
    const recompute = new Set<string>();
    const queue = [...invalid];
    while (queue.length) {
      const key = queue.pop();
      if (key === undefined || recompute.has(key)) continue;
      recompute.add(key);
      for (const child of this.childrenIndex.get(key) ?? []) if (!recompute.has(child)) queue.push(child);
    }
    return recompute;
  }

  /** Evict affected poses first so recomputed parents never reuse stale matrices. */
  private evict(recompute: ReadonlySet<string>): void {
    for (const key of recompute) {
      if (!this.rowMap.has(key)) continue;
      this.poseCache.delete(key);
      this.failedCache.delete(key);
    }
  }

  private resolver(): PoseResolver<Pose> {
    return {
      rows: this.rowMap,
      endpoints: this.endpointMap,
      tMs: this.snapshotValue.tMs,
      result: this.poseCache,
      failed: this.failedCache,
      visiting: this.transientVisiting,
      warn: this.warn,
    };
  }

  private linkChild(parentKey: string | null, childKey: string): void {
    if (!parentKey) return;
    let siblings = this.childrenIndex.get(parentKey);
    if (!siblings) { siblings = new Set(); this.childrenIndex.set(parentKey, siblings); }
    siblings.add(childKey);
  }

  private unlinkParent(childKey: string, parentKey: string | null): void {
    if (!parentKey) return;
    const siblings = this.childrenIndex.get(parentKey);
    if (!siblings) return;
    siblings.delete(childKey);
    // Drop the empty set so long replays do not accumulate dead keys.
    if (siblings.size === 0) this.childrenIndex.delete(parentKey);
  }
}
