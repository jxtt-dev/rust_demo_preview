// Testable playback controller: clock/transitions, presentation, selection,
// follow, and log exports (DOM/scene injected). The clock and shortcut rules
// live in playback.ts and shortcuts.ts.
import { formatMs, type TimeMode, type DownloadHost } from '../utils.ts';
import type { ReplayInput } from '../replay/source.ts';
import type { ReplayClientEvent } from '../replay/replayClient.ts';
import type { AdvanceDelta, DecorPlacement, EarlyEntity, EntityLook, Manifest, PlayerCatalog, Snapshot, TerrainData } from '../replay/types.ts';
import type { EntityVisual, SceneWarning } from '../scene/worldObjects.ts';
import { LogExport, type ExportWorker } from '../replay/logExport.ts';
import { DEFAULT_SPEED, PlaybackState, SPEED_PRESETS, type Phase } from './playback.ts';
import { playbackShortcut, type PlaybackKey } from './shortcuts.ts';
import { SnapshotStage } from './snapshotStage.ts';

type BenchmarkEvent = 'stall' | 'advance' | 'seek' | 'ready' | 'ended' | 'frame';

/** UI refresh interval (ms); forced presents bypass it. */
const UI_REFRESH_MS = 250;
/** Warning refresh interval (ms). */
const WARNING_REFRESH_MS = 1000;
/** Advance stall thresholds (ms) and the rate above which the looser one applies. */
const STALL_MS = 120;
const STALL_MS_FAST = 350;
const FAST_SPEED = 15;
/** Frames per benchmark pacing line. */
const FRAME_LOG_BATCH = 30;
/** Delay before benchmark autoplay (ms). */
const AUTOPLAY_DELAY_MS = 100;

/** ReplayClient-shaped transport (fake-substitutable in tests). */
export interface PlaybackClient {
  readonly gate: { readonly generation: number };
  subscribe(listener: (event: ReplayClientEvent) => void): () => void;
  setTimingEnabled(enabled: boolean): void;
  open(file: ReplayInput): void;
  seek(tMs: number): void;
  advance(tMs: number, afterSeq: number, speed?: number): void;
  cancelPending(): void;
  close(): void;
}

export interface SceneControls {
  speed: number;
  fov: number;
  readonly position: [number, number, number];
  readonly camera: unknown;
  setPosition(position: [number, number, number]): void;
  setOrbitTarget(target: [number, number, number] | null): void;
  frameTarget(target: [number, number, number]): void;
}

/** The UI surface the controller drives (mirrors the ReplayUI facade). */
export interface ViewSurface {
  setPhase(phase: Phase, reason?: string): void;
  setPlayIcon(playing: boolean): void;
  setLogStatus(message: string): void;
  setActivityExportBusy(busy: boolean): void;
  reset(): void;
  /** Show a concrete playback rate in the speed selector. */
  setSpeed(value: number): void;
  show(snapshot: Snapshot, duration: number): void;
  showFps(fps: number): void;
  showCamera(position: [number, number, number]): void;
  setWarnings(messages: readonly string[]): void;
  setManifest(manifest: Manifest, fileName?: string): void;
  setPlayers(players: PlayerCatalog): void;
  selectedEntity(): string | null;
  timeMode(): TimeMode;
}

/** The scene surface the controller pushes state to. */
export interface SceneSurface {
  readonly controls: SceneControls;
  readonly entities: readonly EntityVisual[];
  readonly warnings: readonly SceneWarning[];
  setTerrain(data: TerrainData | null): Promise<void>;
  expectTerrain(): void;
  setDecor(placements: readonly DecorPlacement[] | null): void;
  prepareModels(looks: readonly EntityLook[]): void;
  addEarlyBases(rows: readonly EarlyEntity[]): void;
  reset(): void;
  update(dtSeconds: number): void;
  dispose(): void;
  setSnapshot(snapshot: Snapshot): void;
  applyDelta(delta: AdvanceDelta, poseMs?: number): void;
  movePoses(poseMs: number): void;
  setSelection(entity: string | null): void;
  getEntityVisual(entity: string): EntityVisual | undefined;
}

