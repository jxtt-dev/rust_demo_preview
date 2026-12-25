import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ReplayArchive } from '../../src/replay/archive.ts';
import { ReplayEngine } from '../../src/replay/engine.ts';
import { LiveArchive } from '../../src/replay/liveArchive.ts';
import { isLiveInput } from '../../src/replay/source.ts';
import type { Manifest, PlayerCatalog, ReplayEvent, TerrainData } from '../../src/replay/types.ts';
import { archiveBlob, fixture } from './conformance.ts';
import { LiveServer, packRows, SESSION } from './liveServer.ts';

const demo = { name: 'x.dem', demo: 'x.dem' };
const tick = (): Promise<void> => new Promise(resolve => setTimeout(resolve, 5));

const parts = [fixture.events.slice(0, 4), fixture.events.slice(4, 9), fixture.events.slice(9)];
const checkpointRows = fixture.manifest.checkpoints[1].entries.flatMap(entry => fixture.checkpointRecords[entry.path]);

const entry = (rows: readonly ReplayEvent[]): number[] => [rows[0].tMs, rows.at(-1)!.tMs, rows[0].seq, rows.at(-1)!.seq, rows.length, 100];
const events = (rows: readonly ReplayEvent[]): object => ({ type: 'events', entries: [entry(rows)], chat: rows.filter(row => row.kind === 'chat.message') });
const players = (recorderId: string | null = null): object => ({ type: 'players', players: [], recorderId });
const checkpoint = { type: 'checkpoint', tMs: 30_000, afterSeq: fixture.manifest.checkpoints[1].afterSeq, entities: checkpointRows.length };
const done = { type: 'done', coverage: { ...fixture.manifest.coverage, warnings: ['late'] } };

/** A server that has sent the header, and holds every row of the fixture. */
function server(): LiveServer {
  const live = new LiveServer();
  const manifest = structuredClone(fixture.manifest) as Manifest;
  manifest.terrain = null;
  manifest.coverage.warnings = [];
  live.send({ type: 'open', manifest });
  parts.forEach((rows, i) => live.bodies.set(`events?from=${i}&to=${i}`, packRows(rows)));
  live.bodies.set('checkpoint?base=0&index=1', new Uint8Array([...packRows([]), ...packRows(checkpointRows)]));
  live.bodies.set('checkpoint?base=0&index=0', packRows([]));
  live.bodies.set('checkpoint?base=1&index=0', packRows(checkpointRows.map(row => row.entity)));
  live.bodies.set('checkpoint?base=1&index=1', packRows([]));
  return live;
}

test('a finished live demo gives the snapshots of its archive', async () => {
  const live = server();
  const activity = await ReplayArchive.open(await archiveBlob());
  const activityRows = (await Promise.all(activity.manifest.aux.activity.map(index => activity.activity(index)))).flat();
  live.send(events(parts[0]), players(), events(parts[1]), events(parts[2]), { type: 'activity', rows: activityRows }, checkpoint, players('7'), done);
  const source = await LiveArchive.open(demo, undefined, live.fetch);
  const a = new ReplayEngine(activity), b = new ReplayEngine(source);
  for (const target of [0, 400, 31_000, 100, 30_000, 29_999, 31_000, 0]) assert.deepEqual(await b.seek(target), await a.seek(target), `state at ${target}`);
  await a.seek(0);
  await b.seek(0);
  for (const target of [50, 100, 450, 1000, 30_500, 31_000]) assert.deepEqual(await b.advance(target), await a.advance(target), `delta to ${target}`);
  assert.equal(source.manifest.demo.recorderId, '7');
  assert.deepEqual(source.manifest.coverage.warnings, ['late']);
  assert.equal(live.requests[0], 'POST /api/live?demo=x.dem');
  await source.close();
  await tick();
  assert.equal(live.streamClosed, true, 'closing the archive ends the session');
  await activity.close();
});

test('a seek past the decoded part waits for its rows and its checkpoint', async () => {
  const live = server();
  live.send(events(parts[0]), players());
  const source = await LiveArchive.open(demo, undefined, live.fetch), engine = new ReplayEngine(source);
  let settled = false;
  const seek = engine.seek(31_000).finally(() => { settled = true; });
  live.send(events(parts[1]), events(parts[2]));
  await tick();
  assert.equal(settled, false, 'the rows alone do not finish the wait');
  live.send(checkpoint, players(), done);
  assert.equal((await seek).tMs, 31_000);

  const aborted = new AbortController(), other = server();
  other.send(events(parts[0]), players());
  const waiting = await LiveArchive.open(demo, undefined, other.fetch);
  const pending = new ReplayEngine(waiting).seek(31_000, aborted.signal);
  aborted.abort();
  await assert.rejects(pending, { name: 'AbortError' });
  await waiting.close();
  await source.close();
});

