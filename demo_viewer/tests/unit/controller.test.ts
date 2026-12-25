import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  ViewerController,
  type SceneControls,
  type SceneSurface,
  type ViewSurface,
} from '../../src/state/controller.ts';
import { PlaybackState, type Phase } from '../../src/state/playback.ts';
import { timeLabel, type DownloadHost } from '../../src/utils.ts';
import type { ReplayClientEvent } from '../../src/replay/replayClient.ts';
import type { AdvanceDelta, DecorPlacement, EntityState, Manifest, PlayerCatalog, Snapshot, Vec3, WorkerReply, WorkerRequest } from '../../src/replay/types.ts';
import type { EntityVisual, SceneWarning } from '../../src/scene/worldObjects.ts';

// ------------------------------ helpers ------------------------------

const tick = (): Promise<void> => new Promise(resolve => setImmediate(resolve));

const row = (entity: string, prefabId: number, overrides: Partial<EntityState['components']> = {}): EntityState => ({
  entity,
  components: {
    network: { prefabId, group: 0 },
    transform: {
      position: [1, 2, 3], rotation: [0, 0, 0], space: 'world',
      positionSource: 'base-entity', rotationSource: 'base-entity', segment: 0, discontinuity: false,
    },
    ...overrides,
  },
});

const snapshot = (tMs: number, entities: EntityState[] = [], afterSeq = 0): Snapshot =>
  ({ tMs, afterSeq, entities, chat: [], endpoints: [], activity: [] });

const delta = (tMs: number, changed: EntityState[] = [], removed: string[] = [], afterSeq = 0): AdvanceDelta =>
  ({ tMs, afterSeq, changed, removed, chat: [], endpoints: [], activity: [] });

const manifest: Manifest = {
  format: 'rustreplay', version: 1,
  producer: { version: '', schemaRevision: '', prefabCatalogRevision: null, itemCatalogRevision: null },
  inputBytes: 0, durationMs: 1000,
  timing: { method: 'recorded-packet-ms', addedDelayMs: 0, gameDelay: 'unverified' },
  coordinates: {
    space: 'unity-native', units: 'metres', axes: 'x-right-y-up-z-forward', handedness: 'left',
    rotationRepresentation: 'native-xyz', rotationUnits: 'unverified', rotationOrder: 'unverified',
  },
  demo: { version: 3, recorderId: null, recordedAtRaw: null, recordedAtIso: null },
  map: { name: null, sizeMetres: null, seed: null, checksum: null },
  events: [], checkpoints: [],
  aux: { players: { path: 'players', bytes: 0, records: 0 }, chat: [], stats: [], activity: [] },
  terrain: null, decor: [], requiredAssets: [],
  coverage: { packets: [], unknownPrefabIds: [], unsupportedFields: [], gaps: [], warnings: [] },
};

class FakeDownload implements DownloadHost {
  downloads: Array<{ name: string; data: Blob }> = [];
  revokes = 0;
  download(name: string, data: Blob): void { this.downloads.push({ name, data }); }
  revoke(): void { this.revokes++; }
}

class FakeClient {
  gate: { readonly generation: number } = { generation: 0 };
  /** Kept after unsubscribe, so a late reply still reaches the session guard. */
  private readonly handlers: Array<(event: ReplayClientEvent) => void> = [];
  opens = 0;
  seeks: number[] = [];
  advances: Array<{ tMs: number; afterSeq: number; speed?: number }> = [];
  cancels = 0;
  closes = 0;
  timings: boolean[] = [];
  subscribe(listener: (event: ReplayClientEvent) => void): () => void {
    this.handlers.push(listener);
    return () => { /* the fake keeps the handler on purpose */ };
  }
  setTimingEnabled(enabled: boolean): void { this.timings.push(enabled); }
  open(): void {
    this.opens++;
    this.bump();
  }
  seek(tMs: number): void {
    this.seeks.push(tMs);
    this.bump();
  }
  advance(tMs: number, afterSeq: number, speed?: number): void {
    this.advances.push(speed === undefined ? { tMs, afterSeq } : { tMs, afterSeq, speed });
    this.bump();
  }
  cancelPending(): void {
    this.cancels++;
    this.bump();
  }
  close(): void { this.closes++; }
  private bump(): void { this.gate = { generation: this.gate.generation + 1 }; }
  /** Deliver a reply even after close or unsubscribe, to test the session guard. */
  emit(event: ReplayClientEvent): void { for (const handler of this.handlers) handler(event); }
}

