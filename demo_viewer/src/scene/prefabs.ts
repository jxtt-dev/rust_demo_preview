import type { AssetCatalog } from './assets.ts';
import type { RenderCategory } from '../viewTypes.ts';

/** True when the catalog marks the prefab as a door, gate, hatch, keypad, or key
 * lock. The kind comes from the pinned prefab data; the scene treats all of
 * them as a doorway for the "Show doors" toggle. */
export function isDoorPrefab(catalog: AssetCatalog, prefabId: number | null | undefined): boolean {
  if (prefabId === null || prefabId === undefined) return false;
  const kind = catalog.prefabs[prefabId]?.kind;
  return kind === 'door' || kind === 'lock';
}

/** Scene visibility toggles that gate which rows render, label, and pick. */
export interface VisibilityToggles {
  players: boolean;
  buildings: boolean;
  doors: boolean;
  deployables: boolean;
  prefabs: boolean;
}

/** The hide toggle that covers each render category. Typed as a full record so a
 * new category must state its toggle here. */
const CATEGORY_TOGGLE: Record<RenderCategory, keyof VisibilityToggles | null> = {
  building: 'buildings', deployable: 'deployables', player: 'players', unknown: 'prefabs',
  vehicle: null, projectile: null, excluded: null,
};

/** True when a hide toggle covers a row of `category`. `isDoor` is the row's
 * door-kind membership and is read only when the doors toggle is off. */
export function hiddenByToggles(toggles: VisibilityToggles, category: RenderCategory, isDoor: boolean): boolean {
  const toggle = CATEGORY_TOGGLE[category];
  if (toggle !== null && !toggles[toggle]) return true;
  return !toggles.doors && isDoor;
}
