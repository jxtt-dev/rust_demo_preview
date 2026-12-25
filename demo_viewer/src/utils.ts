import type { InventoryContainer, InventoryItem, Vec3 } from './replay/types.ts';
import { MAX_COLLECTION } from './replay/limits.ts';

/** Parse a camera coordinate field: blank text yields NaN so the caller leaves
 * the camera unchanged. */
export function parseCoordinate(text: string): number {
  const trimmed = text.trim();
  return trimmed === '' ? NaN : Number(trimmed);
}

/** True when every component is a finite number; null components are unknown. */
export function isKnownVec3(value: readonly (number | null)[] | null | undefined): value is Vec3 {
  return Array.isArray(value) && value.length === 3 && value.every(component => typeof component === 'number' && Number.isFinite(component));
}

/** Renderer-space position as "x .. · y .. · z .." (camera readouts, search hits). */
export function formatVec3(position: readonly [number, number, number]): string {
  return `x ${position[0].toFixed(2)} · y ${position[1].toFixed(2)} · z ${position[2].toFixed(2)}`;
}

// Readout element -> its text span. The camera readout updates every frame, so
// the span is looked up once and again only after React replaces it.
const readoutSpans = new WeakMap<HTMLElement, Element>();

/** Write the camera readout text into the React-owned `.cam-readout-text` span.
 * A missing span falls back to the readout element itself. Writes only changed
 * text. */
export function setCameraReadoutText(readout: HTMLElement | null, text: string): void {
  if (!readout) return;
  let target = readoutSpans.get(readout);
  if (!target || !readout.contains(target)) {
    target = readout.querySelector('.cam-readout-text') ?? readout;
    readoutSpans.set(readout, target);
  }
  if (target.textContent !== text) target.textContent = text;
}

/** M:SS without a milliseconds part (e.g. 501000 → "8:21"). */
export function timeLabel(ms: number): string {
  return `${Math.floor(ms / 60000)}:${String(Math.floor(ms / 1000) % 60).padStart(2, '0')}`;
}

export type TimeMode = 'seconds' | 'mmss';

/** Clock formatting shared by the playbar and the seeking status line. */
export function formatMs(ms: number, mode: TimeMode): string {
  if (mode === 'seconds') return `${Math.floor(ms / 1000)}s`;
  return timeLabel(ms);
}

export interface DownloadHost {
  download(name: string, data: Blob): void;
  revoke(): void;
}

export function createDownloadHost(): DownloadHost {
  let url: string | undefined;
  let timer = 0;
  const revoke = (): void => {
    if (url !== undefined) URL.revokeObjectURL(url);
    url = undefined;
  };
  const clearTimer = (): void => {
    if (timer !== 0) {
      window.clearTimeout(timer);
      timer = 0;
    }
  };
  return {
    download(name: string, data: Blob): void {
      clearTimer();
      revoke();
      const objectUrl = URL.createObjectURL(data);
      url = objectUrl;
      const anchor = document.createElement('a');
      anchor.href = objectUrl;
      anchor.download = name;
      anchor.click();
      timer = window.setTimeout(() => { clearTimer(); revoke(); }, 10_000);
    },
    revoke(): void { clearTimer(); revoke(); },
  };
}

/** Kenneth L. Kelly's 22 colors of maximum contrast (Color Eng. 3, 26, 1965). */
export const CLAN_PALETTE = [
  0xf2f3f4, 0x222222, 0xf3c300, 0x875692, 0xf38400, 0xa1caf1, 0xbe0032, 0xc2b280,
  0x00d2c4, 0x008856, 0xe68fac, 0x0067a5, 0xf99379, 0x604e97, 0xf6a600, 0xb3446c,
  0xdcd300, 0x882d17, 0x8db600, 0x654522, 0xe25822, 0x2b3d26,
] as const;

export const NO_CLAN_COLOR = 0x9aa0a6;

/** Recorded clan id that means "no clan". */
export const NO_CLAN_ID = '0';
/** Group key and display marker for rows with no clan. */
export const NO_CLAN_KEY = '—';
/** Roster focus value that collapses every clan group. */
export const ROSTER_FOCUS_NONE = '__none__';

/** The recorded clan id, or null when the row has no real clan. */
export function realClanId(clanId: string | null | undefined): string | null {
  return clanId && clanId !== NO_CLAN_ID ? clanId : null;
}

/** Distance-control defaults and shared ceiling, in metres. */
export const DISTANCE_DEFAULTS: { full: number; label: number; decor: number; max: number } = { full: 100, label: 500, decor: 800, max: 2000 };

export function clanColorIndex(clanId: string): number {
  let hash = 0;
  for (let i = 0; i < clanId.length; i++) hash = (hash * 31 + clanId.charCodeAt(i)) >>> 0;
  return hash % CLAN_PALETTE.length;
}

export function clanColorHex(clanId: string | null): number {
  const id = realClanId(clanId);
  return id === null ? NO_CLAN_COLOR : CLAN_PALETTE[clanColorIndex(id)];
}

export function clanColorCss(clanId: string | null): string {
  return `#${clanColorHex(clanId).toString(16).padStart(6, '0')}`;
}

/** Slot ordering for icon grids: recorded slot first, overflow fills gaps. */
export function orderedItems(box: InventoryContainer | null, size: number): (InventoryItem | null)[] {
  if (!Number.isSafeInteger(size) || size < 0 || size > MAX_COLLECTION) throw new RangeError('Invalid inventory slot count');
  const placed: (InventoryItem | null)[] = new Array<InventoryItem | null>(size).fill(null);
  const used = new Set<number>();
  const seen = new Set<InventoryItem>();
  for (const item of box?.items ?? []) {
    const slot = item.slot ?? -1;
    if (slot >= 0 && slot < size && !used.has(slot)) {
      placed[slot] = item;
      used.add(slot);
      seen.add(item);
    }
  }
  for (const item of box?.items ?? []) {
    if (seen.has(item)) continue;
    const index = placed.findIndex(entry => entry === null);
    if (index === -1) break;
    placed[index] = item;
    seen.add(item);
  }
  return placed;
}

/** Content key of one item. A JSON array keeps free-text names from colliding
 * with the separators a joined string would use. */
export function itemKey(item: InventoryItem): string {
  return JSON.stringify([item.uid, item.itemId, item.slot, item.amount, item.skinId, item.shortname, item.displayName]);
}

export function containerKey(box: InventoryContainer | null): string {
  if (!box) return 'absent';
  return JSON.stringify([box.uid, box.slots, box.items.map(itemKey)]);
}

const ITEM_IMAGE_BASE = 'https://cdn.carbonmod.gg/items/';

export function itemImageUrl(shortname: string): string {
  return `${ITEM_IMAGE_BASE}${encodeURIComponent(shortname)}.png`;
}

export function sameValue(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (a === null || b === null || typeof a !== 'object' || typeof b !== 'object') return false;
  if (Array.isArray(a) || Array.isArray(b)) {
    if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) if (!sameValue(a[i], b[i])) return false;
    return true;
  }
  // A seek compares every row, so count the keys instead of listing them.
  const left = a as Record<string, unknown>, right = b as Record<string, unknown>;
  let extra = 0;
  for (const key in left) {
    const value = right[key];
    if (!sameValue(left[key], value) || (value === undefined && !Object.hasOwn(right, key))) return false;
    extra--;
  }
  for (const _ in right) extra++;
  return extra === 0;
}