class FakeClientFactory {
  clients: FakeClient[] = [];
  create(): FakeClient {
    const client = new FakeClient();
    this.clients.push(client);
    return client;
  }
}

class FakeExportWorker {
  terminated = 0;
  postMessage(_request: WorkerRequest): void {}
  onMessage(_handler: (reply: WorkerReply) => void): void {}
  onError(_handler: (message: string) => void): void {}
  terminate(): void { this.terminated++; }
}

class FakeControls implements SceneControls {
  speed = 25;
  fov = 60;
  position: [number, number, number] = [0, 0, 0];
  camera: unknown = {};
  positions: Array<[number, number, number]> = [];
  orbitTargets: Array<[number, number, number] | null> = [];
  setPosition(position: [number, number, number]): void {
    this.position = position;
    this.positions.push(position);
  }
  setOrbitTarget(target: [number, number, number] | null): void { this.orbitTargets.push(target); }
  jumped: Array<[number, number, number]> = [];
  frameTarget(target: [number, number, number]): void { this.jumped.push(target); }
}

class FakeScene implements SceneSurface {
  controls = new FakeControls();
  entities: readonly EntityVisual[] = [];
  warnings: readonly SceneWarning[] = [];
  setSnapshots: Snapshot[] = [];
  deltas: AdvanceDelta[] = [];
  selection: string | null = null;
  terrainCalls = 0;
  visuals: Map<string, { position: Vec3 | null }> = new Map();
  async setTerrain(): Promise<void> { this.terrainCalls++; }
  expectTerrain(): void { this.terrainExpected++; }
  terrainExpected = 0;
  decorCalls: Array<readonly DecorPlacement[] | null> = [];
  setDecor(placements: readonly DecorPlacement[] | null): void { this.decorCalls.push(placements); }
  prepareModels(): void {}
  addEarlyBases(): void {}
  reset(): void {}
  update(): void {}
  dispose(): void {}
  setSnapshot(value: Snapshot): void { this.setSnapshots.push(value); }
  applyDelta(value: AdvanceDelta): void { this.deltas.push(value); }
  movePoses(): void {}
  setSelection(entity: string | null): void { this.selection = entity; }
  getEntityVisual(entity: string): EntityVisual | undefined {
    const visual = this.visuals.get(entity);
    if (!visual) return undefined;
    return {
      entity, name: '', category: 'player', prefabId: null, position: visual.position,
      clanId: null, selected: false, proxy: false, rendered: false,
      rawModel: null, renderKey: '', referenceProxy: false, placement: 'verified',
    };
  }
}

class FakeView implements ViewSurface {
  phases: Array<{ phase: Phase; reason: string }> = [];
  playIcons: boolean[] = [];
  shows: Snapshot[] = [];
  showDurations: number[] = [];
  fps: number[] = [];
  camPos: Array<[number, number, number]> = [];
  warningSets: string[][] = [];
  manifests: Manifest[] = [];
  players: PlayerCatalog[] = [];
  resetCount = 0;
  selected: string | null = null;
  speedShown: number[] = [];
  setPhase(phase: Phase, reason = ''): void { this.phases.push({ phase, reason }); }
  setPlayIcon(playing: boolean): void { this.playIcons.push(playing); }
  setLogStatus(_message: string): void {}
  setActivityExportBusy(_busy: boolean): void {}
  reset(): void { this.resetCount++; }
  setSpeed(value: number): void { this.speedShown.push(value); }
  show(snap: Snapshot, duration: number): void {
    this.shows.push(snap);
    this.showDurations.push(duration);
  }
  showFps(fps: number): void { this.fps.push(fps); }
  showCamera(position: [number, number, number]): void { this.camPos.push(position); }
  setWarnings(messages: readonly string[]): void { this.warningSets.push([...messages]); }
  setManifest(value: Manifest): void { this.manifests.push(value); }
  setPlayers(value: PlayerCatalog): void { this.players.push(value); }
  selectedEntity(): string | null { return this.selected; }
  timeMode(): 'seconds' { return 'seconds'; }
}

interface Env {
  time: number;
  state: PlaybackState;
  view: FakeView;
  scene: FakeScene;
  clientFactory: FakeClientFactory;
  download: FakeDownload;
  exportWorkers: FakeExportWorker[];
  controller: ViewerController;
  deferred: Array<() => void>;
}