test('a demo that breaks off stays playable up to its last event', async () => {
  const live = server();
  live.send(events(parts[0]), players(), { type: 'error', message: 'packet is cut off' });
  const source = await LiveArchive.open(demo, undefined, live.fetch);
  const snapshot = await new ReplayEngine(source).seek(31_000);
  assert.equal(snapshot.afterSeq, parts[0].at(-1)!.seq);
  assert.match(source.manifest.coverage.warnings.at(-1)!, /incomplete: packet is cut off/);
  await source.close();

  const stopped = server();
  stopped.send(events(parts[0]), players());
  const lost = await LiveArchive.open(demo, undefined, stopped.fetch);
  stopped.hangUp();
  await lost.waitFor(31_000);
  assert.match(lost.manifest.coverage.warnings.at(-1)!, /launcher closed the demo/);
  await lost.close();

  const empty = server();
  empty.send({ type: 'error', message: 'not a demo' });
  await assert.rejects(LiveArchive.open(demo, undefined, empty.fetch), /not a demo/);
});

test('terrain and details arrive after the first frame', async () => {
  const live = server();
  live.send(events(parts[0]), players());
  const source = await LiveArchive.open(demo, undefined, live.fetch);
  assert.equal(await source.terrain(), null);
  assert.notEqual(source.manifest.terrain, null, 'a pending map is not a missing map');
  const terrains: Array<TerrainData | null> = [], details: Array<[Manifest, PlayerCatalog]> = [];
  source.listen({ terrain: data => terrains.push(data), details: (manifest, catalog) => details.push([manifest, catalog]) });
  let settled = false;
  const wait = source.terrainSettled(3000).then(() => { settled = true; });
  await tick();
  assert.equal(settled, false, 'other work leaves the connection to the terrain');
  live.bodies.set('terrain/metadata', JSON.stringify({ width: 2, height: 1 }));
  live.bodies.set('terrain/heights', new Uint8Array(new Float32Array([1.5, -2]).buffer));
  live.bodies.set('terrain/surface', new Uint8Array(6));
  live.send({ type: 'terrain', present: true, decor: [], warnings: ['approximate'] });
  await tick();
  assert.deepEqual([...terrains[0]!.heights], [1.5, -2]);
  await wait;
  assert.deepEqual(details.at(-1)![0].coverage.warnings, ['approximate']);
  live.send(done);
  await tick();
  assert.deepEqual(details.at(-1)![0].coverage.warnings, ['late', 'approximate']);
  await source.close();

  const bare = server();
  bare.send(events(parts[0]), players(), { type: 'terrain', present: false, decor: [], warnings: ['Terrain is absent: no map'] }, done);
  const without = await LiveArchive.open(demo, undefined, bare.fetch);
  await without.terrainSettled(0);
  const seen: Array<TerrainData | null> = [];
  await without.waitFor(31_000);
  without.listen({ terrain: data => seen.push(data), details: () => { /* not part of this case */ } });
  await tick();
  assert.deepEqual(seen, [null]);
  assert.equal(without.manifest.terrain, null);
  await without.close();
});

test('an open failure names the cause', async () => {
  const live = new LiveServer();
  live.openReply = () => Response.json({ error: 'This demo is not in the demo folder' }, { status: 404 });
  await assert.rejects(LiveArchive.open(demo, undefined, live.fetch), /not in the demo folder/);
  // A development server or a plain web server has no live requests.
  live.openReply = () => new Response('<html>', { headers: { 'content-type': 'text/html' }, status: 404 });
  await assert.rejects(LiveArchive.open(demo, undefined, live.fetch), /plays only in the viewer that the launcher starts/);
  await assert.rejects(LiveArchive.open(demo, undefined, () => Promise.reject(new TypeError('down'))), /plays only in the viewer/);
});

test('a second worker joins the open session', async () => {
  const live = server();
  live.send(events(parts[0]), players(), done);
  const source = await LiveArchive.open({ name: 'x.dem', session: SESSION }, undefined, live.fetch);
  assert.equal(live.requests.some(request => request.startsWith('POST')), false);
  await source.close();
});

test('only demos and launcher references need the launcher', () => {
  assert.equal(isLiveInput(new File([], 'A.DEM')), true);
  assert.equal(isLiveInput(demo), true);
  assert.equal(isLiveInput(new File([], 'a.rustreplay')), false);
  assert.equal(isLiveInput(new Blob([])), false);
});
