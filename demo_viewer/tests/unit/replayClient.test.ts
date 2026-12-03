import assert from 'node:assert/strict';
import { test, type TestContext } from 'node:test';
import { ReplayClient, type ReplayClientEvent } from '../../src/replay/replayClient.ts';
import type { Manifest, PlayerCatalog, Snapshot, WorkerReply, WorkerRequest } from '../../src/replay/types.ts';

class FakeWorker {
  static instances: FakeWorker[] = [];
  readonly url: string | URL;
  readonly options: unknown;
  onmessage: ((event: { data: WorkerReply }) => void) | null = null;
  onerror: ((event: { message: string }) => void) | null = null;
  posted: WorkerRequest[] = [];
  terminated = false;
  constructor(url: string | URL, options?: unknown) {
    this.url = url;
    this.options = options ?? {};
    FakeWorker.instances.push(this);
  }
  postMessage(request: WorkerRequest): void { this.posted.push(request); }
  terminate(): void { this.terminated = true; }
  emit(reply: WorkerReply): void { this.onmessage?.({ data: reply }); }
  fail(message: string): void { this.onerror?.({ message }); }
  request(type: WorkerRequest['type']): WorkerRequest | undefined {
    return this.posted.find(request => request.type === type);
  }
}

const blob = new Blob(['replay']);
const manifestStub: Manifest = {
  format: 'rustreplay', version: 1,
  producer: { version: '', schemaRevision: '', prefabCatalogRevision: null, itemCatalogRevision: null },
  inputBytes: 0, durationMs: 0,
  timing: { method: 'recorded-packet-ms', addedDelayMs: 0, gameDelay: 'unverified' },
  coordinates: { space: 'unity-native', units: 'metres', axes: 'x-right-y-up-z-forward', handedness: 'left', rotationRepresentation: 'native-xyz', rotationUnits: 'unverified', rotationOrder: 'unverified' },
  demo: { version: 3, recorderId: null, recordedAtRaw: null, recordedAtIso: null },
  map: { name: null, sizeMetres: null, seed: null, checksum: null },
  events: [], checkpoints: [],
  aux: { players: { path: 'aux/players.json', bytes: 1, records: 0 }, chat: [], stats: [], activity: [] },
  terrain: null, decor: [], requiredAssets: [],
  coverage: { packets: [], unknownPrefabIds: [], unsupportedFields: [], gaps: [], warnings: [] },
};
const playerStub: PlayerCatalog = { players: [] };
const snapshotStub: Snapshot = { tMs: 0, afterSeq: 0, entities: [], chat: [], endpoints: [], activity: [] };
const readyReply = (generation: number): WorkerReply => ({ type: 'ready', generation, manifest: manifestStub, terrain: null, snapshot: snapshotStub, players: playerStub });

const ORIGINAL_WORKER = (globalThis as { Worker?: unknown }).Worker;
function installWorker(t: TestContext): void {
  FakeWorker.instances = [];
  (globalThis as { Worker: unknown }).Worker = FakeWorker as unknown as typeof Worker;
  t.after(() => { (globalThis as { Worker?: unknown }).Worker = ORIGINAL_WORKER; });
}

// Each close() arms a 500 ms fallback that terminates the worker when no
// `closed` reply arrives.
test('close fallbacks belong to their own worker', t => {
  installWorker(t);
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const client = new ReplayClient();
  const events: ReplayClientEvent[] = [];
  client.subscribe(event => events.push(event));

  client.open(blob);
  const a = FakeWorker.instances[0];
  client.open(blob);
  const b = FakeWorker.instances[1];
  assert.equal(FakeWorker.instances.length, 2);
  assert.equal((a.request('close') as { type: 'close' } | undefined)?.type, 'close', 'reopen must begin by closing the old worker');

  client.close();
  assert.equal((b.request('close') as { type: 'close' } | undefined)?.type, 'close');

  a.emit({ type: 'closed' });
  assert.equal(a.terminated, true, 'A must terminate on its own closed reply');
  assert.equal(b.terminated, false, "B's fallback must survive A's late reply");
  assert.deepEqual(events, [], 'a graceful close must not publish subscriber events');

  t.mock.timers.tick(499);
  assert.equal(b.terminated, false);
  t.mock.timers.tick(1);
  assert.equal(b.terminated, true, 'B must be terminated by its own 500 ms fallback');
  assert.deepEqual(events, [], 'fallback termination must not publish subscriber events');

  client.open(blob);
  const c = FakeWorker.instances[2];
  client.close();
  c.emit({ type: 'closed' });
  assert.equal(c.terminated, true);
  t.mock.timers.tick(2_000);
  assert.equal(c.terminated, true, 'terminate must be idempotent');
  assert.deepEqual(events, []);
});