function makeEnv(opts: { benchmark?: boolean; benchmarkSpeed?: number; benchmarkAutoplay?: boolean } = {}): Env {
  const env: Env = {
    time: 0,
    state: new PlaybackState(() => env.time),
    view: new FakeView(),
    scene: new FakeScene(),
    clientFactory: new FakeClientFactory(),
    download: new FakeDownload(),
    exportWorkers: [],
    deferred: [],
    controller: undefined as unknown as ViewerController,
  };
  env.controller = new ViewerController({
    state: env.state,
    view: env.view,
    scene: env.scene,
    clientFactory: () => env.clientFactory.create(),
    exportWorkerFactory: () => {
      const worker = new FakeExportWorker();
      env.exportWorkers.push(worker);
      return worker;
    },
    download: env.download,
    defer: (cb) => { env.deferred.push(cb); },
    benchmark: opts.benchmark,
    benchmarkSpeed: opts.benchmarkSpeed,
    benchmarkAutoplay: opts.benchmarkAutoplay,
  });
  return env;
}

/** Open a file, deliver the ready reply, and flush the first present. */
async function openAndReady(env: Env, file = 'demo.rustreplay'): Promise<FakeClient> {
  env.time = 0;
  env.controller.openFile(new File(['x'], file));
  const client = env.clientFactory.clients[0];
  client.emit({
    type: 'ready', manifest, terrain: null,
    snapshot: snapshot(0, [row('1:0', 1)]),
    players: { players: [] },
  });
  await tick();
  env.controller.frame(1);
  return client;
}

// ------------------------------ tests ------------------------------

test('playback state: transition collapsing and rate-scaled clock math', () => {
  const time = { now: 0 };
  const state = new PlaybackState(() => time.now);
  assert.equal(state.phase, 'open');
  assert.equal(state.transition('playing'), true);
  assert.equal(state.phase, 'playing');
  // Re-entering 'playing' while already playing is collapsed unless a reason is given.
  assert.equal(state.transition('playing'), false);
  assert.equal(state.phase, 'playing');
  // A reason re-emits the transition even when already playing.
  assert.equal(state.transition('playing', 'reason'), true);
  assert.equal(state.phase, 'playing');
  state.pauseReason = 'paused because';
  assert.equal(state.displayReason('paused', ''), 'paused because');
  assert.equal(state.displayReason('seeking', 'Seeking…'), 'Seeking…');
  assert.equal(state.displayReason('ready', ''), '');

  state.duration = 1000;
  state.speed = 2;
  state.anchorReplay = 0;
  state.anchorReal = 10;
  time.now = 110;
  assert.equal(state.clockPosition(110), 200);
  assert.equal(state.clockTarget(110), 200);
  assert.equal(state.clockTarget(2000), 1000); // clamped to duration
  time.now = 200;
  state.anchorClock(500);
  assert.equal(state.anchorReplay, 500);
  assert.equal(state.anchorReal, 200);
  assert.equal(state.clampTarget(1500), 1000);
  assert.equal(state.clampTarget(-5), 0);
  assert.equal(state.clampTarget(505.6), 506);
  assert.equal(timeLabel(501_000), '8:21');
});

test('openFile drives loading → ready and applies the frozen snapshot', async () => {
  const env = makeEnv();
  const client = await openAndReady(env, 'match.rustreplay');

  assert.equal(client.timings[0], false); // timing posted disabled on open
  assert.equal(env.state.phase, 'ready');
  assert.equal(env.view.phases.some(p => p.phase === 'loading'), true);
  assert.equal(env.view.shows.length, 1);
  assert.equal(env.view.shows[0].entities.length, 1);
  assert.equal(env.view.shows[0].tMs, 0);
  assert.equal(env.scene.setSnapshots.length, 1);
  assert.equal(env.scene.terrainCalls, 1);
  assert.equal(env.view.manifests.length, 1);
  assert.equal(env.view.players.length, 1);
});

test('a live demo that is still loading its map tells the scene', async () => {
  for (const [terrain, session, expected] of [[{}, 'a', 1], [null, 'a', 0], [{}, undefined, 0]] as const) {
    const env = makeEnv();
    env.controller.openFile(new File(['x'], 'demo.dem'));
    env.clientFactory.clients[0].emit({
      type: 'ready', manifest: { ...manifest, terrain } as Manifest, terrain: null, snapshot: snapshot(0, [row('1:0', 1)]),
      players: { players: [] }, ...(session === undefined ? {} : { session }),
    });
    await tick();
    assert.equal(env.scene.terrainExpected, expected);
  }
});

