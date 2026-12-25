import * as THREE from 'three';
import type { EntityVisual } from './entityVisual.ts';
import type { LabelRows } from './labelRows.ts';
import { DISTANCE_DEFAULTS, orderedItems } from '../utils.ts';
import type { InventoryContainer } from '../replay/types.ts';

export const MAX_SCENE_LABELS = 256;

const _viewProjection = new THREE.Matrix4();
/** Candidates collected before the farthest ones are dropped. */
const CANDIDATE_LIMIT = MAX_SCENE_LABELS * 4;
// Reused candidate objects; a steady frame allocates no object per label.
const _candidates: { row: EntityVisual; distance: number; order: number }[] = [];

// Label candidates are bounded; selected objects get priority.
// Candidate objects are reused between calls, so read the returned rows before the next call.
export function visibleLabels(sources: readonly LabelRows[], camera: THREE.PerspectiveCamera, keep: (row: EntityVisual, distance: number) => boolean) {
  let count = 0;
  let order = 0;
  let overflow = false;
  // Once more labels qualify than can draw, a row at this distance or beyond loses
  // to all of them. That spares a big base the tests below for most rows.
  let farthest = Infinity;
  const m = _viewProjection.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse).elements;
  const { x: cameraX, y: cameraY, z: cameraZ } = camera.position;
  for (const { rows, anchors, selected } of sources) {
    for (let slot = 0; slot < rows.length; slot++) {
      // Cheap gates first: projection runs only for labels that can draw.
      const x = anchors[slot * 3];
      if (Number.isNaN(x)) continue;
      const y = anchors[slot * 3 + 1];
      const z = anchors[slot * 3 + 2];
      const distance = Math.sqrt((x - cameraX) ** 2 + (y - cameraY) ** 2 + (z - cameraZ) ** 2);
      if (distance >= farthest && selected[slot] === 0) continue;
      const row = rows[slot];
      if (!keep(row, distance)) continue;
      // Clip-space test: inside the depth range and 10 % past the screen edges.
      const w = m[3] * x + m[7] * y + m[11] * z + m[15];
      if (w <= 0 || Math.abs(m[2] * x + m[6] * y + m[10] * z + m[14]) > w ||
          Math.abs(m[0] * x + m[4] * y + m[8] * z + m[12]) >= 1.1 * w ||
          Math.abs(m[1] * x + m[5] * y + m[9] * z + m[13]) >= 1.1 * w) continue;
      let candidate = _candidates[count];
      if (candidate) {
        candidate.row = row;
        candidate.distance = distance;
        candidate.order = order;
      } else {
        candidate = { row, distance, order };
        _candidates[count] = candidate;
      }
      order++;
      if (++count === CANDIDATE_LIMIT) {
        selectFirst(count, MAX_SCENE_LABELS);
        count = MAX_SCENE_LABELS;
        overflow = true;
        farthest = 0;
        for (let i = 0; i < count; i++) if (!_candidates[i].row.selected) farthest = Math.max(farthest, _candidates[i].distance);
      }
    }
  }
  if (count > MAX_SCENE_LABELS) {
    overflow = true;
    selectFirst(count, MAX_SCENE_LABELS);
  }
  const labels = _candidates.slice(0, Math.min(count, MAX_SCENE_LABELS));
  labels.sort(labelOrder);
  return { labels, overflow };
}

type Candidate = (typeof _candidates)[number];

// Selected rows first, then the nearest. Rows at one spot, such as a door in its
// frame, keep their entity order, so overlapping labels never swap.
function labelOrder(a: Candidate, b: Candidate): number {
  return Number(b.row.selected) - Number(a.row.selected) || a.distance - b.distance || a.order - b.order;
}

/** Move the first `wanted` of `count` candidates to the front, in any order. */
function selectFirst(count: number, wanted: number): void {
  let low = 0;
  let high = count - 1;
  while (low < high) {
    const pivot = _candidates[(low + high) >> 1];
    let i = low;
    let j = high;
    while (i <= j) {
      while (labelOrder(_candidates[i], pivot) < 0) i++;
      while (labelOrder(_candidates[j], pivot) > 0) j--;
      if (i <= j) {
        const swap = _candidates[i];
        _candidates[i] = _candidates[j];
        _candidates[j] = swap;
        i++;
        j--;
      }
    }
    if (wanted - 1 <= j) high = j;
    else if (wanted - 1 >= i) low = i;
    else return;
  }
}

