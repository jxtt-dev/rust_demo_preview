// Central UI store: the app pushes UI changes via `update()`; components
// subscribe with `useUiState()` (selector-based, see `update`). The React
// context lives in uiContext.ts and the imperative facade in replayUi.ts.

import { useCallback, useSyncExternalStore } from 'react';
import type { ActivityEvent, ChatEvent, EntityState, Manifest, PlayerCatalog, Snapshot } from '../replay/types.ts';
import type { PlayerLabelToggles, SceneVisual, ViewToggles } from '../viewTypes.ts';
import type { TimeMode } from '../utils.ts';
import type { RosterKind } from './players.ts';
import type { Phase } from './playback.ts';

export interface TooltipState {
  cx: number;
  cy: number;
  name: string;
  short: string;
  id: string;
}

/** Roster group a scene-label click asks the roster to open. */
export type OpenGroup = 'npcs' | 'others' | `clan:${string}`;

export function clanGroup(clan: string): OpenGroup {
  return `clan:${clan}`;
}

export interface UiState {
  phase: Phase;
  statusMessage: string;
  /** Phase the status line belongs to; null after an export or other one-off message. */
  statusPhase: Phase | null;
  manifest: Manifest | null;
  fileName: string;
  recorderId: string | null;
  players: PlayerCatalog | null;
  kinds: ReadonlyMap<string, RosterKind>;
  snapshot: Snapshot | null;
  active: ReadonlyMap<string, EntityState>;
  /** Content-stable feed slices: replaced only when rows change (see show). */
  chat: readonly ChatEvent[];
  activity: readonly ActivityEvent[];
  durationMs: number;
  currentMs: number;
  /** Track playhead override written by a committed time edit; the next
   * presented frame replaces it with the authoritative cursor. */
  paintMs: number | null;
  entityCount: number;
  buildingCount: number;
  playerCount: number;
  warnings: readonly string[];
  fps: number | '—';
  frameMs: string;
  activityTouched: boolean;
  selectedSteamId: string | null;
  inspectorSteamId: string | null;
  inspectorMainOpen: boolean;
  selectionTick: number;
  following: boolean;
  followName: string;
  /** Following a player that has no live entity at the moment (a respawn wait). */
  followWaiting: boolean;
  infoCollapsed: boolean;
  helpVisible: boolean;
  uiHidden: boolean;
  editingTime: boolean;
  editingCam: boolean;
  timeMode: TimeMode;
  view: ViewToggles;
  playerLabels: PlayerLabelToggles;
  playerSearch: string;
  exportActivityBusy: boolean;
  exportActivityUnavailable: boolean;
  tip: TooltipState | null;
  /** Mounted-entity short-name resolver (wired from the scene asset catalog). */
  prefabName: (prefabId: number) => string | null;
  /** Live scene visual rows (wired from the scene; renderer-space positions). */
  visuals: () => readonly SceneVisual[] | undefined;
  /** Clan focused on demo load (recorder's clan); null = default behavior.
   * '__none__' collapses all clans (recorder has no clan or is absent). */
  rosterFocusClan: string | null;
  /** fileName the roster focus was applied for ('' = none yet). */
  rosterFocusFile: string;
  /** Player group to force open after a scene-label click; null = none requested. */
  openGroup: OpenGroup | null;
  /** Bumps every time openGroup is requested so the roster remounts open. */
  openGroupTick: number;
}

function viewToggles(): ViewToggles {
  return {
    clan: true,
    labels: false,
    viewLines: true,
    showWiresPipes: false,
    showPlayers: true,
    showBuildings: true,
    showDoors: true,
    showDeployables: true,
    showPrefabs: true,
    earlyBases: true,
    overlayPlayers: false,
    terrainMesh: true,
    terrainWireframe: false,
    terrainTexture: true,
    simplifyFar: true,
    smoothMovement: true,
  };
}

function playerLabelToggles(): PlayerLabelToggles {
  return { showPlayerLabels: true, playerGear: false, playerBelt: false };
}

export function initialUiState(): UiState {
  return {
    phase: 'open',
    statusMessage: '',
    statusPhase: null,
    manifest: null,
    fileName: '',
    recorderId: null,
    players: null,
    kinds: new Map(),
    snapshot: null,
    active: new Map(),
    chat: [],
    activity: [],
    durationMs: 0,
    currentMs: 0,
    paintMs: null,
    entityCount: 0,
    buildingCount: 0,
    playerCount: 0,
    warnings: [],
    fps: '—',
    frameMs: '(—)',
    activityTouched: false,
    selectedSteamId: null,
    inspectorSteamId: null,
    inspectorMainOpen: false,
    selectionTick: 0,
    following: false,
    followName: '',
    followWaiting: false,
    infoCollapsed: false,
    helpVisible: false,
    uiHidden: false,
    editingTime: false,
    editingCam: false,
    timeMode: 'seconds',
    view: viewToggles(),
    playerLabels: playerLabelToggles(),
    playerSearch: '',
    exportActivityBusy: false,
    exportActivityUnavailable: true,
    tip: null,
    prefabName: () => null,
    visuals: () => undefined,
    rosterFocusClan: null,
    rosterFocusFile: '',
    openGroup: null,
    openGroupTick: 0,
  };
}

/** The page's single UI store. This module owns it: it is created here when the
 * module loads, and only `update()` replaces it. Components and the imperative
 * facade read it through `getSnapshot()` or `useUiState()`. */
let state: UiState = initialUiState();
const listeners = new Set<() => void>();

export function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function getSnapshot(): UiState {
  return state;
}

/** Publish a new snapshot only when a top-level field changed. */
export function update(mutate: (draft: UiState) => void): void {
  const before = state;
  const next: UiState = { ...before };
  mutate(next);
  if (shallowEqual(before, next)) return;
  state = next;
  for (const listener of listeners) listener();
}

function shallowEqual(a: UiState, b: UiState): boolean {
  for (const key of Object.keys(b) as (keyof UiState)[]) {
    if (!Object.is(b[key], a[key])) return false;
  }
  return true;
}

/** Selector-based subscription hook. The selector runs on every store change and
 * React compares its result with Object.is, so a selector that builds a new
 * object re-renders on every publish. Return a field or a stored reference. An
 * inline arrow is safe: a new selector identity does not resubscribe and adds no
 * render beyond that equality check. */
export function useUiState<T>(selector: (state: UiState) => T): T {
  const get = useCallback(() => selector(getSnapshot()), [selector]);
  return useSyncExternalStore(subscribe, get, get);
}