export interface ViewerControllerDeps {
  state: PlaybackState;
  view: ViewSurface;
  scene: SceneSurface;
  clientFactory: () => PlaybackClient;
  exportWorkerFactory: () => ExportWorker;
  download: DownloadHost;
  defer: (callback: () => void, ms: number) => void;
  /** Playback benchmark mode: logs frame pacing and worker timing. */
  benchmark?: boolean;
  /** Playback rate to keep during the benchmark. Validated by the entry point. */
  benchmarkSpeed?: number;
  /** Start playback automatically when the replay is ready. */
  benchmarkAutoplay?: boolean;
}

/** The drawn movements are this far behind the clock (ms), so that the state for a
 * frame is already there. The delay follows the slowest replies: it grows when a
 * state is late, and shrinks slowly when all come in time. */
const MIN_POSE_LAG_MS = 30, MAX_POSE_LAG_MS = 200;
/** Change of the delay per millisecond. The picture runs at most this much slower
 * or faster while the delay changes. */
const LAG_GROWTH = 0.15, LAG_DECAY = 0.01;

function formatWarning(warning: SceneWarning): string {
  return `${warning.code}: ${warning.message}${warning.count && warning.count > 1 ? ` (${warning.count})` : ''}`;
}

export class ViewerController {
  readonly state: PlaybackState;
  readonly log: LogExport;

  private readonly view: ViewSurface;
  private readonly scene: SceneSurface;
  private readonly clientFactory: () => PlaybackClient;
  private readonly defer: (callback: () => void, ms: number) => void;
  private readonly download: DownloadHost;
  private readonly benchmark: boolean;
  private readonly benchmarkAutoplay: boolean;
  private readonly speedAfterReset: number;

  private client: PlaybackClient | undefined;
  private unwatch: (() => void) | undefined;
  /** Client generation at the last request, re-verified around awaits. */
  private gateGeneration = 0;
  private session = 0;
  private fileBlob: ReplayInput | undefined;
  /** Terrain changes run one after another, in the order of their arrival. */
  private terrainReady: Promise<void> = Promise.resolve();
  private readonly stage = new SnapshotStage();
  private poseMs = 0;
  private poseLagMs = MIN_POSE_LAG_MS;
  private poseReal = 0;
  private presentationPending = false;
  private forcePresentation = false;
  /** Entity key last pushed to the scene; the store is the selection source. */
  private sceneSelection: string | null = null;
  private lastUI = -Infinity;
  private lastWarnings = 0;
  private lastFrame = 0;
  private fpsFrames = 0;
  private fpsStart = 0;
  private benchmarkFrames = 0;
  private benchmarkFrameMs = 0;

  constructor(deps: ViewerControllerDeps) {
    this.state = deps.state;
    this.view = deps.view;
    this.scene = deps.scene;
    this.clientFactory = deps.clientFactory;
    this.defer = deps.defer;
    this.download = deps.download;
    this.benchmark = deps.benchmark ?? false;
    this.benchmarkAutoplay = deps.benchmarkAutoplay ?? false;
    const benchmarkSpeed = this.benchmark ? deps.benchmarkSpeed : undefined;
    this.speedAfterReset = benchmarkSpeed ?? DEFAULT_SPEED;
    this.state.speed = this.speedAfterReset;
    this.lastFrame = this.state.time();
    this.fpsStart = this.state.time();
    this.log = new LogExport({
      view: deps.view,
      download: deps.download,
      workerFactory: deps.exportWorkerFactory,
      session: () => this.session,
      file: () => this.fileBlob,
      duration: () => this.state.duration,
    });
    this.setPhase('open');
  }

  private get snapshot(): Omit<Snapshot, 'entities'> | undefined { return this.stage.snapshot; }

  // ---------------------- file lifecycle ----------------------

