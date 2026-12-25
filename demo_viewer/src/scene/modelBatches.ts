import * as THREE from 'three';
import type { Bounds } from './assets.ts';
import { LOAD_PRIORITY } from './loadQueue.ts';
import { InstanceBatch } from './instanceBatch.ts';
import { ModelGroup, type ModelSource } from './modelGroup.ts';
import type { CullView } from './cullView.ts';

const PLAYER_RADIUS = 0.35;      // body capsule radius
const PLAYER_BODY_LENGTH = 0.6;  // body capsule cylinder length -> body total height 2*0.35+0.6 = 1.3
const PLAYER_BODY_Y = 0.65;      // body capsule center height (body spans 0..1.3)
export const PLAYER_HEAD_RADIUS = 0.25; // head sphere radius
export const PLAYER_HEAD_Y = 1.55;      // head sphere center height (head spans 1.3..1.8)

export interface AssetProvider extends ModelSource { readonly usage: { models: number; encodedBytes: number; decodedBytes: number } }
export interface Desired { model: string; matrix: THREE.Matrix4; color: THREE.Color }

/** Instanced draw batches: the built-in player and proxy figures, and one batch
 * per model. The caller decides which render keys are shown. `onGroupSettled`
 * receives a model and the render keys of its group once its asset has loaded or
 * failed, so the caller can place or re-evaluate them. */
export class ModelBatches {
  private readonly parent: THREE.Group;
  private readonly assets: AssetProvider;
  private readonly onGroupSettled: (model: string, renderKeys: readonly string[]) => void;
  private readonly builtin = new Map<string, InstanceBatch>();
  private readonly groups = new Map<string, ModelGroup>();
  private readonly ownedGeometry = [new THREE.CapsuleGeometry(PLAYER_RADIUS, PLAYER_BODY_LENGTH, 4, 8), new THREE.SphereGeometry(PLAYER_HEAD_RADIUS, 16, 12), new THREE.BoxGeometry(1, 1, 1)];
  private readonly ownedMaterial = [new THREE.MeshStandardMaterial({ color: 0xffffff }), new THREE.MeshBasicMaterial({ color: 0xff66ce, wireframe: true })];
  private disposed = false;

  constructor(parent: THREE.Group, assets: AssetProvider, onGroupSettled: (model: string, renderKeys: readonly string[]) => void) {
    this.parent = parent;
    this.assets = assets;
    this.onGroupSettled = onGroupSettled;
    {
      const root = new THREE.Group();
      const body = new THREE.Mesh(this.ownedGeometry[0], this.ownedMaterial[0]); body.position.y = PLAYER_BODY_Y;
      const head = new THREE.Mesh(this.ownedGeometry[1], this.ownedMaterial[0]); head.position.y = PLAYER_HEAD_Y;
      root.add(body, head);
      this.builtin.set('$player', new InstanceBatch(parent, root));
    }
    {
      const root = new THREE.Group(); root.add(new THREE.Mesh(this.ownedGeometry[2], this.ownedMaterial[1]));
      this.builtin.set('$proxy', new InstanceBatch(parent, root));
    }
  }

  /** Show an instance in its model's batch, creating the model group on first use. */
  set(renderKey: string, value: Desired): void {
    if (this.disposed) return;
    const builtin = this.builtin.get(value.model);
    if (builtin) { builtin.set(renderKey, value.matrix, value.color); return; }
    let group = this.groups.get(value.model);
    if (!group) {
      group = new ModelGroup(this.parent);
      this.groups.set(value.model, group);
      this.startLoad(value.model, group);
    }
    group.keys.add(renderKey);
    group.batch?.set(renderKey, value.matrix, value.color);
  }

  /** Move an instance that is already shown in its batch. Does not create groups. */
  update(renderKey: string, value: Desired): void {
    if (this.disposed) return;
    const builtin = this.builtin.get(value.model);
    if (builtin) { builtin.set(renderKey, value.matrix, value.color); return; }
    this.groups.get(value.model)?.batch?.set(renderKey, value.matrix, value.color);
  }

  /** Remove an instance from its batch and release its group key. */
  remove(renderKey: string, model: string): void {
    if (this.disposed) return;
    this.builtin.get(model)?.remove(renderKey);
    const group = this.groups.get(model);
    group?.batch?.remove(renderKey);
    group?.keys.delete(renderKey);
  }

