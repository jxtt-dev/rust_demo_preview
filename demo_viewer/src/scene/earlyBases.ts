import * as THREE from 'three';
import type { AdvanceDelta, EarlyEntity } from '../replay/types.ts';
import type { ViewToggles } from '../viewTypes.ts';
import { timeLabel } from '../utils.ts';
import type { AssetCatalog } from './assets.ts';
import type { CullView } from './cullView.ts';
import type { EntityVisual } from './entityVisual.ts';
import type { LabelRows } from './labelRows.ts';
import { LOAD_PRIORITY } from './loadQueue.ts';
import type { AssetProvider } from './modelBatches.ts';
import { WorldObjects } from './worldObjects.ts';

/** Rows placed at once, and the time that one frame may spend on placing. */
const PLACE_ROWS = 256;
const PLACE_MS = 4;

/** Where the game keeps the objects that players place. Its other folders also
 * hold dropped items, crates, junk piles, and rubble. */
const PLACED_FOLDERS = ['assets/prefabs/deployable/', 'assets/prefabs/building/', 'assets/prefabs/npc/autoturret/', 'assets/prefabs/npc/sam_site_turret/'];
/** Boats move, crates and bodies are not part of a base. */
const NOT_PLACED = /boat|lockedcrate|corpse|cannonball|drone|balloon/;

/** True for a building part, a door, or an object that a player places and that
 * stays where it is. */
export function isFixedPart(catalog: AssetCatalog, prefabId: number | null): boolean {
  const prefab = prefabId === null ? undefined : catalog.prefabs[prefabId];
  if (!prefab) return false;
  if (prefab.category === 'building') return true;
  if (prefab.category !== 'deployable' || NOT_PLACED.test(prefab.path)) return false;
  return prefab.kind === 'door' || PLACED_FOLDERS.some(folder => prefab.path.startsWith(folder)) || prefab.path.includes('deployed');
}

/** Draws the parts of bases that the recording has not delivered yet, although
 * they stood there before it began. This is a layer of its own: the entities,
 * counts, and warnings of the world never contain these objects. An object
 * leaves the layer in the same step in which its recorded row joins the world. */
export class EarlyBases {
  private readonly parent: THREE.Group;
  private readonly catalog: AssetCatalog;
  private readonly assets: AssetProvider;
  private readonly known = new Map<string, EarlyEntity>();
  /** The known objects by arrival; those before `arrived` have their rows. */
  private order: EarlyEntity[] = [];
  private arrived = 0;
  private readonly placed = new Set<string>();
  /** Objects to place, the nearest at the end. */
  private queue: EarlyEntity[] = [];
  private queueStale = false;
  private world?: WorldObjects;
  /** The world holds every row up to this event. Null before the first state. */
  private cursor: number | null = null;
  private view: ViewToggles;

  constructor(parent: THREE.Group, catalog: AssetCatalog, assets: AssetProvider, view: ViewToggles) {
    this.parent = parent;
    this.catalog = catalog;
    // The models of the recorded picture load first.
    this.assets = {
      acquire: key => assets.acquire(key, LOAD_PRIORITY.decor),
      acquireLoaded: key => assets.acquireLoaded?.(key),
      loadedBounds: key => assets.loadedBounds?.(key),
      get usage() { return assets.usage; },
    };
    this.view = view;
  }

  /** The objects in the layer. */
  get entities(): Iterable<EntityVisual> { return this.world?.entities ?? []; }

  /** The objects in the layer as label candidates. */
  get labelRows(): LabelRows | undefined { return this.world?.labelRows; }

  dropLabelRows(): void { this.world?.dropLabelRows(); }

  add(rows: readonly EarlyEntity[]): void {
    for (const row of rows) {
      if (!isFixedPart(this.catalog, row.components.network.prefabId)) continue;
      this.known.set(row.entity, row);
    }
    this.order = [...this.known.values()].sort((a, b) => a.seq - b.seq);
    this.arrived = this.countArrived();
    this.queueStale = true;
  }

