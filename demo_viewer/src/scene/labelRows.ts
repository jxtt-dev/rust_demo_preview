import type { EntityVisual } from './entityVisual.ts';
import type { RenderCategory } from '../viewTypes.ts';

// Anchor height that clears each category's model.
const LABEL_HEIGHT: Record<RenderCategory, number> = {
  player: 2.2, vehicle: 3.2, building: 1.3, deployable: 1.3, projectile: 1.3, excluded: 1.3, unknown: 1.3,
};

export function labelHeight(category: RenderCategory): number { return LABEL_HEIGHT[category]; }

const MIN_CAPACITY = 64;

/** Label candidates in entity order. The anchors lie packed in one array, so the
 * scan of a big base does not visit tens of thousands of row objects per frame. */
export class LabelRows {
  readonly rows: EntityVisual[] = [];
  /** Anchor x, y, z per row. x is NaN for a row that cannot have a label. */
  anchors = new Float64Array(MIN_CAPACITY * 3);
  /** 1 for selected rows. */
  selected = new Uint8Array(MIN_CAPACITY);
  /** Slot per entity, or null for rows that are only read once. */
  private slots: Map<string, number> | null = null;
  private dropped = 0;

  /** Replace every row. */
  fill(rows: Iterable<EntityVisual>): this {
    this.rows.length = 0;
    this.dropped = 0;
    this.slots = null;
    for (const row of rows) this.append(row);
    return this;
  }

  /** Allow `put` and `drop` from now on. */
  track(): this {
    this.slots = new Map(this.rows.map((row, slot) => [row.entity, slot]));
    return this;
  }

  /** Store a new row at the end, or the changed values of a known one. */
  put(row: EntityVisual): void {
    const slot = this.slots?.get(row.entity);
    if (slot !== undefined) { this.write(slot, row); return; }
    this.slots?.set(row.entity, this.rows.length);
    this.append(row);
  }

  drop(entity: string): void {
    const slot = this.slots?.get(entity);
    if (slot === undefined) return;
    this.anchors[slot * 3] = NaN;
    this.slots!.delete(entity);
    this.dropped++;
  }

  /** True when most slots belong to removed rows. */
  get sparse(): boolean { return this.dropped > MIN_CAPACITY && this.dropped * 2 > this.rows.length; }

  private append(row: EntityVisual): void {
    const slot = this.rows.length;
    if (slot === this.selected.length) {
      const anchors = new Float64Array(slot * 6);
      anchors.set(this.anchors);
      this.anchors = anchors;
      const selected = new Uint8Array(slot * 2);
      selected.set(this.selected);
      this.selected = selected;
    }
    this.rows.push(row);
    this.write(slot, row);
  }

  private write(slot: number, row: EntityVisual): void {
    this.rows[slot] = row;
    this.selected[slot] = Number(row.selected);
    const at = slot * 3;
    const position = row.rendered ? row.position : null;
    this.anchors[at] = position ? position[0] : NaN;
    if (!position) return;
    this.anchors[at + 1] = position[1] + labelHeight(row.category);
    this.anchors[at + 2] = position[2];
  }
}