  openFile(file: ReplayInput): void {
    this.stopClient();
    this.log.invalidate();
    this.scene.reset();
    this.view.reset();
    this.applyResetSpeed();
    this.clearState();
    this.fileBlob = file;
    this.session++;
    const client = this.clientFactory();
    this.client = client;
    client.setTimingEnabled(this.benchmark);
    this.watch(client, this.session);
    this.setPhase('loading');
    this.begin('open', 0);
  }

  fail(message: string): void {
    this.clearState();
    this.log.invalidate();
    this.download.revoke();
    this.view.reset();
    this.applyResetSpeed();
    this.setPhase('error', message);
    this.stopClient();
    this.scene.reset();
  }

  dispose(): void {
    this.state.disposed = true;
    this.state.playing = false;
    this.stopClient();
    this.log.invalidate();
    this.clearState();
    this.scene.dispose();
  }

  /** view.reset() restores the default rate; re-assert the effective rate. */
  private applyResetSpeed(): void {
    this.state.speed = this.speedAfterReset;
    this.view.setSpeed(this.speedAfterReset);
  }

  // ---------------------- playback ----------------------

  togglePlay(): void {
    if (this.state.playing) this.pause();
    else this.resume();
  }

  pause(reason = ''): void {
    if (!this.state.playing && this.state.phase !== 'buffering') {
      // A hidden tab must not replace the loading overlay with "paused".
      if (this.state.phase === 'ready' || this.state.phase === 'paused' || this.state.phase === 'ended') this.setPhase(this.state.phase === 'ended' ? 'ended' : 'paused', reason);
      return;
    }
    this.state.playing = false;
    this.state.pauseReason = reason;
    this.state.anchorReplay = this.snapshot?.tMs ?? 0;
    // A pending 'advance' is not canceled: its reply lands both sides together.
    if (this.state.pending && this.state.pendingKind !== 'advance') {
      this.client?.cancelPending();
      this.state.settle();
    }
    this.setPhase('paused', reason);
    this.present(true);
  }

  resume(): void {
    if (!this.snapshot || this.state.duration === 0) return;
    if (this.state.phase === 'ended' || this.snapshot.tMs >= this.state.duration) {
      this.state.playing = true;
      this.state.pauseReason = '';
      this.state.anchorClock(0);
      this.setPhase('seeking', 'Restarting from the beginning…');
      this.begin('seek', 0);
      return;
    }
    this.state.playing = true;
    this.state.pauseReason = '';
    this.state.anchorClock(this.snapshot.tMs);
    this.setPhase('playing');
  }

  seek(tMs: number): void {
    if (!this.client || !this.snapshot) return;
    const target = this.state.clampTarget(tMs);
    this.setPhase('seeking', `Seeking to ${formatMs(target, this.view.timeMode())}…`);
    this.begin('seek', target);
  }

  /** Change the playback rate, keeping the clock position at the change. */
  onSpeedChange(next: number): void {
    if (!SPEED_PRESETS.includes(next)) return;
    const now = this.state.time();
    if (this.state.playing && this.snapshot && this.state.phase === 'playing') {
      this.state.anchorReplay = Math.min(this.state.duration, Math.max(this.snapshot.tMs, this.state.clockPosition(now)));
    } else this.state.anchorReplay = this.snapshot?.tMs ?? 0;
    this.state.anchorReal = now;
    this.state.speed = next;
  }

  // ---------------------- selection / follow ----------------------

  onSelect(entity: string | null): void {
    this.scene.setSelection(entity);
    this.present(true);
    const p = entity ? this.scene.getEntityVisual(entity)?.position : undefined;
    if (p) this.scene.controls.frameTarget([p[0], p[1], p[2]]);
    // Follow mode tracks the store selection; the frame loop resolves the key.
  }

  onFollowToggle(enabled: boolean): void {
    this.state.following = enabled;
    if (!enabled) this.scene.controls.setOrbitTarget(null);
  }

  // ---------------------- global events ----------------------

  onVisibility(hidden: boolean): void {
    if (hidden && (this.state.playing || this.state.pending)) this.pause('Paused because this tab is hidden.');
  }