  /** The world now holds the state after event `afterSeq`. */
  setCursor(afterSeq: number): void {
    const before = this.cursor;
    this.cursor = afterSeq;
    if (before === null || afterSeq < before) {
      // A jump back makes rows early again.
      this.arrived = this.countArrived();
      this.queueStale = true;
      return;
    }
    const gone: string[] = [];
    for (; this.arrived < this.order.length && !this.isEarly(this.order[this.arrived]); this.arrived++) {
      const { entity } = this.order[this.arrived];
      if (this.placed.has(entity)) gone.push(entity);
    }
    if (this.arrived === this.order.length) this.clear();
    else this.change([], gone);
  }

  setView(view: ViewToggles): void {
    if (view.earlyBases !== this.view.earlyBases) this.queueStale = true;
    this.view = view;
    if (!view.earlyBases) this.clear();
    else this.applyView();
  }

  /** Place waiting objects, the nearest first. Returns true when the picture changed. */
  step(camera: THREE.Vector3): boolean {
    if (this.queueStale) this.fillQueue(camera);
    if (!this.queue.length) return false;
    const end = performance.now() + PLACE_MS;
    do {
      const rows = this.queue.splice(-PLACE_ROWS).filter(row => this.isEarly(row));
      if (rows.length) this.change(rows, []);
    } while (this.queue.length && performance.now() < end);
    return true;
  }

  cull(view: CullView): boolean { return this.world?.cull(view) ?? false; }

  dispose(): void {
    this.clear();
    this.known.clear();
    this.order = [];
    this.arrived = 0;
  }

  private countArrived(): number {
    const first = this.order.findIndex(row => this.isEarly(row));
    return first < 0 ? this.order.length : first;
  }

  private isEarly(row: EarlyEntity): boolean {
    return this.cursor !== null && row.seq > this.cursor;
  }

  private fillQueue(camera: THREE.Vector3): void {
    this.queueStale = false;
    this.queue = [];
    if (!this.view.earlyBases || this.cursor === null) return;
    const waiting: { row: EarlyEntity; distance: number }[] = [];
    for (let i = this.arrived; i < this.order.length; i++) {
      const row = this.order[i];
      if (this.placed.has(row.entity)) continue;
      const [x, y, z] = row.components.transform?.position ?? [];
      if (x == null || y == null || z == null) continue;
      // The renderer negates the native X axis.
      waiting.push({ row, distance: (x + camera.x) ** 2 + (y - camera.y) ** 2 + (z - camera.z) ** 2 });
    }
    waiting.sort((a, b) => b.distance - a.distance);
    this.queue = waiting.map(entry => entry.row);
  }

  private change(changed: EarlyEntity[], removed: string[]): void {
    if (!changed.length && !removed.length) return;
    if (!this.world) {
      this.world = new WorldObjects(this.parent, this.catalog, this.assets, key => ` (recorded from ${timeLabel(this.known.get(key)?.tMs ?? 0)})`);
      this.applyView();
    }
    for (const row of changed) this.placed.add(row.entity);
    for (const key of removed) this.placed.delete(key);
    this.world.applyDelta({ ...NO_CHANGE, changed, removed });
  }

  private applyView(): void {
    this.world?.setBuildingsVisible(this.view.showBuildings);
    this.world?.setDoorsVisible(this.view.showDoors);
    this.world?.setDeployablesVisible(this.view.showDeployables);
  }

  /** Remove every object from the picture; `known` stays for a jump back. */
  private clear(): void {
    this.world?.dispose();
    this.world = undefined;
    this.placed.clear();
    this.queue = [];
  }
}

const NO_CHANGE: AdvanceDelta = { tMs: 0, afterSeq: -1, changed: [], removed: [], endpoints: [], chat: [], activity: [] };