test('an in-flight advance completes after pause and lands both cursors', async () => {
  const env = makeEnv();
  const client = await openAndReady(env);

  env.time = 1000;
  env.controller.resume();
  assert.equal(env.state.playing, true);

  env.controller.frame(1010); // clock reads 10 > 0 → advance requested
  assert.equal(env.state.pending, true);
  assert.equal(env.state.pendingKind, 'advance');
  assert.equal(client.advances.length, 1);
  assert.deepEqual(client.advances[0], { tMs: 10, afterSeq: 0, speed: 1 });

  // Pause while the advance is in flight: the request is deliberately NOT canceled.
  env.controller.pause('pausing');
  assert.equal(env.state.playing, false);
  assert.equal(env.state.pending, true);
  assert.equal(client.cancels, 0);
  assert.equal(env.state.phase, 'paused');

  // The pre-pause advance reply lands and is applied as the final cursor.
  const moved = row('1:0', 1, { transform: { position: [9, 2, 3], rotation: [0, 0, 0], space: 'world', positionSource: 'base-entity', rotationSource: 'base-entity', segment: 0, discontinuity: false } });
  client.emit({ type: 'advance', delta: delta(10, [moved]) });
  await tick();
  assert.equal(env.state.pending, false);
  assert.equal(env.state.pendingKind, null);
  assert.equal(env.state.phase, 'paused');

  // The completed-while-paused advance forces a present past the 250 ms throttle.
  env.controller.frame(1011);
  assert.equal(env.scene.deltas.length, 1);
  assert.deepEqual(env.scene.deltas[0].changed[0].components.transform!.position, [9, 2, 3]);
  assert.equal(env.scene.deltas[0].tMs, 10);
  assert.equal(env.view.shows.length, 2);
  assert.equal(env.view.shows[1].tMs, 10);
});

test('a pause cancels an in-flight seek', async () => {
  const env = makeEnv();
  const client = await openAndReady(env);

  // Seeking while playing leaves the seek in flight; pausing then cancels it
  // (only a pending 'advance' is intentionally left to complete).
  env.controller.resume();
  env.controller.seek(500);
  assert.equal(env.state.pending, true);
  assert.equal(env.state.pendingKind, 'seek');
  assert.equal(client.seeks.length, 1);

  env.controller.pause();
  assert.equal(env.state.pending, false);
  assert.equal(client.cancels, 1);
  assert.equal(env.state.phase, 'paused');
});

test('replies from a superseded file are dropped', async () => {
  const env = makeEnv();
  const clientA = await openAndReady(env);

  env.controller.openFile(new File(['x'], 'b.rustreplay'));
  const clientB = env.clientFactory.clients[1];
  assert.ok(clientB);
  assert.equal(env.state.phase, 'loading');
  assert.equal(env.state.pending, true); // the fresh 'open' request is in flight
  assert.equal(clientA.closes, 1); // the old client was closed at the new file

  // A late reply from the old file's client must not leak into the new session.
  const shows = env.view.shows.length, snapshotApplies = env.scene.setSnapshots.length;
  clientA.emit({ type: 'snapshot', snapshot: snapshot(0, [row('9:0', 9)]) });
  await tick();
  assert.equal(env.scene.setSnapshots.length, snapshotApplies);
  assert.equal(env.view.shows.length, shows);
  assert.equal(env.state.phase, 'loading');

  // The fresh client still works.
  clientB.emit({
    type: 'ready', manifest, terrain: null, snapshot: snapshot(0, [row('2:0', 2)]),
    players: { players: [] },
  });
  await tick();
  env.controller.frame(2);
  assert.equal(env.state.phase, 'ready');
  assert.ok(env.view.shows.at(-1)!.entities.some(entry => entry.entity === '2:0'));
});

test('deltas merge into one scene apply and the UI refresh is throttled', async () => {
  const env = makeEnv();
  const client = await openAndReady(env); // lastUI = 1 after the ready flush

  env.time = 100;
  env.controller.resume();
  env.controller.frame(200); // advance requested, no presentation staged yet
  assert.equal(client.advances.length, 1);
  const moved = row('1:0', 1, { transform: { position: [4, 2, 3], rotation: [0, 0, 0], space: 'world', positionSource: 'base-entity', rotationSource: 'base-entity', segment: 0, discontinuity: false } });
  client.emit({ type: 'advance', delta: delta(50, [moved, row('2:0', 2)]) });
  await tick();

  // Frame within the 250 ms UI throttle: the delta reaches the scene and the
  // frozen source, but the user-facing refresh is skipped.
  env.controller.frame(210);
  assert.equal(env.scene.deltas.length, 1);
  assert.equal(env.scene.deltas[0].changed.length, 2);
  assert.equal(env.scene.deltas[0].tMs, 50);
  assert.equal(env.view.shows.length, 1); // throttled: no new show inside 250 ms

  // A forced present bypasses the throttle.
  env.controller.onSelect('1:0');
  env.controller.frame(220);
  assert.equal(env.view.shows.length, 2);
});

