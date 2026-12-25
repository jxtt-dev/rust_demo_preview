import * as THREE from 'three';
import type { AssetCatalog } from './assets.ts';
import { LOAD_PRIORITY } from './loadQueue.ts';
import { nativeQuaternion, rendererMatrix } from './poses.ts';
import { ModelGroup, type ModelSource } from './modelGroup.ts';
import type { CullView } from './cullView.ts';
import { DISTANCE_DEFAULTS } from '../utils.ts';
import type { DecorPlacement } from '../replay/types.ts';

/** Default decor render distance in metres. */
export const DEFAULT_DECOR_DISTANCE = DISTANCE_DEFAULTS.decor;
/** Decor render distance bounds in metres. */
export const MIN_DECOR_DISTANCE = 0;
export const MAX_DECOR_DISTANCE = DISTANCE_DEFAULTS.max;
/** Camera travel in metres that re-runs the distance test. Placements inside the
 * last band keep their state, so the membership lags by at most this distance. */
const CAMERA_MOVE_METRES = 1;

const WHITE = new THREE.Color(0xffffff);

interface DecorItem {
  model: string;
  matrix: THREE.Matrix4;
  /** Renderer-space anchor for camera distance. */
  position: THREE.Vector3;
}

/** Static map decor: instanced GLBs from manifest placements, gated by camera
 * distance. Placements are fixed per replay; only batch membership changes as
 * the camera moves. Models outside the decor asset list never load. */
export class DecorObjects {
  private readonly parent: THREE.Group;
  private readonly catalog: AssetCatalog;
  private readonly assets: ModelSource;
  private readonly groups = new Map<string, ModelGroup>();
  private items: DecorItem[] = [];
  private shown: boolean[] = [];
  private maxDistance = DEFAULT_DECOR_DISTANCE;
  private disposed = false;
  private readonly lastCamera = new THREE.Vector3();
  private haveCamera = false;
  private membershipDirty = true;

  constructor(parent: THREE.Group, catalog: AssetCatalog, assets: ModelSource) {
    this.parent = parent; this.catalog = catalog; this.assets = assets;
  }

  /** Placements inside the render distance, whether or not their model is loaded. */
  get inRangeCount(): number {
    let count = 0;
    for (const value of this.shown) if (value) count++;
    return count;
  }

  /** Model load errors, one per failed model. */
  get loadErrors(): string[] {
    const errors: string[] = [];
    for (const [model, group] of this.groups) if (group.error) errors.push(`${model}: ${group.error}`);
    return errors;
  }

  /** Clamp the render distance to 0..2000 m. A non-finite value is ignored. */
  setMaxDistance(value: number): void {
    if (!Number.isFinite(value)) return;
    const next = Math.min(Math.max(value, MIN_DECOR_DISTANCE), MAX_DECOR_DISTANCE);
    if (next === this.maxDistance) return;
    this.maxDistance = next;
    this.membershipDirty = true;
  }

  setPlacements(placements: readonly DecorPlacement[]): void {
    if (this.disposed) return;
    for (const group of this.groups.values()) group.dispose();
    this.groups.clear();
    this.items = [];
    this.shown = [];
    const quaternion = new THREE.Quaternion();
    for (const placement of placements) {
      if (this.catalog.prefabs[placement.prefabId]?.kind !== 'decor') continue;
      // Decor has no grades or skins; the default binding is the model.
      const model = this.catalog.bindings[`${placement.prefabId}:default`]?.model;
      if (!model) continue;
      quaternion.copy(nativeQuaternion(placement.rotation));
      const native = new THREE.Matrix4().compose(
        new THREE.Vector3(placement.position[0], placement.position[1], placement.position[2]),
        quaternion,
        new THREE.Vector3(placement.scale[0], placement.scale[1], placement.scale[2]),
      );
      const matrix = rendererMatrix(native);
      const position = new THREE.Vector3().setFromMatrixPosition(matrix);
      const slot = this.items.length;
      this.items.push({ model, matrix, position });
      this.shown.push(false);
      let group = this.groups.get(model);
      if (!group) {
        group = new ModelGroup(this.parent);
        this.groups.set(model, group);
        this.startLoad(model, group);
      }
      group.keys.add(String(slot));
    }
    this.membershipDirty = true;
  }

  /** Recompute batch membership from the camera position (renderer space). */
  update(camera: THREE.Vector3): void {
    if (this.disposed) return;
    if (!this.membershipDirty && this.haveCamera && this.lastCamera.distanceToSquared(camera) < CAMERA_MOVE_METRES * CAMERA_MOVE_METRES) return;
    this.lastCamera.copy(camera);
    this.haveCamera = true;
    this.membershipDirty = false;
    const limit = this.maxDistance * this.maxDistance;
    for (let slot = 0; slot < this.items.length; slot++) {
      const item = this.items[slot];
      const want = item.position.distanceToSquared(camera) <= limit;
      if (want === this.shown[slot]) continue;
      this.shown[slot] = want;
      const batch = this.groups.get(item.model)?.batch;
      if (!batch) continue;
      if (want) batch.set(`decor:${slot}`, item.matrix, WHITE);
      else batch.remove(`decor:${slot}`);
    }
    for (const group of this.groups.values()) group.batch?.flush();
  }

  /** Select the placements that draw in this view. Returns true when any changed. */
  cull(view: CullView): boolean {
    let changed = false;
    for (const group of this.groups.values()) if (group.batch?.cull(view)) changed = true;
    return changed;
  }

  private startLoad(model: string, group: ModelGroup): void {
    group.load(model, this.assets, LOAD_PRIORITY.decor, () => !this.disposed && this.groups.get(model) === group, () => this.modelSettled(group));
  }

  // Show the placements that are inside the range at load completion.
  private modelSettled(group: ModelGroup): void {
    for (const key of group.keys) {
      const slot = Number(key);
      if (this.shown[slot]) group.batch?.set(`decor:${slot}`, this.items[slot].matrix, WHITE);
    }
    group.batch?.flush();
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    for (const group of this.groups.values()) group.dispose();
    this.groups.clear();
    this.items = [];
    this.shown = [];
  }
}
