// Roster/inspector helpers: identity classification, name resolution, and
// inventory/description formatting. No DOM, no React — shared by the React UI,
// the facade, and the node test suite.

import type {
  Components,
  EntityState,
  InventoryRole,
  PlayerCatalog,
  PlayerObservation,
  Snapshot,
} from '../replay/types.ts';
import { NO_CLAN_KEY, realClanId } from '../utils.ts';

/** Held-item search order across a player's inventory containers. */
const HELD_SEARCH_ORDER = ['belt', 'main', 'wear'] as const satisfies readonly InventoryRole[];

export type RosterKind = 'player' | 'npc' | 'other';

/** Inputs that decide the initial open state of one roster group. */
export interface RosterGroupOpen {
  /** A scene-label click asked for this group. */
  requested: boolean;
  /** A search matches the rows of this group. */
  hasQuery: boolean;
  /** The demo focus selected one clan. */
  focused: boolean;
  /** This group is the focused clan. */
  isFocus: boolean;
  /** This group is the no-clan or a non-clan group. */
  noClan: boolean;
}

/** True when a roster group opens: a request or a search match wins, then the
 * demo focus, then every clan except the no-clan group. */
export function rosterGroupOpens(group: RosterGroupOpen): boolean {
  if (group.requested || group.hasQuery) return true;
  return group.focused ? group.isFocus : !group.noClan;
}

/** Open trigger for a group. A query change re-applies the default open state
 * without remounting the group. */
export function rosterOpenTrigger(requested: number, query: string): string {
  return `${requested}|${query}`;
}

/** Name shown when a roster row has no recorded name. */
export const UNKNOWN_NAME = 'Unknown';

/** One resolved roster row. `absent` means the identity has no live entity in
 * the current snapshot (or only ever appeared in chat/stats). */
export interface RosterRow {
  steamId: string;
  name: string;
  entity: string | null;
  absent: boolean;
  clanId: string | null;
  kind: RosterKind;
}

/** A genuine SteamID64 is a 17-digit decimal beginning with 7656119. Rust
 * server-side NPC ids (scientists, etc.) are small integers and are not Steam
 * IDs, so the format alone separates the roster without replay re-generation. */
const STEAM_ID64 = /^7656119\d{10}$/;
export function isSteamId(id: string): boolean { return STEAM_ID64.test(id); }

/** Identity roster role:
 * - npc: the id is not a Steam ID (an in-game NPC such as a Scientist);
 * - other: a Steam ID observed only in chat/stats, never spawning an entity;
 * - player: a Steam ID that spawned at least one entity in the scene. */
export function identityKind(steamId: string, observations: readonly PlayerObservation[]): RosterKind {
  if (!isSteamId(steamId)) return 'npc';
  return observations.some(observation => observation.entity != null) ? 'player' : 'other';
}

/** Newest known name at or before `tMs` (observations are time-ordered). */
export function latestName(observations: readonly PlayerObservation[], tMs: number): string | null {
  let name: string | null = null;
  for (const observation of observations) { if (observation.tMs > tMs) break; if (observation.name !== null) name = observation.name; }
  return name;
}

/** Live player rows keyed by steam id, and the number of building blocks. An
 * entity whose steam id is still pending has no key until the id arrives. */
export function summarizeEntities(snapshot: Snapshot): { active: Map<string, EntityState>; buildingCount: number } {
  const active = new Map<string, EntityState>();
  let buildingCount = 0;
  for (const row of snapshot.entities) {
    const { building, player } = row.components;
    if (building) buildingCount++;
    if (player?.steamId) active.set(player.steamId, row);
  }
  return { active, buildingCount };
}

/** Rows found by `entityById`. Only the few entities on screen are looked up, and
 * a snapshot arrives several times per second, so it does not index every row. The
 * cache is weak, so a closed replay is not kept alive by it. */
const entityIndex = new WeakMap<Snapshot, Map<string, EntityState | null>>();

export function entityById(snapshot: Snapshot | null, entityId: string): EntityState | null {
  if (snapshot === null) return null;
  let byId = entityIndex.get(snapshot);
  if (!byId) entityIndex.set(snapshot, byId = new Map());
  let row = byId.get(entityId);
  if (row === undefined) byId.set(entityId, row = snapshot.entities.find(candidate => candidate.entity === entityId) ?? null);
  return row;
}

/** Resolve the roster for one snapshot: catalog identities first, then any live
 * player entity that is not in the catalog. A catalog identity binds to its live
 * entity when the entity's player component carries the same Steam ID; the live
 * entity is the authoritative owner, so a lagging observation never hides it. */
export function rosterRows(
  players: PlayerCatalog | null | undefined,
  kinds: ReadonlyMap<string, RosterKind>,
  snapshot: Snapshot | null,
  active: ReadonlyMap<string, EntityState>,
): RosterRow[] {
  if (!snapshot) return [];
  const rows: RosterRow[] = [];
  const known = new Set<string>();
  for (const player of players?.players ?? []) {
    const row = active.get(player.steamId);
    const name = row?.components.player?.name ?? latestName(player.observations, snapshot.tMs) ?? UNKNOWN_NAME;
    // A live entity is authoritative: its Steam ID format decides the kind.
    const kind = row
      ? (isSteamId(player.steamId) ? 'player' : 'npc')
      : kinds.get(player.steamId) ?? identityKind(player.steamId, player.observations);
    rows.push({
      steamId: player.steamId,
      name,
      entity: row?.entity ?? null,
      absent: !row,
      clanId: row?.components.affiliation?.clanId ?? null,
      kind,
    });
    known.add(player.steamId);
  }
  for (const row of active.values()) {
    const p = row.components.player;
    if (!p || p.steamId === null) continue;
    if (!known.has(p.steamId)) {
      rows.push({
        steamId: p.steamId,
        name: p.name ?? UNKNOWN_NAME,
        entity: row.entity,
        absent: false,
        clanId: row.components.affiliation?.clanId ?? null,
        kind: isSteamId(p.steamId) ? 'player' : 'npc',
      });
    }
  }
  return rows;
}