test('an advance reaching the duration ends playback', async () => {
  const env = makeEnv();
  const client = await openAndReady(env);

  env.time = 100;
  env.controller.resume();
  env.controller.frame(1100); // clock reads 1000 → advance to the end
  assert.equal(client.advances.length, 1);
  client.emit({ type: 'advance', delta: delta(1000, []) });
  await tick();
  assert.equal(env.state.playing, false);
  assert.equal(env.state.phase, 'ended');
});

test('play at the end restarts from the beginning after the seek reply', async () => {
  const env = makeEnv();
  const client = await openAndReady(env);

  env.time = 100;
  env.controller.resume();
  env.controller.frame(1100); // clock reads 1000 → advance to the end
  client.emit({ type: 'advance', delta: delta(1000, []) });
  await tick();
  assert.equal(env.state.phase, 'ended');
  assert.equal(env.state.playing, false);

  // Press play at the end: the seek to the start is posted, but a frame runs
  // before its reply and must not mark playback ended again.
  env.controller.resume();
  assert.equal(env.state.playing, true);
  assert.equal(env.state.phase, 'seeking');
  assert.equal(env.state.pendingKind, 'seek');
  assert.equal(client.seeks.at(-1), 0);
  env.controller.frame(1200);
  assert.equal(env.state.phase, 'seeking', 'the end check must not run while the restart seek is pending');
  assert.equal(env.state.playing, true);

  client.emit({ type: 'snapshot', snapshot: snapshot(0, [row('1:0', 1)]) });
  await tick();
  assert.equal(env.state.phase, 'playing');
  assert.equal(env.state.playing, true);

  const advances = client.advances.length;
  env.time = 1200;
  env.controller.frame(1300);
  assert.equal(client.advances.length, advances + 1, 'playback advances again from the restarted cursor');
});

test('a stalled advance transitions to buffering and heals on reply', async () => {
  const env = makeEnv();
  const client = await openAndReady(env);

  env.time = 100;
  env.controller.resume();
  env.controller.frame(150); // advance requested at 50 ms
  assert.equal(env.state.pending, true);

  env.time = 1000;
  env.controller.frame(1000); // 850 ms stall → buffering
  assert.equal(env.state.phase, 'buffering');
  assert.equal(env.state.anchorReplay, 0);

  client.emit({ type: 'advance', delta: delta(50, []) });
  await tick();
  assert.equal(env.state.phase, 'playing');
  assert.equal(env.state.anchorReplay, 50);
});

test('speed change preserves the current clock position', async () => {
  const env = makeEnv();
  await openAndReady(env);

  env.time = 100;
  env.controller.resume();
  env.time = 300;
  env.controller.onSpeedChange(4);
  assert.equal(env.state.speed, 4);
  assert.equal(env.state.anchorReplay, 200); // 0 + (300 − 100) × 1, old rate
  assert.equal(env.state.anchorReal, 300);
  assert.equal(env.state.clockPosition(400), 600); // 200 + (400 − 300) × 4
  // An unknown rate is ignored.
  env.controller.onSpeedChange(3);
  assert.equal(env.state.speed, 4);
});

test('a hidden tab during loading keeps the loading phase', async () => {
  const env = makeEnv();
  env.controller.openFile(new File(['x'], 'loading.rustreplay'));
  assert.equal(env.state.phase, 'loading');
  assert.equal(env.state.pending, true);
  env.controller.onVisibility(true);
  assert.equal(env.state.phase, 'loading');
  assert.equal(env.state.pending, true);
});