test('stale generations and superseded workers are dropped', t => {
  installWorker(t);
  const client = new ReplayClient();
  const events: ReplayClientEvent[] = [];
  client.subscribe(event => events.push(event));

  client.open(blob);
  const a = FakeWorker.instances[0];
  const openA = a.request('open') as { type: 'open'; generation: number };
  client.open(blob);
  const b = FakeWorker.instances[1];
  const openB = b.request('open') as { type: 'open'; generation: number };
  assert.equal(openB.generation > openA.generation, true, 'a reopen must mint a fresh generation');

  b.emit({ type: 'error', generation: openA.generation, message: 'stale error' });
  assert.deepEqual(events, [], 'stale-generation error must be dropped');
  b.emit(readyReply(openA.generation));
  assert.deepEqual(events, [], 'stale-generation ready must be dropped');

  b.emit({ type: 'error', generation: openB.generation, message: 'live error' });
  assert.deepEqual(events, [{ type: 'error', message: 'live error' }]);
  a.emit({ type: 'closed' });
  assert.equal(a.terminated, true);
  assert.deepEqual(events, [{ type: 'error', message: 'live error' }], 'superseded worker replies must be dropped');
});

test('only the latest seek snapshot is delivered', t => {
  installWorker(t);
  const client = new ReplayClient();
  const events: ReplayClientEvent[] = [];
  client.subscribe(event => events.push(event));

  client.open(blob);
  const a = FakeWorker.instances[0];

  client.seek(100);
  client.seek(200);
  const first = a.posted[1] as { type: 'seek'; tMs: number; generation: number };
  const second = a.posted[2] as { type: 'seek'; tMs: number; generation: number };
  assert.equal(first.tMs, 100);
  assert.equal(second.tMs, 200);
  assert.equal(second.generation > first.generation, true);

  a.emit({ type: 'snapshot', generation: first.generation, snapshot: snapshotStub });
  assert.deepEqual(events, [], 'the superseded seek snapshot must be dropped');
  a.emit({ type: 'snapshot', generation: second.generation, snapshot: { ...snapshotStub, tMs: 200 } });
  assert.deepEqual(events, [{ type: 'snapshot', snapshot: { ...snapshotStub, tMs: 200 } }], 'only the latest seek snapshot is delivered');
});

test('worker replies map to client events and carry optional timing', t => {
  installWorker(t);
  const client = new ReplayClient();
  const events: ReplayClientEvent[] = [];
  client.subscribe(event => events.push(event));
  client.open(blob);
  const a = FakeWorker.instances[0];
  const open = a.request('open') as { type: 'open'; generation: number };

  a.emit(readyReply(open.generation));
  assert.deepEqual(events.map(event => event.type), ['ready']);

  const timing = { engine: { reduceMs: 1, chatMs: 2, endpointsMs: 3, checkpointMs: 4, activityMs: 6 }, archive: { coldDecodes: 1, decodeMs: 5 } };
  a.emit({ type: 'snapshot', generation: open.generation, snapshot: { ...snapshotStub, tMs: 10 }, timing });
  a.emit({ type: 'advance', generation: open.generation, delta: { tMs: 20, afterSeq: 4, changed: [], removed: [], chat: [], endpoints: [], activity: [] } });
  a.emit({ type: 'error', generation: open.generation, message: 'bad' });
  assert.deepEqual(events.slice(1), [
    { type: 'snapshot', snapshot: { ...snapshotStub, tMs: 10 }, timing },
    { type: 'advance', delta: { tMs: 20, afterSeq: 4, changed: [], removed: [], chat: [], endpoints: [], activity: [] } },
    { type: 'error', message: 'bad' },
  ]);
});