/** Row for a selected steam id, or null. */
export function selectedRoster(rows: readonly RosterRow[], steamId: string | null): RosterRow | null {
  if (!steamId) return null;
  return rows.find(row => row.steamId === steamId) ?? null;
}

/** Roster status line: alive/wounded for live players, absent markers for
 * identities without a live entity, nothing for NPCs. */
export function playerStatus(row: RosterRow, active: ReadonlyMap<string, EntityState>): { text: string; cls: string } | null {
  if (row.kind === 'npc') return null;
  if (row.kind === 'other') return { text: '—', cls: 'absent' };
  if (row.absent) return { text: 'absent', cls: 'absent' };
  const entity = active.get(row.steamId);
  const c = entity?.components;
  const health = c?.combat?.health ?? c?.metabolism?.health ?? null;
  if (health === null) return null;
  const maxHealth = c?.combat?.maxHealth ?? null;
  const wounded = maxHealth !== null && maxHealth > 0 ? health < maxHealth * 0.5 : health < 50;
  return wounded ? { text: 'wounded', cls: 'wounded' } : { text: 'alive', cls: 'alive' };
}

/** Roster row with precomputed status primitives, stable within one build. */
export interface RosterRowView extends RosterRow {
  statusText: string | null;
  statusCls: string | null;
}

/** Built roster: ordered clan keys plus the non-clan groups. */
export interface RosterGroups {
  keys: string[];
  clans: Map<string, RosterRowView[]>;
  npcs: RosterRowView[];
  others: RosterRowView[];
}

/** Sort by display name, then Steam ID for a stable order. */
function byName(a: RosterRow, b: RosterRow): number {
  return a.name.toLowerCase().localeCompare(b.name.toLowerCase()) || a.steamId.localeCompare(b.steamId);
}

function matchesQuery(query: string): (row: RosterRow) => boolean {
  return row => !query || row.name.toLowerCase().includes(query) || row.steamId.includes(query);
}

function clanRanks<T extends RosterRow>(rows: readonly T[]): { clans: Map<string, T[]>; npcs: T[]; others: T[] } {
  const clans = new Map<string, T[]>();
  const npcs: T[] = [];
  const others: T[] = [];
  for (const row of rows) {
    if (row.kind === 'npc') { npcs.push(row); continue; }
    if (row.kind === 'other') { others.push(row); continue; }
    const key = realClanId(row.clanId) ?? NO_CLAN_KEY;
    let list = clans.get(key);
    if (!list) { list = []; clans.set(key, list); }
    list.push(row);
  }
  return { clans, npcs, others };
}

/** Filter, group, and sort the roster once per change. */
export function buildRoster(
  players: PlayerCatalog | null | undefined,
  kinds: ReadonlyMap<string, RosterKind>,
  snapshot: Snapshot | null,
  active: ReadonlyMap<string, EntityState>,
  query: string,
): RosterGroups {
  const all = rosterRows(players, kinds, snapshot, active)
    .filter(matchesQuery(query))
    .map(row => {
      const status = playerStatus(row, active);
      return { ...row, statusText: status?.text ?? null, statusCls: status?.cls ?? null };
    });
  const { clans, npcs, others } = clanRanks(all);
  const clanRank = (key: string): number => {
    const parsed = Number.parseInt(key, 10);
    return Number.isNaN(parsed) ? Number.MAX_SAFE_INTEGER : parsed;
  };
  const keys = [...clans.keys()].sort((a, b) => clanRank(a) - clanRank(b));
  const sortedClans = new Map<string, RosterRowView[]>();
  for (const key of keys) {
    const list = clans.get(key);
    if (list) sortedClans.set(key, [...list].sort(byName));
  }
  return { keys, clans: sortedClans, npcs: [...npcs].sort(byName), others: [...others].sort(byName) };
}

// ---------------- inspector description helpers ----------------

/** Resolve the held-item line: the item UID maps onto a player inventory item. */
export function heldItemDescription(held: string | null, inventory: Components['inventory'] | undefined): string {
  if (held === null) return 'none or unknown';
  if (inventory) {
    for (const name of HELD_SEARCH_ORDER) {
      const box = inventory[name];
      if (!box) continue;
      const item = box.items.find(candidate => candidate.uid === held);
      if (item) {
        const display = item.displayName ?? null;
        const short = item.shortname ?? null;
        const id = item.itemId ?? 'unknown';
        if (display && short) return `${display} (${short})`;
        if (display) return `${display} (${id})`;
        if (short) return `${short} (${id})`;
        return `${id}`;
      }
    }
  }
  return held;
}

/** Mounting summary: absent, not mounted, or the resolved mounted entity. */
export function equipmentDescription(equipment: Components['equipment'] | undefined, mountedName: string | null): string {
  if (!equipment) return 'absent';
  const mounted = equipment.mountedEntity ?? null;
  if (!mounted) return 'not mounted';
  return mountedName ? `mounted entity ${mountedName} (${mounted})` : `mounted entity ${mounted}`;
}

/** Health readout for the demo recorder: two decimal places and an optional max. */
export function healthText(health: number | null, maxHealth: number | null): string {
  if (health === null) return 'unknown';
  const value = health.toFixed(2);
  return maxHealth !== null && maxHealth > 0 ? `${value} / ${maxHealth.toFixed(2)}` : value;
}
