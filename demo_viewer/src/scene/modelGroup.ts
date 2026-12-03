import type * as THREE from 'three';
import { InstanceBatch } from './instanceBatch.ts';
import type { AssetHandle, Bounds } from './assets.ts';

/** One loaded model shared by a set of render keys, with its instanced batch.
 * The owner keeps the key set and decides when the group is unused. */
export class ModelGroup {
  readonly keys = new Set<string>();
  batch?: InstanceBatch;
  /** Load or batch-build failure for this model, when it failed. */
  error?: string;
  private readonly parent: THREE.Group;
  private handle?: AssetHandle;

  constructor(parent: THREE.Group) {
    this.parent = parent;
  }

  /** Bounds of the loaded model, or undefined while it loads. */
  get bounds(): Bounds | undefined {
    return this.handle?.bounds;
  }

  /** Acquire the model once. A stale reply (the owner replaced or dropped this
   * group) releases the handle. `settled` runs after attach or error. */
  load(model: string, acquire: (key: string) => Promise<AssetHandle>, current: () => boolean, settled: (group: ModelGroup) => void): void {
    void (async () => {
      let handle: AssetHandle;
      try {
        handle = await acquire(model);
      } catch (error) {
        if (!current()) return;
        this.error = String(error);
        settled(this);
        return;
      }
      if (!current()) { handle.release(); return; }
      this.attach(handle);
      settled(this);
    })();
  }

  /** Build the batch from a loaded handle. A model with no static mesh records
   * its error and releases the handle instead of throwing at the caller. */
  attach(handle: AssetHandle): void {
    try {
      this.batch = new InstanceBatch(this.parent, handle.scene, handle.model.correction);
      this.handle = handle;
    } catch (error) {
      handle.release();
      this.error = String(error);
    }
  }

  /** Drop the batch and release the shared model. */
  dispose(): void {
    this.batch?.dispose();
    this.handle?.release();
    this.batch = undefined;
    this.handle = undefined;
  }
}
