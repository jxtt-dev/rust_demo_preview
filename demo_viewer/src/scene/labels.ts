import * as THREE from 'three';
import type { RenderCategory } from '../viewTypes.ts';
import type { EntityVisual } from './entityVisual.ts';
import { DISTANCE_DEFAULTS, orderedItems } from '../utils.ts';
import type { InventoryContainer } from '../replay/types.ts';

export const MAX_SCENE_LABELS = 256;

const _labelPoint = new THREE.Vector3();
const _labelProjected = new THREE.Vector3();
// Reused candidate objects; a steady frame allocates no object per label.
const _candidates: { row: EntityVisual; distance: number }[] = [];

// Anchor height that clears each category's model.
const LABEL_HEIGHT: Record<RenderCategory, number> = {
  player: 2.2, vehicle: 3.2, building: 1.3, deployable: 1.3, projectile: 1.3, excluded: 1.3, unknown: 1.3,
};

// Label candidates are bounded; selected objects get priority. Anchor heights clear each category.
export function labelHeight(category: RenderCategory): number { return LABEL_HEIGHT[category]; }

// Candidate objects are reused between calls, so read the returned rows before the next call.
export function visibleLabels(entities: readonly EntityVisual[], camera: THREE.PerspectiveCamera, keep: (row: EntityVisual, distance: number) => boolean) {
  let count = 0;
  for (const row of entities) {
    // Cheap gates first: projection runs only for labels that can draw.
    if (!row.rendered || !row.position) continue;
    _labelPoint.fromArray(row.position);
    _labelPoint.y += labelHeight(row.category);
    const distance = _labelPoint.distanceTo(camera.position);
    if (!keep(row, distance)) continue;
    _labelProjected.copy(_labelPoint).project(camera);
    if (_labelProjected.z < -1 || _labelProjected.z > 1 || Math.abs(_labelProjected.x) >= 1.1 || Math.abs(_labelProjected.y) >= 1.1) continue;
    let candidate = _candidates[count];
    if (candidate) {
      candidate.row = row;
      candidate.distance = distance;
    } else {
      candidate = { row, distance };
      _candidates[count] = candidate;
    }
    count++;
  }
  const overflow = count > MAX_SCENE_LABELS;
  const labels = _candidates.slice(0, count);
  labels.sort((a, b) => Number(b.row.selected) - Number(a.row.selected) || a.distance - b.distance);
  if (labels.length > MAX_SCENE_LABELS) labels.length = MAX_SCENE_LABELS;
  return { labels, overflow };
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