  /** Apply playback shortcuts (DOM check lives in the adapter). */
  handleShortcutKey(event: PlaybackKey, editing: boolean): void {
    playbackShortcut(event, {
      hasSnapshot: () => !!this.snapshot,
      cursorMs: () => this.snapshot?.tMs ?? 0,
      durationMs: () => this.state.duration,
      togglePlay: () => this.togglePlay(),
      seek: (tMs) => this.seek(tMs),
    }, editing);
  }

  // ---------------------- frame loop ----------------------

  frame(now: number): void {
    if (this.state.disposed) return;
    this.flushPresentation(now);
    const raw = now - this.lastFrame;
    const dt = Math.max(0, Math.min(raw / 1000, 0.1));
    this.lastFrame = now;
    this.fpsFrames++;
    if (now - this.fpsStart >= 1000) {
      this.view.showFps(this.fpsFrames / ((now - this.fpsStart) / 1000));
      this.fpsFrames = 0;
      this.fpsStart = now;
    }
    if (this.benchmark && this.snapshot) {
      this.benchmarkFrames++;
      this.benchmarkFrameMs += raw;
      if (this.benchmarkFrames >= FRAME_LOG_BATCH) {
        this.logBenchmark('frame', { frames: this.benchmarkFrames, avgMs: Math.round(this.benchmarkFrameMs / this.benchmarkFrames) });
        this.benchmarkFrames = 0;
        this.benchmarkFrameMs = 0;
      }
    }
    if (this.state.playing && this.snapshot) {
      if (this.state.pending) {
        const stallMs = this.state.speed >= FAST_SPEED ? STALL_MS_FAST : STALL_MS;
        if (this.state.phase === 'playing' && now - this.state.requestReal > stallMs) {
          this.state.anchorReplay = this.snapshot.tMs;
          this.state.anchorReal = now;
          this.setPhase('buffering', 'Playback clock paused while data loads.');
          this.logBenchmark('stall', { kind: this.state.pendingKind ?? null, tMs: this.snapshot.tMs, target: this.state.lastTarget });
        }
      } else if (this.state.phase === 'playing' || this.state.phase === 'buffering') {
        const target = this.state.clockTarget(now);
        if (target > this.snapshot.tMs) this.begin('advance', target);
      }
      if (this.snapshot.tMs >= this.state.duration && this.state.playing) this.finishPlayback();
    }
    this.scene.update(dt);
    // Follow mode orbits the store-selected player's resolved world position. A
    // missing player (despawn or pending respawn) holds the camera still.
    if (this.state.following) {
      const followed = this.view.selectedEntity();
      const position = followed ? this.scene.getEntityVisual(followed)?.position : undefined;
      if (position) this.scene.controls.setOrbitTarget([position[0], position[1] + 0.9, position[2]]);
    } else this.scene.controls.setOrbitTarget(null);
    this.view.showCamera(this.scene.controls.position);
  }

  // ---------------------- internal: transport ----------------------

  private watch(client: PlaybackClient, currentSession: number): void {
    this.unwatch = client.subscribe((event) => this.onClientEvent(event, currentSession));
  }

  private stopClient(): void {
    this.unwatch?.();
    this.unwatch = undefined;
    this.client?.close();
    this.client = undefined;
  }

  private onClientEvent(event: ReplayClientEvent, currentSession: number): void {
    if (currentSession !== this.session) return;
    switch (event.type) {
      case 'error': this.fail(event.message); return;
      case 'ready': void this.onReady(event, currentSession); return;
      case 'snapshot':
      case 'advance': this.onPlaybackReply(event); return;
      case 'looks': this.scene.prepareModels(event.looks); return;
      case 'early-bases': this.scene.addEarlyBases(event.rows); return;
      case 'terrain': void this.onLateTerrain(event, currentSession); return;
      case 'details':
        this.view.setManifest(event.manifest, this.fileBlob?.name);
        this.view.setPlayers(event.players);
        return;
    }
  }

