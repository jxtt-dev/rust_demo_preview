// React view adapter for the app layer. It holds element references that the
// React tree attaches after mount and writes UI state through the store; it
// creates no DOM and renders no JSX itself.

import type { Manifest, PlayerCatalog, Snapshot, Vec3 } from '../replay/types.ts';
import { DISTANCE_DEFAULTS, ROSTER_FOCUS_NONE, formatVec3, realClanId, setCameraReadoutText } from '../utils.ts';
import { activePlayers, identityKind, rosterRows, selectedRoster, type RosterKind } from './players.ts';
import { clanGroup, getSnapshot, initialUiState, update } from './store.ts';
import type { PlayerLabelToggles, SceneVisual, ViewToggles } from '../viewTypes.ts';
import { exportUnavailable, phaseMessage } from './status.ts';
import { DEFAULT_SPEED, type Phase } from './playback.ts';

export class ReplayUI {
  // Elements attached by the React tree via refs after mount.
  // Playback controls.
  canvas!: HTMLCanvasElement;
  file!: HTMLInputElement;
  play!: HTMLButtonElement;
  speed!: HTMLSelectElement;
  // Camera controls.
  cameraSpeed!: HTMLInputElement;
  cameraSpeedValue!: HTMLInputElement;
  cameraFov!: HTMLInputElement;
  cameraFovValue!: HTMLInputElement;
  // Label distances.
  fullLabelDistance!: HTMLInputElement;
  labelDistance!: HTMLInputElement;
  decorDistance!: HTMLInputElement;
  decorDistanceValue!: HTMLInputElement;
  fullLabelDistanceValue!: HTMLInputElement;
  labelDistanceValue!: HTMLInputElement;

  // Camera readout/editor elements, updated imperatively at frame rate.
  camPanelEl: HTMLDetailsElement | null = null;
  camReadoutEl: HTMLElement | null = null;
  camPos: Vec3 | null = null;
  // Last feed seq published; feeds re-publish only when this changes.
  private lastChatSeq = -1;
  private lastActivitySeq = -1;

  // Callbacks wired by the app layer after construction.
  onOpenFile?: (file: File) => void;
  onSeekTo?: (tMs: number) => void;
  onCameraPosition?: (position: [number, number, number]) => void;
  onFollowToggle?: (enabled: boolean) => void;
  onSelect?: (entity: string | null) => void;
  onExport?: () => void;
  onActivityExport?: () => void;
  onViewChange?: (view: ViewToggles, playerLabels: PlayerLabelToggles) => void;

  private onDispose?: () => void;
  private disposed = false;

  constructor(onDispose?: () => void) {
    update(state => { Object.assign(state, initialUiState()); });
    this.onDispose = onDispose;
  }