// Scene label text with proxy/placement decorations.
export function labelText(row: EntityVisual, annotations: boolean): string {
  let placement = '';
  if (annotations && row.placement === 'unverified-world') placement = '[unverified placement] ';
  else if (annotations && row.placement === 'derived-parent') placement = '[derived placement] ';
  let kind = '';
  if (annotations && row.referenceProxy) kind = `[reference model=${row.rawModel ?? 'unknown'}] `;
  else if (annotations && row.proxy) kind = '[proxy] ';
  return `${placement}${kind}${row.name}`;
}

// Without annotations only player labels draw.
export function labelShown(row: EntityVisual, annotations: boolean): boolean {
  return annotations || row.category === 'player';
}

// ---------------------- player label settings and helpers ----------------------

// Player labels are fixed screen size; bands default full/label distances.
export const PLAYER_FULL_LABEL_DISTANCE = DISTANCE_DEFAULTS.full;
export const PLAYER_LABEL_DISTANCE = DISTANCE_DEFAULTS.label;
export const MAX_LABEL_DISTANCE = DISTANCE_DEFAULTS.max;
const PLAYER_NAME_MAX = 20;

// Truncate to 20 code points plus ellipsis.
export function truncatePlayerName(name: string): string {
  const points = Array.from(name);
  return points.length > PLAYER_NAME_MAX ? `${points.slice(0, PLAYER_NAME_MAX).join('')}…` : name;
}
// Label mode by camera distance.
export type PlayerLabelMode = 'full' | 'distant' | 'none';
export function playerLabelMode(distance: number, fullDistance: number, labelDistance: number): PlayerLabelMode {
  if (distance <= fullDistance) return 'full';
  if (distance <= labelDistance) return 'distant';
  return 'none';
}

// One square icon entry for a label row.
export interface LabelIcon { shortname: string | null; displayName: string | null; uid: string | null; held: boolean }
// Icon squares in slot order; keepEmpty preserves every slot (belt row).
export function labelIconRow(box: InventoryContainer | null, size: number, heldUid: string | null, keepEmpty = false): LabelIcon[] {
  const icons: LabelIcon[] = [];
  for (const item of orderedItems(box, size)) {
    if (!item) {
      if (keepEmpty) icons.push({ shortname: null, displayName: null, uid: null, held: false });
      continue;
    }
    icons.push({ shortname: item.shortname ?? null, displayName: item.displayName ?? null,
      uid: item.uid, held: item.uid !== null && item.uid === heldUid });
  }
  return icons;
}

/** Free slots kept at most after a peak. Keep every slot the scene can use, so a
 * pan that releases a full label set does not destroy and recreate its textures. */
const MAX_FREE_SLOTS = MAX_SCENE_LABELS;

// Bounded per-entity label slot pool keyed by entity.
export class LabelSlotPool<T> {
  private readonly owner = new Map<string, T>();
  private readonly free: T[] = [];
  private readonly create: () => T;
  private readonly release: ((slot: T) => void) | undefined;
  private readonly maxFree: number;
  constructor(create: () => T, release?: (slot: T) => void, maxFree = MAX_FREE_SLOTS) {
    this.create = create;
    this.release = release;
    this.maxFree = maxFree;
  }
  // Release owners not in `active`; slots beyond the free limit are destroyed.
  beginFrame(active: ReadonlySet<string>): T[] {
    const released: T[] = [];
    for (const [entity, slot] of this.owner) {
      if (active.has(entity)) continue;
      released.push(slot);
      this.owner.delete(entity);
      if (this.free.length < this.maxFree) this.free.push(slot);
      else this.release?.(slot);
    }
    return released;
  }
  // Stable slot for `entity`; reuse a released slot first.
  get(entity: string): T {
    let slot = this.owner.get(entity);
    if (slot === undefined) {
      slot = this.free.pop() ?? this.create();
      this.owner.set(entity, slot);
    }
    return slot;
  }

  get size(): number { return this.owner.size + this.free.length; }

  owns(entity: string): boolean { return this.owner.has(entity); }
  clear(): void { this.owner.clear(); this.free.length = 0; }
}

// Per-frame label configuration.
export interface LabelSettings {
  annotations: boolean;
  playerLabelsVisible: boolean;
  playerFullLabelDistance: number;
  playerLabelDistance: number;
  playerGearVisible: boolean;
  playerBeltVisible: boolean;
}