  /** Show the terrain of a live demo, which plays without it until then. */
  private async onLateTerrain(event: Extract<ReplayClientEvent, { type: 'terrain' }>, currentSession: number): Promise<void> {
    try {
      await this.applyTerrain(event.terrain, currentSession);
      if (currentSession === this.session) this.scene.setDecor(event.decor);
    } catch (error) {
      if (currentSession === this.session) this.view.setLogStatus(`Terrain could not load: ${String(error)}`);
    }
  }

  private applyTerrain(terrain: TerrainData | null, currentSession: number): Promise<void> {
    const applied = this.terrainReady.then(() => currentSession === this.session ? this.scene.setTerrain(terrain) : undefined);
    this.terrainReady = applied.catch(() => undefined);
    return applied;
  }

  private async onReady(event: Extract<ReplayClientEvent, { type: 'ready' }>, currentSession: number): Promise<void> {
    // A new file or a request started before this open supersedes it; applying
    // it would clobber the newer state.
    if (currentSession !== this.session || this.client?.gate.generation !== this.gateGeneration) return;
    this.state.duration = event.manifest.durationMs;
    this.view.setManifest(event.manifest, this.fileBlob?.name);
    this.view.setPlayers(event.players);
    // A log export reads the open session instead of sending the demo again.
    if (event.session !== undefined && this.fileBlob) this.fileBlob = { name: this.fileBlob.name, session: event.session };
    try {
      await this.applyTerrain(event.terrain, currentSession);
    } catch (error) {
      if (currentSession === this.session) this.fail(`Terrain could not load: ${String(error)}`);
      return;
    }
    if (currentSession !== this.session || this.client?.gate.generation !== this.gateGeneration) return;
    if (event.session !== undefined && event.terrain === null && event.manifest.terrain !== null) this.scene.expectTerrain();
    this.scene.setDecor(event.manifest.decor);
    this.stage.applyFull(event.snapshot);
    this.state.settle();
    this.state.anchorClock(event.snapshot.tMs);
    this.present(true);
    this.setPhase('ready');
    this.logBenchmark('ready', { durationMs: this.state.duration });
    if (this.benchmark && this.benchmarkAutoplay) {
      this.defer(() => {
        if (this.state.phase === 'ready' && !this.state.playing) this.resume();
      }, AUTOPLAY_DELAY_MS);
    }
  }

  private onPlaybackReply(event: Extract<ReplayClientEvent, { type: 'snapshot' | 'advance' }>): void {
    const wasBuffering = this.state.phase === 'buffering', kind = this.state.pendingKind;
    this.state.settle();
    if (event.type === 'snapshot') {
      this.stage.applyFull(event.snapshot);
      this.logBenchmark('seek', { tMs: event.snapshot.tMs, latency: Math.round(this.state.time() - this.state.requestReal), timing: event.timing });
      if (this.state.playing) {
        if (event.snapshot.tMs >= this.state.duration) {
          this.finishPlayback();
        } else {
          this.state.anchorClock(event.snapshot.tMs);
          this.setPhase('playing');
        }
      } else this.setPhase(this.state.phase === 'ended' ? 'ended' : 'paused');
    } else {
      this.stage.applyDelta(event.delta);
      this.logBenchmark('advance', {
        tMs: event.delta.tMs,
        latency: Math.round(this.state.time() - this.state.requestReal),
        changed: event.delta.changed.length,
        removed: event.delta.removed.length,
        timing: event.timing,
      });
      if (event.delta.tMs >= this.state.duration) {
        this.finishPlayback();
      } else if (this.state.playing) {
        if (wasBuffering) {
          this.state.anchorClock(event.delta.tMs);
          this.setPhase('playing');
        } else this.setPhase('playing');
      } else this.setPhase('paused');
    }
    // Force a paused-state present when a pre-pause advance completes after pause.
    this.present(kind !== 'advance' || wasBuffering || !this.state.playing);
  }