test('keyboard shortcuts pause/resume and seek', async () => {
  const env = makeEnv();
  const client = await openAndReady(env);

  env.controller.resume();
  let prevented = 0;
  const key = (code: string, extra: { shiftKey?: boolean } = {}) => ({
    code, shiftKey: false, altKey: false, metaKey: false, ctrlKey: false,
    preventDefault: () => { prevented++; },
    ...extra,
  });

  env.controller.handleShortcutKey(key('Space'), false);
  assert.equal(env.state.playing, false);
  assert.equal(env.state.phase, 'paused');
  assert.equal(prevented, 1);

  env.controller.handleShortcutKey(key('Space'), false);
  assert.equal(env.state.playing, true);

  env.controller.pause();
  const seeksBefore = client.seeks.length;
  env.controller.handleShortcutKey(key('ArrowRight', { shiftKey: true }), false);
  assert.equal(client.seeks.length, seeksBefore + 1);
  assert.equal(env.state.phase, 'seeking');
  // 10 s beyond the end clamps to the 1 s duration.
  assert.equal(env.state.lastTarget, 1000);
  assert.equal(client.seeks.at(-1), 1000);
});

test('shortcuts are ignored while editing a field or without a snapshot', async () => {
  const env = makeEnv();
  await openAndReady(env);
  env.controller.resume();
  env.controller.handleShortcutKey({
    code: 'Space', shiftKey: false, altKey: false, metaKey: false, ctrlKey: false,
    preventDefault: () => { throw new Error('must not prevent default while editing'); },
  }, true);
  assert.equal(env.state.playing, true); // editing → nothing happened

  // No snapshot yet → ignored too.
  const fresh = makeEnv();
  fresh.controller.handleShortcutKey({
    code: 'Space', shiftKey: false, altKey: false, metaKey: false, ctrlKey: false,
    preventDefault: () => { throw new Error('must not prevent default without snapshot'); },
  }, false);
  assert.equal(fresh.state.playing, false);
});

test('follow tracks the store selection each frame and holds while it is absent', async () => {
  const env = makeEnv();
  await openAndReady(env);
  const scene = env.scene;
  scene.visuals.set('2:0', { position: [5, 6, 7] });
  scene.visuals.set('1:0', { position: [-1, 2, 3] });

  env.view.selected = '2:0';
  env.controller.onFollowToggle(true);
  assert.equal(env.state.following, true);
  env.controller.frame(1);
  assert.deepEqual(scene.controls.orbitTargets.at(-1), [5, 6.9, 7]);

  // The store selection changes without onSelect (for example a roster update).
  env.view.selected = '1:0';
  env.controller.frame(2);
  assert.deepEqual(scene.controls.orbitTargets.at(-1), [-1, 2.9, 3]);

  // The followed player is absent: the camera target is left untouched.
  env.view.selected = null;
  const calls = scene.controls.orbitTargets.length;
  env.controller.frame(3);
  assert.equal(scene.controls.orbitTargets.length, calls, 'an absent follow target must hold the camera still');

  // A respawn gives the player a new entity key and follow resumes.
  scene.visuals.set('1:1', { position: [9, 0, 0] });
  env.view.selected = '1:1';
  env.controller.frame(4);
  assert.deepEqual(scene.controls.orbitTargets.at(-1), [9, 0.9, 0]);

  // Follow is released explicitly through the follow toggle.
  env.controller.onFollowToggle(false);
  assert.equal(env.state.following, false);
  env.controller.frame(5);
  assert.equal(scene.controls.orbitTargets.at(-1), null);
});

test('visibility hidden pauses an active session', async () => {
  const env = makeEnv();
  await openAndReady(env);
  env.controller.resume();
  env.controller.onVisibility(true);
  assert.equal(env.state.playing, false);
  assert.equal(env.state.phase, 'paused');
  assert.equal(env.state.pauseReason, 'Paused because this tab is hidden.');
});

test('benchmark autoplay defers a resume once ready', async () => {
  const env = makeEnv({ benchmark: true, benchmarkSpeed: 10, benchmarkAutoplay: true });
  const client = await openAndReady(env);
  assert.equal(client.timings[0], true);
  assert.equal(env.state.speed, 10);
  assert.equal(env.deferred.length, 1);
  env.deferred[0]();
  assert.equal(env.state.playing, true);
  assert.equal(env.state.phase, 'playing');
});

test('dispose closes the client and stops exports', async () => {
  const env = makeEnv();
  const client = await openAndReady(env);
  env.controller.log.exportChat();
  const worker = env.exportWorkers[0];
  env.controller.dispose();
  assert.equal(env.state.disposed, true);
  assert.equal(client.closes, 1);
  assert.equal(worker.terminated, 1);
  assert.equal(env.state.playing, false);
});