test('timing toggles are control messages and advance carries its cursor', t => {
  installWorker(t);
  const client = new ReplayClient();
  client.open(blob);
  const a = FakeWorker.instances[0];
  assert.equal(a.posted.some(request => request.type === 'timing'), false, 'timing is off by default');

  client.setTimingEnabled(true);
  const timings = a.posted.filter(request => request.type === 'timing');
  assert.deepEqual(timings, [{ type: 'timing', enabled: true }], 'timing carries no request generation');

  client.open(blob);
  const b = FakeWorker.instances[1];
  assert.deepEqual(b.posted.filter(request => request.type === 'timing'), [{ type: 'timing', enabled: true }], 'the timing flag persists across reopen');

  client.advance(500, 42, 10);
  const advance = b.posted.at(-1) as { type: 'advance'; tMs: number; afterSeq: number; speed?: number };
  assert.equal(advance.type, 'advance');
  assert.equal(advance.tMs, 500);
  assert.equal(advance.afterSeq, 42);
  assert.equal(advance.speed, 10);
  client.advance(600, 42);
  const plain = b.posted.at(-1) as { speed?: number; afterSeq: number };
  assert.equal(plain.speed, undefined);
  assert.equal(plain.afterSeq, 42);
});

test('cancelPending sends a cancel control message and advances the gate', t => {
  installWorker(t);
  const client = new ReplayClient();
  client.open(blob);
  const a = FakeWorker.instances[0];
  const open = a.request('open') as { type: 'open'; generation: number };

  client.cancelPending();
  assert.deepEqual(a.posted.at(-1), { type: 'cancel' });
  const afterCancel = client.gate.generation;
  assert.equal(client.gate.accept(open.generation), false, 'the open reply is now stale');
  a.emit({ type: 'snapshot', generation: open.generation, snapshot: snapshotStub });

  client.seek(100);
  assert.equal(client.gate.generation, afterCancel + 1);
});

test('unsubscribed listeners stop receiving and a stray close reply is ignored', t => {
  installWorker(t);
  const client = new ReplayClient();
  const seen: string[] = [];
  const first = client.subscribe(() => seen.push('first'));
  client.subscribe(() => seen.push('second'));
  first();

  client.open(blob);
  const a = FakeWorker.instances[0];
  const open = a.request('open') as { type: 'open'; generation: number };
  a.emit(readyReply(open.generation));
  assert.deepEqual(seen, ['second'], 'the unsubscribed listener must not receive events');

  // A close reply that arrives while the worker is current carries no
  // generation: close() handles it on its own listener, so this one is ignored.
  const events: ReplayClientEvent[] = [];
  client.subscribe(event => events.push(event));
  a.emit({ type: 'closed' });
  assert.deepEqual(events, []);
  assert.equal(a.terminated, false);
  client.seek(100);
  assert.equal(a.posted.some(request => request.type === 'seek'), true, 'the worker stays usable');
});

test('a worker construction failure publishes an error instead of throwing', t => {
  FakeWorker.instances = [];
  (globalThis as { Worker: unknown }).Worker = class {
    constructor() { throw new Error('worker blocked by policy'); }
  } as unknown as typeof Worker;
  t.after(() => { (globalThis as { Worker?: unknown }).Worker = ORIGINAL_WORKER; });

  const client = new ReplayClient();
  const events: ReplayClientEvent[] = [];
  client.subscribe(event => events.push(event));
  assert.doesNotThrow(() => client.open(blob));
  assert.deepEqual(events, [{ type: 'error', message: 'worker blocked by policy' }]);
});
