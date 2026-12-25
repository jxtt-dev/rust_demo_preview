import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { AdvanceDelta, EngineTiming, Snapshot, TerrainData, WorkerReply, WorkerRequest } from '../../src/replay/types.ts';
import type { WorkerArchive, WorkerCore, WorkerEngine } from '../../src/replay/replay.worker.ts';
import { archiveBlob, fixture } from './conformance.ts';

const replies: WorkerReply[] = [];
(globalThis as unknown as { postMessage: (data: WorkerReply) => void }).postMessage = (data: WorkerReply) => replies.push(data);
const workerModule = await import('../../src/replay/replay.worker.ts');
const workerHost = globalThis as unknown as { onmessage: (event: { data: WorkerRequest }) => void };
const send = (request: WorkerRequest): void => workerHost.onmessage({ data: request });

async function waitForIn(list: WorkerReply[], match: (reply: WorkerReply) => boolean): Promise<WorkerReply> {
  for (let attempt = 0; attempt < 20_000; attempt++) {
    const found = list.find(match);
    if (found) return found;
    await new Promise(resolve => setTimeout(resolve, 1));
  }
  throw new Error(`no reply after ${JSON.stringify(list.at(-1))}`);
}

const waitFor = (match: (reply: WorkerReply) => boolean): Promise<WorkerReply> => waitForIn(replies, match);

async function waitUntil(condition: () => boolean): Promise<void> {
  for (let attempt = 0; attempt < 20_000; attempt++) {
    if (condition()) return;
    await new Promise(resolve => setTimeout(resolve, 1));
  }
  throw new Error('condition did not hold');
}

const emptySnapshot = (afterSeq: number): Snapshot => ({ tMs: afterSeq, afterSeq, entities: [], chat: [], endpoints: [], activity: [] });
const emptyDelta = (afterSeq: number): AdvanceDelta => ({ tMs: afterSeq, afterSeq, changed: [], removed: [], chat: [], endpoints: [], activity: [] });
const TIMING: EngineTiming = { reduceMs: 1, chatMs: 2, endpointsMs: 3, checkpointMs: 4, activityMs: 5 };

class StubArchive implements WorkerArchive {
  readonly manifest = fixture.manifest;
  readonly timingStats = { coldDecodes: 7, decodeMs: 9 };
  async close(): Promise<void> {}
  async terrain(): Promise<TerrainData | null> { return null; }
  async players() { return { players: [] }; }
  async events() { return []; }
  async scan() {}
  async activity() { return []; }
}

/** Engine stub: the first seek (open) resolves at once; later seeks are held
 * until the test releases or aborts them. */
class StubEngine implements WorkerEngine {
  afterSeq = 0;
  currentTarget = -1;
  timingEnabled = false;
  holdAdvances = false;
  /** When set, the next seek to this target rejects with the message. */
  errorSeek: { target: number; message: string } | null = null;
  readonly seeks: Array<{ tMs: number; signal: AbortSignal }> = [];
  readonly advances: number[] = [];
  readonly advanceResolvers: Array<(delta: AdvanceDelta) => void> = [];
  canAdvance(target: number): boolean { return this.currentTarget >= 0 && target >= this.currentTarget; }
  enableTiming(on: boolean): void { this.timingEnabled = on; }
  takeTiming(): EngineTiming { return TIMING; }
  seek(target: number, signal = new AbortController().signal): Promise<Snapshot> {
    if (this.errorSeek?.target === target) {
      const { message } = this.errorSeek;
      this.errorSeek = null;
      return Promise.reject(new Error(message));
    }
    if (target === 0 && this.currentTarget < 0) {
      this.currentTarget = 0;
      this.afterSeq = 10;
      return Promise.resolve(emptySnapshot(10));
    }
    this.seeks.push({ tMs: target, signal });
    return new Promise((_resolve, reject) => {
      signal.addEventListener('abort', () => reject(new Error('aborted')), { once: true });
    });
  }
  advance(target: number, signal = new AbortController().signal): Promise<AdvanceDelta> {
    this.advances.push(target);
    if (!this.holdAdvances) {
      this.currentTarget = target;
      this.afterSeq = target;
      return Promise.resolve(emptyDelta(target));
    }
    return new Promise((resolve, reject) => {
      this.advanceResolvers.push(resolve);
      signal.addEventListener('abort', () => reject(new Error('aborted')), { once: true });
    });
  }
}

function makeCore(engine: StubEngine): { core: WorkerCore<StubArchive>; replies: WorkerReply[] } {
  const local: WorkerReply[] = [];
  const core = new workerModule.WorkerCore({
    openArchive: async () => new StubArchive(),
    createEngine: () => engine,
    post: (reply: WorkerReply) => local.push(reply),
  });
  return { core, replies: local };
}

