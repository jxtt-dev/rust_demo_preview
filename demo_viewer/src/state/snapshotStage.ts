import type { AdvanceDelta, EntityState, Snapshot } from '../replay/types.ts';

/** Scene work staged for the next presentation: a whole snapshot, or the
 * changed and removed rows since the last presentation. */
export type SceneUpdate = { kind: 'full'; snapshot: Snapshot } | { kind: 'delta'; delta: AdvanceDelta };

/** The applied playback data of the open replay: the cursor (with its chat,
 * activity, and endpoints) and entity rows from the last snapshot or delta. It
 * also records the scene changes that have not been presented yet. */
export class SnapshotStage {
  private cursor: Omit<Snapshot, 'entities'> | undefined;
  private entities = new Map<string, EntityState>();
  private sceneChanges = new Map<string, EntityState>();
  private sceneRemovals = new Set<string>();
  /** A full snapshot replaces every row; a delta only patches the staged rows. */
  private sceneUpdate: 'full' | 'delta' | null = null;

  get snapshot(): Omit<Snapshot, 'entities'> | undefined { return this.cursor; }

  entityList(): EntityState[] { return [...this.entities.values()]; }

  clear(): void {
    this.entities.clear();
    this.cursor = undefined;
    this.sceneUpdate = null;
    this.sceneChanges.clear();
    this.sceneRemovals.clear();
  }

  applyFull(value: Snapshot): void {
    this.entities = new Map(value.entities.map(row => [row.entity, row]));
    this.cursor = { tMs: value.tMs, afterSeq: value.afterSeq, chat: value.chat, endpoints: value.endpoints, activity: value.activity };
    this.sceneUpdate = 'full';
    this.sceneChanges.clear();
    this.sceneRemovals.clear();
  }

  applyDelta(delta: AdvanceDelta): void {
    // A pending full snapshot already carries every merged row.
    if (this.sceneUpdate === null) this.sceneUpdate = 'delta';
    for (const row of delta.changed) {
      this.entities.set(row.entity, row);
      this.sceneChanges.set(row.entity, row);
      this.sceneRemovals.delete(row.entity);
    }
    for (const key of delta.removed) {
      this.entities.delete(key);
      this.sceneChanges.delete(key);
      this.sceneRemovals.add(key);
    }
    this.cursor = { tMs: delta.tMs, afterSeq: delta.afterSeq, chat: delta.chat, endpoints: delta.endpoints, activity: delta.activity };
  }

  /** Take the staged scene work and reset the staging. Null when nothing changed. */
  takeSceneUpdate(): SceneUpdate | null {
    const kind = this.sceneUpdate, cursor = this.cursor;
    let update: SceneUpdate | null = null;
    if (cursor && kind === 'full') update = { kind, snapshot: { ...cursor, entities: this.entityList() } };
    else if (cursor && kind === 'delta') {
      update = { kind, delta: { tMs: cursor.tMs, afterSeq: cursor.afterSeq, changed: [...this.sceneChanges.values()], removed: [...this.sceneRemovals], chat: cursor.chat, endpoints: cursor.endpoints, activity: cursor.activity } };
    }
    this.sceneUpdate = null;
    this.sceneChanges.clear();
    this.sceneRemovals.clear();
    return update;
  }
}