  /** Free an instance's batch slot but keep its group key, so a hidden model is
   * not disposed and restores without a reload. */
  hide(renderKey: string, model: string): void {
    if (this.disposed) return;
    this.builtin.get(model)?.remove(renderKey);
    this.groups.get(model)?.batch?.remove(renderKey);
  }

  /** Drop every render key and instance. Groups and their assets stay until
   * `disposeEmpty` frees them, so a full snapshot can rebuild
   * the key sets without a model reload. */
  reset(): void {
    for (const group of this.groups.values()) {
      group.batch?.clear();
      group.keys.clear();
    }
    for (const batch of this.builtin.values()) batch.clear();
  }

  /** Add a render key to its model group without an instance, for a hidden row
   * that must keep the group and its asset. */
  claim(renderKey: string, model: string): void {
    if (this.disposed || this.builtin.has(model)) return;
    let group = this.groups.get(model);
    if (!group) {
      group = new ModelGroup(this.parent);
      this.groups.set(model, group);
      this.startLoad(model, group);
    }
    group.keys.add(renderKey);
  }

  /** True when an instance of the model can draw at once. */
  isReady(model: string): boolean {
    const group = this.groups.get(model);
    return group ? group.batch !== undefined : this.assets.loadedBounds?.(model) !== undefined;
  }

  /** Load error of a model group, when its load failed. */
  loadError(model: string): string | undefined {
    return this.groups.get(model)?.error;
  }

  /** Bounds of a loaded model, or undefined while it loads. */
  bounds(model: string): Bounds | undefined {
    const group = this.groups.get(model);
    return group ? group.bounds : this.assets.loadedBounds?.(model);
  }

  flush(): void {
    for (const batch of this.builtin.values()) batch.flush();
    for (const group of this.groups.values()) group.batch?.flush();
  }

  /** Select the instances that draw in this view. Returns true when any batch changed. */
  cull(view: CullView): boolean {
    let changed = false;
    for (const batch of this.builtin.values()) if (batch.cull(view)) changed = true;
    for (const group of this.groups.values()) if (group.batch?.cull(view)) changed = true;
    return changed;
  }

  /** Dispose model groups that no instance uses any more. */
  disposeEmpty(): void {
    for (const [model, group] of this.groups) {
      if (group.keys.size === 0) { group.dispose(); this.groups.delete(model); }
    }
  }

  /** Test inventory: batch, instance, and pending-model counts. */
  get usage(): { batches: number; instances: number; pendingModels: number } {
    let batches = 0;
    let instances = 0;
    let pendingModels = 0;
    for (const batch of this.builtin.values()) {
      if (batch.count > 0) batches++;
      instances += batch.count;
    }
    for (const group of this.groups.values()) {
      if (group.batch) {
        batches++;
        instances += group.batch.count;
      } else if (!group.error) pendingModels++;
    }
    return { batches, instances, pendingModels };
  }

  /** X-ray overlay: player figures draw on top (depth off). */
  setPlayerOverlay(enable: boolean): void {
    const material = this.ownedMaterial[0];
    material.depthTest = !enable;
    material.depthWrite = !enable;
    this.builtin.get('$player')?.setRenderOrder(enable ? 5 : 0);
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    for (const group of this.groups.values()) group.dispose();
    for (const batch of this.builtin.values()) batch.dispose();
    for (const geometry of this.ownedGeometry) geometry.dispose();
    for (const material of this.ownedMaterial) material.dispose();
    this.groups.clear();
    this.builtin.clear();
  }

  // Load one model group; late callbacks are discarded.
  private startLoad(model: string, group: ModelGroup): void {
    group.load(model, this.assets, LOAD_PRIORITY.shown, () => !this.disposed && this.groups.get(model) === group, () => this.refresh(model));
  }

  private refresh(model: string): void {
    const group = this.groups.get(model);
    if (!group) return;
    if (group.keys.size === 0) { group.dispose(); this.groups.delete(model); return; }
    group.batch?.reserve(group.keys.size);
    this.onGroupSettled(model, [...group.keys]);
  }
}