  /** Tear down the view. */
  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.onDispose?.();
    update(state => { Object.assign(state, initialUiState()); });
  }

  // ---------------------- wiring ----------------------

  setPrefabName(resolver: (prefabId: number) => string | null): void {
    update(s => { s.prefabName = resolver; });
  }

  setSceneVisuals(getter: () => readonly SceneVisual[] | undefined): void {
    update(s => { s.visuals = getter; });
  }

  // ---------------------- demo info ----------------------

  setManifest(manifest: Manifest, fileName?: string): void {
    let file = fileName || 'unnamed';
    if (!file.endsWith('.rustreplay')) file += '.rustreplay';
    update(s => {
      s.manifest = manifest;
      s.recorderId = manifest.demo.recorderId;
      s.durationMs = manifest.durationMs;
      s.fileName = file;
      s.warnings = [];
      // A new manifest re-evaluates the export availability gate.
      s.exportActivityUnavailable = exportUnavailable(s.phase);
    });
  }

  setPlayers(players: PlayerCatalog): void {
    const kinds = new Map<string, RosterKind>();
    for (const player of players.players) kinds.set(player.steamId, identityKind(player.steamId, player.observations));
    update(s => {
      s.players = players;
      s.kinds = kinds;
    });
  }

  // ---------------------- status lines ----------------------

  setPhase(phase: Phase, reason = ''): void {
    const message = reason || phaseMessage(phase);
    update(s => {
      s.phase = phase;
      s.statusMessage = message;
      s.statusPhase = phase;
      s.exportActivityUnavailable = exportUnavailable(phase) || !s.manifest;
    });
  }

  setLogStatus(message: string): void {
    update(s => {
      s.statusMessage = message;
      s.statusPhase = null;
    });
  }

  setActivityExportBusy(busy: boolean): void {
    update(s => { s.exportActivityBusy = busy; });
  }

  setWarnings(messages: readonly string[]): void {
    const prev = getSnapshot().warnings;
    if (prev.length === messages.length && prev.every((w, i) => w === messages[i])) return;
    update(s => { s.warnings = [...messages]; });
  }

  // ---------------------- playback ----------------------

  show(snapshot: Snapshot, duration: number): void {
    const active = activePlayers(snapshot);
    // Publish feeds only when their content seq changes.
    const chatSeq = snapshot.chat.at(-1)?.seq ?? -1;
    const activitySeq = snapshot.activity.at(-1)?.seq ?? -1;
    let buildingCount = 0;
    for (const row of snapshot.entities) if (row.components.building) buildingCount++;
    update(s => {
      s.snapshot = snapshot;
      s.active = active;
      s.currentMs = snapshot.tMs;
      s.durationMs = duration;
      s.paintMs = null;
      s.entityCount = snapshot.entities.length;
      s.buildingCount = buildingCount;
      s.playerCount = active.size;
      if (chatSeq !== this.lastChatSeq) { s.chat = snapshot.chat; this.lastChatSeq = chatSeq; }
      if (activitySeq !== this.lastActivitySeq) { s.activity = snapshot.activity; this.lastActivitySeq = activitySeq; }
      s.activityTouched = true;
      // Follow mode keeps the chip name current; the state waits while the
      // followed player has no live entity (a despawn or pending respawn).
      if (s.following) {
        const row = selectedRoster(rosterRows(s.players, s.kinds, snapshot, active), s.selectedSteamId);
        if (row) s.followName = row.name;
        s.followWaiting = !row || row.absent;
      } else s.followWaiting = false;
    });
    const current = getSnapshot();
    // Recorder defaults, once per loaded demo.
    if (current.manifest && current.players && current.snapshot && current.rosterFocusFile !== current.fileName) {
      if (current.recorderId) {
        const rows = rosterRows(current.players, current.kinds, current.snapshot, current.active);
        const rec = rows.find(candidate => candidate.steamId === current.recorderId);
        const key = realClanId(rec?.clanId);
        const focus = key ?? ROSTER_FOCUS_NONE;
        const file = current.fileName;
        const entity = rec && !rec.absent ? rec.entity : null;
        update(s => {
          s.rosterFocusClan = focus;
          s.rosterFocusFile = file;
        });
        if (rec && !rec.absent) {
          this.applySelection(current.recorderId, true);
          this.onSelect?.(entity);
        }
      } else {
        const file = current.fileName;
        update(s => { s.rosterFocusFile = file; });
      }
    }
  }

  selectedEntity(): string | null {
    const s = getSnapshot();
    if (!s.snapshot || !s.selectedSteamId) return null;
    return s.active.get(s.selectedSteamId)?.entity ?? null;
  }

  /** Select the player whose live entity owns `entity`. */
  selectEntity(entity: string): void {
    const s = getSnapshot();
    const row = rosterRows(s.players, s.kinds, s.snapshot, s.active).find(candidate => candidate.entity === entity);
    if (!row || row.absent) return;
    this.applySelection(row.steamId, false);
    if (row.kind === 'npc') {
      update(u => { u.openGroup = 'npcs'; u.openGroupTick++; });
    } else if (row.kind === 'other') {
      update(u => { u.openGroup = 'others'; u.openGroupTick++; });
    } else {
      const clan = realClanId(row.clanId);
      if (clan) update(u => { u.openGroup = clanGroup(clan); u.openGroupTick++; });
    }
    this.onSelect?.(entity);
  }

  /** Select a roster row by steam id. */
  selectPlayerBySteamId(steamId: string): void {
    if (!steamId) return;
    const s = getSnapshot();
    const row = rosterRows(s.players, s.kinds, s.snapshot, s.active).find(candidate => candidate.steamId === steamId);
    if (!row || row.absent) return;
    this.applySelection(row.steamId, true);
    this.onSelect?.(row.entity);
  }

  private applySelection(steamId: string, scroll: boolean): void {
    update(s => {
      const changed = s.inspectorSteamId !== steamId;
      s.selectedSteamId = steamId;
      if (changed) {
        s.inspectorSteamId = steamId;
        s.inspectorMainOpen = steamId === s.recorderId;
      }
      if (scroll) s.selectionTick++;
    });
  }

  showFps(fps: number): void {
    update(s => {
      s.fps = Math.round(fps);
      s.frameMs = `(${(1000 / fps).toFixed(1)}ms)`;
    });
  }

  showCamera(position: Vec3): void {
    const panel = this.camPanelEl;
    const readout = this.camReadoutEl;
    if (!panel || !readout || !panel.open) return;
    this.camPos = position;
    setCameraReadoutText(readout, formatVec3(position));
  }

  // ---------------------- follow ----------------------

  setFollowing(next: boolean, name?: string): void {
    update(s => {
      s.following = next;
      s.followWaiting = false;
      if (next) {
        if (name !== undefined) s.followName = name;
      } else {
        s.followName = '';
      }
    });
    this.onFollowToggle?.(next);
  }

  setViewKey(key: keyof ViewToggles, checked: boolean): void {
    update(s => { s.view = { ...s.view, [key]: checked }; });
    const s = getSnapshot();
    this.onViewChange?.(s.view, s.playerLabels);
  }

  setPlayerLabelKey(key: keyof PlayerLabelToggles, checked: boolean): void {
    update(s => { s.playerLabels = { ...s.playerLabels, [key]: checked }; });
    const s = getSnapshot();
    this.onViewChange?.(s.view, s.playerLabels);
  }

  resetViewSettings(): void {
    const base = initialUiState();
    update(s => {
      s.view = base.view;
      s.playerLabels = base.playerLabels;
    });
    const s = getSnapshot();
    this.onViewChange?.(s.view, s.playerLabels);
    this.setDistanceInputs();
    this.fullLabelDistance.dispatchEvent(new Event('input', { bubbles: true }));
    this.decorDistance.dispatchEvent(new Event('input', { bubbles: true }));
  }

  // ---------------------- reset ----------------------

  reset(): void {
    // Per-file data resets; the per-shell flags and the user's preferences
    // (time mode, view toggles, label toggles, search) survive.
    const { phase, prefabName, visuals, infoCollapsed, helpVisible, uiHidden, timeMode, view, playerLabels, playerSearch } = getSnapshot();
    const base = initialUiState();
    update(s => {
      Object.assign(s, base);
      s.phase = phase;
      s.prefabName = prefabName;
      s.visuals = visuals;
      s.infoCollapsed = infoCollapsed;
      s.helpVisible = helpVisible;
      s.uiHidden = uiHidden;
      s.timeMode = timeMode;
      s.view = view;
      s.playerLabels = playerLabels;
      s.playerSearch = playerSearch;
      s.fps = '—';
      s.frameMs = '(—)';
      // Reset immediately renders the empty/muted activity feed.
      s.activityTouched = true;
    });
    const after = getSnapshot();
    this.onViewChange?.(after.view, after.playerLabels);
    // Uncontrolled elements return to defaults (mount invariant: refs set).
    this.speed.value = String(DEFAULT_SPEED);
    this.setDistanceInputs();
    this.camPos = null;
    this.lastChatSeq = -1;
    this.lastActivitySeq = -1;
    // Reset the text inside the React span: replacing the readout's children
    // would delete the span that showCamera writes to.
    setCameraReadoutText(this.camReadoutEl, 'x — · y — · z —');
  }

  // ---------------------- label distance readouts ----------------------

  /** Restore the uncontrolled distance inputs to their defaults. */
  private setDistanceInputs(): void {
    const { full, label, decor } = DISTANCE_DEFAULTS;
    this.fullLabelDistance.value = String(full);
    this.fullLabelDistanceValue.value = String(full);
    this.labelDistance.value = String(label);
    this.labelDistanceValue.value = String(label);
    this.decorDistance.value = String(decor);
    this.decorDistanceValue.value = String(decor);
  }

  refreshLabelDistances(): void {
    this.fullLabelDistanceValue.value = this.fullLabelDistance.value;
    this.labelDistanceValue.value = this.labelDistance.value;
  }

  refreshDecorDistance(): void {
    this.decorDistanceValue.value = this.decorDistance.value;
  }
}