test('the worker replays an advance, falls back to a snapshot, and treats timing as control', async () => {
  send({ type: 'open', file: await archiveBlob(), generation: 1 });
  const ready = await waitFor(reply => reply.type === 'ready') as Extract<WorkerReply, { type: 'ready' }>;
  assert.equal(ready.snapshot.tMs, 0);
  assert.equal(ready.snapshot.afterSeq, 0);
  const looks = replies.findIndex(reply => reply.type === 'looks');
  assert.ok(looks >= 0 && looks < replies.indexOf(ready), 'the page learns what the rows look like before it gets them');

  send({ type: 'advance', tMs: 100, afterSeq: ready.snapshot.afterSeq, generation: 2 });
  const advance = await waitFor(reply => reply.type === 'advance' && 'generation' in reply && reply.generation === 2) as Extract<WorkerReply, { type: 'advance' }>;
  assert.equal(advance.delta.tMs, 100);
  const cursor = advance.delta.afterSeq;
  assert.ok(cursor >= ready.snapshot.afterSeq);
  replies.length = 0;

  // A cursor the worker did not apply (for example after a cancelled seek that
  // already committed) must produce the state of a seek, never a delta from the wrong cursor.
  send({ type: 'advance', tMs: 400, afterSeq: cursor + 100, generation: 3 });
  const fallback = await waitFor(reply => 'generation' in reply && reply.generation === 3);
  assert.equal(fallback.type, 'snapshot');
  assert.equal(fallback.type === 'snapshot' && fallback.delta.tMs, 400);
  replies.length = 0;

  // Timing is an immediate control message: it does not queue and does not abort
  // the request that follows.
  send({ type: 'timing', enabled: true });
  send({ type: 'seek', tMs: 500, generation: 4 });
  const snapshot = await waitFor(reply => reply.type === 'snapshot' && 'generation' in reply && reply.generation === 4) as Extract<WorkerReply, { type: 'snapshot' }>;
  assert.equal(snapshot.delta.tMs, 500);
  assert.ok(snapshot.timing, 'timing mode adds engine and archive timing to the reply');
  send({ type: 'close' });
});

async function openCore(engine: StubEngine): Promise<{ core: WorkerCore<StubArchive>; replies: WorkerReply[] }> {
  const { core, replies } = makeCore(engine);
  core.handle({ type: 'open', file: new Blob(['x']), generation: 1 });
  await waitForIn(replies, reply => reply.type === 'ready');
  return { core, replies };
}

test('timing sent while an advance is in flight applies to that reply', async () => {
  const engine = new StubEngine();
  engine.holdAdvances = true;
  const { core, replies } = await openCore(engine);

  core.handle({ type: 'advance', tMs: 100, afterSeq: engine.afterSeq, generation: 2 });
  assert.deepEqual(engine.advances, [100]);
  assert.equal(replies.some(reply => reply.type === 'advance'), false);

  // The control message acts while the advance is held.
  core.handle({ type: 'timing', enabled: true });
  assert.equal(engine.timingEnabled, true);

  engine.advanceResolvers[0](emptyDelta(100));
  const advance = await waitForIn(replies, reply => reply.type === 'advance' && reply.generation === 2) as Extract<WorkerReply, { type: 'advance' }>;
  assert.equal(advance.delta.tMs, 100);
  assert.deepEqual(advance.timing, { engine: TIMING, archive: { coldDecodes: 7, decodeMs: 9 } });
  core.handle({ type: 'close' });
});

test('a domain error reply carries its generation and message', async () => {
  const engine = new StubEngine();
  const { core, replies } = await openCore(engine);

  engine.errorSeek = { target: 700, message: 'domain failure' };
  core.handle({ type: 'seek', tMs: 700, generation: 9 });
  const error = await waitForIn(replies, reply => reply.type === 'error') as Extract<WorkerReply, { type: 'error' }>;
  assert.equal(error.generation, 9);
  assert.equal(error.message, 'domain failure');
  core.handle({ type: 'close' });
});

test('cancel aborts an in-flight seek and the next advance starts from the client cursor', async () => {
  const engine = new StubEngine();
  const { core, replies } = await openCore(engine);

  core.handle({ type: 'seek', tMs: 500, generation: 2 });
  await waitUntil(() => engine.seeks.length === 1);
  const seek = engine.seeks[0];
  assert.equal(seek.signal.aborted, false);

  core.handle({ type: 'cancel' });
  assert.equal(seek.signal.aborted, true);

  // The client still holds the open cursor, so the advance continues forward
  // instead of falling back to a seek.
  core.handle({ type: 'advance', tMs: 600, afterSeq: engine.afterSeq, generation: 3 });
  const advance = await waitForIn(replies, reply => 'generation' in reply && reply.generation === 3);
  assert.equal(advance.type, 'advance');
  assert.deepEqual(engine.advances, [600]);
  assert.equal(replies.some(reply => 'generation' in reply && reply.generation === 2), false, 'the aborted seek replies nothing');
  core.handle({ type: 'close' });
});

test('a large state goes to the page in parts, right before its reply', async () => {
  const engine = new StubEngine();
  engine.advance = target => Promise.resolve({
    ...emptyDelta(target),
    changed: Array.from({ length: 4500 }, (_, i) => ({ entity: `${i + 1}:0`, components: { network: { prefabId: null, group: null } } })),
  });
  const { core, replies } = await openCore(engine);
  replies.length = 0;
  core.handle({ type: 'advance', tMs: 100, afterSeq: 10, generation: 2 });
  await waitForIn(replies, reply => reply.type === 'advance');
  assert.deepEqual(replies.map(reply => reply.type), ['rows', 'rows', 'advance']);
  const rows = replies.flatMap(reply => reply.type === 'rows' ? reply.rows : reply.type === 'advance' ? reply.delta.changed : []);
  assert.deepEqual(rows.map(row => row.entity), Array.from({ length: 4500 }, (_, i) => `${i + 1}:0`));
});