  private begin(kind: 'open' | 'seek' | 'advance', tMs: number): void {
    const client = this.client;
    if (!client) return;
    this.state.beginRequest(kind, tMs);
    if (kind === 'open') client.open(this.fileBlob!);
    else if (kind === 'seek') client.seek(tMs);
    else client.advance(tMs, this.snapshot?.afterSeq ?? -1, this.state.speed);
    this.gateGeneration = client.gate.generation;
  }

  // ---------------------- internal: snapshot state ----------------------

  private clearState(): void {
    this.state.clear();
    this.stage.clear();
    this.presentationPending = this.forcePresentation = false;
    this.sceneSelection = null;
    this.lastUI = -Infinity;
    this.fileBlob = undefined;
    this.scene.controls.setOrbitTarget(null);
  }

  private present(force: boolean): void {
    this.presentationPending = true;
    this.forcePresentation ||= force;
  }

  /** Time of the drawn movements. It follows the clock of this frame and not the
   * worker replies, which come at uneven times. */
  private poseTime(now: number, stateMs: number): number {
    const elapsed = Math.max(0, Math.min(now - this.poseReal, MAX_POSE_LAG_MS));
    this.poseReal = now;
    if (!this.state.playing || this.state.phase !== 'playing') return stateMs;
    const clock = this.state.clockPosition(now), late = Math.min((clock - stateMs) / this.state.speed, MAX_POSE_LAG_MS);
    if (late > this.poseLagMs) this.poseLagMs = Math.min(late, this.poseLagMs + elapsed * LAG_GROWTH);
    else this.poseLagMs = Math.max(late, MIN_POSE_LAG_MS, this.poseLagMs - elapsed * LAG_DECAY);
    const behind = clock - this.poseLagMs * this.state.speed;
    return Math.min(stateMs, Math.max(behind, this.poseMs));
  }

  /** Merge every received change before drawing. */
  private flushPresentation(now: number): void {
    if (!this.presentationPending) {
      if (!this.snapshot) return;
      const poseMs = this.poseTime(now, this.snapshot.tMs);
      if (poseMs !== this.poseMs) this.scene.movePoses(poseMs);
      this.poseMs = poseMs;
      return;
    }
    const force = this.forcePresentation;
    this.presentationPending = this.forcePresentation = false;
    const snapshot = this.snapshot;
    if (!snapshot) return;
    const update = this.stage.takeSceneUpdate();
    if (update?.kind === 'full') {
      this.poseMs = snapshot.tMs;
      this.scene.setSnapshot(update.snapshot);
    } else {
      this.poseMs = this.poseTime(now, snapshot.tMs);
      if (update) this.scene.applyDelta(update.delta, this.poseMs);
      else this.scene.movePoses(this.poseMs);
    }
    if (force || now - this.lastUI >= UI_REFRESH_MS) {
      this.view.show(update?.kind === 'full' ? update.snapshot : { ...snapshot, entities: this.stage.entityList() }, this.state.duration);
      this.lastUI = now;
    }
    const selection = this.view.selectedEntity();
    if (selection !== this.sceneSelection) {
      this.sceneSelection = selection;
      this.scene.setSelection(selection);
    }
    if (force || now - this.lastWarnings > WARNING_REFRESH_MS) {
      this.lastWarnings = now;
      this.view.setWarnings(this.scene.warnings.map(formatWarning));
    }
  }

  private setPhase(next: Phase, reason = ''): void {
    if (!this.state.transition(next, reason)) return;
    this.view.setPhase(next, this.state.displayReason(next, reason));
    this.view.setPlayIcon(this.state.playing);
  }

  private finishPlayback(): void {
    // A restart seek is in flight: the cursor is about to leave the end.
    if (this.state.pendingKind === 'seek') return;
    this.state.playing = false;
    this.logBenchmark('ended', { tMs: this.state.duration });
    this.setPhase('ended', 'End of replay.');
  }

  private logBenchmark(event: BenchmarkEvent, data: Record<string, unknown> = {}): void {
    if (!this.benchmark) return;
    console.info(`benchmark ${JSON.stringify({ event, wall: Math.round(this.state.time()), ...data })}`);
  }
}
