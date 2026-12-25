// The entity rows that the page has received. Copying the whole world to the
// page is the largest part of a seek, although most rows did not change. The
// worker and the client therefore keep the same row list, and a seek sends only
// the rows that differ. Messages arrive in order, so both lists stay equal.

import type { AdvanceDelta, EntityState, Snapshot } from './types.ts';
import { sameValue } from '../utils.ts';

/** State after a seek, as the change of the state before it. */
export interface SeekDelta extends AdvanceDelta {
  /** Every entity key in row order, when the change alone gives another order. */
  order?: string[];
}

export class RowMirror {
  private rows = new Map<string, EntityState>();

  /** Start with the rows of the first snapshot. */
  reset(rows: readonly EntityState[]): void {
    this.rows = new Map(rows.map(row => [row.entity, row]));
  }

  apply(delta: Pick<AdvanceDelta, 'changed' | 'removed'>): void {
    for (const key of delta.removed) this.rows.delete(key);
    for (const row of delta.changed) this.rows.set(row.entity, row);
  }

  /** Worker side: the change that turns the mirrored rows into `snapshot`. */
  changeTo(snapshot: Snapshot): SeekDelta {
    const { entities, ...rest } = snapshot, before = this.rows, changed: EntityState[] = [];
    // The new row objects are kept, so the next seek finds them by identity.
    this.rows = new Map();
    for (const row of entities) {
      if (!sameValue(before.get(row.entity), row)) changed.push(row);
      this.rows.set(row.entity, row);
    }
    const removed = [...before.keys()].filter(key => !this.rows.has(key));
    const delta: SeekDelta = { ...rest, changed, removed };
    // The client keeps its rows in place and appends the new ones.
    let position = 0, sameOrder = true;
    for (const key of before.keys()) if (this.rows.has(key) && entities[position++].entity !== key) { sameOrder = false; break; }
    if (sameOrder) for (const row of changed) if (!before.has(row.entity) && entities[position++].entity !== row.entity) { sameOrder = false; break; }
    if (!sameOrder) delta.order = entities.map(row => row.entity);
    return delta;
  }

  /** Client side: apply `delta` and give the full snapshot. Unchanged rows keep
   * their object. */
  snapshot(delta: SeekDelta): Snapshot {
    this.apply(delta);
    if (delta.order) {
      const { rows } = this;
      this.reset(delta.order.map(key => {
        const row = rows.get(key);
        if (!row) throw new Error(`Seek order names an unknown entity: ${key}`);
        return row;
      }));
    }
    const { tMs, afterSeq, chat, endpoints, activity } = delta;
    return { tMs, afterSeq, entities: [...this.rows.values()], chat, endpoints, activity };
  }
}
