import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ReplayArchive } from '../../src/replay/archive.ts';
import { ReplayEngine } from '../../src/replay/engine.ts';
import { LatestRequestGate } from '../../src/replay/replayClient.ts';
import { compatible } from '../../src/replay/pose.ts';
import { applyEvent, emptyState } from '../../src/replay/reducer.ts';
import { sameValue } from '../../src/utils.ts';
import { archiveBlob, applyDelta, fixture, jsonl, replaceTimeline, semantic } from './conformance.ts';
import type { ActivityEvent, AdvanceDelta, EntityState, Manifest, ReplayEvent, SpawnEvent, Transform } from '../../src/replay/types.ts';

for (const zip64 of [false, true]) test(`real zip.js read and checkpoint seeks agree with fixture (ZIP64=${zip64})`, async () => {
  const archive = await ReplayArchive.open(await archiveBlob(undefined, zip64));
  try {
    const engine = new ReplayEngine(archive);
    for (const target of [0, 31000, 400, 500, 1000, 250, 31000, 0, 100, 199, 200, 299, 300, 399, 400, 499, 500, 999, 1000, 29999, 30000, 31000, 0]) {
      const snapshot = await engine.seek(target), fresh = emptyState();
      for (const event of fixture.events) if (event.tMs <= target) applyEvent(fresh, event);
      assert.deepEqual(snapshot.entities, [...fresh.entities.values()], `state at ${target}`);
      assert.equal(snapshot.afterSeq, fresh.afterSeq);
      assert.deepEqual(snapshot.chat.map(event => event.seq), fixture.events.filter(event => event.kind === 'chat.message' && event.tMs <= target).map(event => event.seq));
      if (target === 0) assert.equal(snapshot.endpoints[0]?.toMs, 100);
    }
    await assert.rejects(engine.seek(-1), /Invalid integer: -1/);
    await assert.rejects(engine.seek(0.5), /Invalid integer: 0.5/);
    await assert.rejects(engine.seek(31001), /Invalid integer: 31001/);
  } finally { await archive.close(); }
});

test('checkpoint rows are validated for structure, references and cursors', async () => {
  const referenceRows = (generation: number): EntityState[] => [
    { entity: '1:0', components: { network: { prefabId: null, group: null }, parent: { networkId: '2', entity: `2:${generation}`, bone: null } } },
    { entity: '2:0', components: { network: { prefabId: null, group: null } } },
  ];
  const structural = (entries: Map<string, Uint8Array>, m: Manifest) => {
    const path = m.checkpoints[1].entries[0].path, row = structuredClone(fixture.checkpointRecords[path]);
    delete (row[0].components as any).network;
    const bytes = jsonl(row);
    entries.set(path, bytes);
    m.checkpoints[1].entries[0].bytes = bytes.length;
  };
  const inChunkCursor = (entries: Map<string, Uint8Array>, m: Manifest) => {
    const before = { ...fixture.events[10], tMs: 29999 }, at = { ...fixture.events[10], tMs: 30000, seq: 11 }, after = { ...fixture.events[10], tMs: 30001, seq: 12 }, bytes = jsonl([before, at, after]);
    for (const index of [m.events[1], m.aux.stats[0]]) {
      entries.set(index.path, bytes);
      Object.assign(index, { firstTMs: 29999, lastTMs: 30001, firstSeq: 10, lastSeq: 12, records: 3, bytes: bytes.length });
    }
    m.checkpoints[1].afterSeq = 10;
  };
  const futureCursor = (afterSeq: number, nextTime: number) => (entries: Map<string, Uint8Array>, m: Manifest) => {
    const events = [...fixture.events.slice(0, 10), { ...fixture.events[10], tMs: 30000 }, { ...fixture.events[10], tMs: nextTime, seq: 11 }, { ...fixture.events[10], tMs: 30002, seq: 12 }];
    replaceTimeline(entries, m, events);
    m.checkpoints[1].afterSeq = afterSeq;
  };
  for (const row of [
    { name: 'missing spawn network', edit: structural, error: /checkpoints\/000001\/000000\.jsonl:0: Spawn requires network/ },
    { name: 'future reference', edit: (entries: Map<string, Uint8Array>, m: Manifest) => replaceTimeline(entries, m, fixture.events, referenceRows(1)), error: /future lifetime/ },
    { name: 'cursor before its event', edit: inChunkCursor, error: /Checkpoint cursor/ },
    { name: 'cursor at a duplicate timestamp', edit: futureCursor(10, 30000), error: /Checkpoint cursor/ },
    { name: 'cursor after a future event', edit: futureCursor(11, 30001), error: /Checkpoint cursor/ },
  ]) {
    const archive = await ReplayArchive.open(await archiveBlob(row.edit));
    try { await assert.rejects(new ReplayEngine(archive).seek(31000), row.error, row.name); } finally { await archive.close(); }
  }
  const rows = referenceRows(0);
  const archive = await ReplayArchive.open(await archiveBlob((entries, m) => replaceTimeline(entries, m, fixture.events.filter(event => event.tMs <= 30000), rows)));
  try { assert.deepEqual((await new ReplayEngine(archive).seek(31000)).entities, rows); } finally { await archive.close(); }
});

test('restored checkpoints accept only valid generations and historical lifetimes', async () => {
  for (const variant of [
    { generation: 0, parent: false, error: null },
    { generation: 0, parent: true, error: /unknown or future lifetime/ },
    { generation: 1, parent: false, error: /Invalid spawn lifetime/ },
  ]) {
    const spawn: ReplayEvent = { tMs: 30001, seq: 0, kind: 'entity.spawn', entity: `1:${variant.generation}`, components: { network: { prefabId: null, group: null }, ...(variant.parent ? { parent: { networkId: '88', entity: '88:4', bone: null } } : {}) } };
    const archive = await ReplayArchive.open(await archiveBlob((entries, manifest) => replaceTimeline(entries, manifest, [spawn])));
    try {
      const engine = new ReplayEngine(archive);
      assert.equal((await engine.seek(30000)).afterSeq, -1);
      if (variant.error) await assert.rejects(engine.seek(30001), variant.error);
      else {
        const snapshot = await engine.seek(30001);
        assert.equal(snapshot.afterSeq, 0);
        assert.equal(snapshot.entities[0].entity, '1:0');
      }
    } finally { await archive.close(); }
  }
  for (const generation of [8, 9]) {
    const base = fixture.events.filter(event => event.tMs <= 30000), nextSeq = base.at(-1)!.seq + 1;
    const spawn: SpawnEvent = { tMs: 30010, seq: nextSeq, kind: 'entity.spawn', entity: '99:7', components: { network: { prefabId: null, group: null }, parent: { networkId: '88', entity: '88:4', bone: null } } };
    const events: ReplayEvent[] = [...base, spawn, { tMs: 30020, seq: nextSeq + 1, kind: 'entity.remove', entity: '99:7', rawMode: 0, reason: 'unknown' }, { ...spawn, tMs: 30030, seq: nextSeq + 2, entity: `99:${generation}` }];
    const archive = await ReplayArchive.open(await archiveBlob((entries, m) => replaceTimeline(entries, m, events)));
    try {
      const engine = new ReplayEngine(archive);
      if (generation === 8) assert.ok((await engine.seek(31000)).entities.some(row => row.entity === '99:8'));
      else await assert.rejects(engine.seek(31000), /Invalid spawn lifetime/);
    } finally { await archive.close(); }
  }
});

test('interpolation barriers bound checkpoint lookback and pose endpoints', async () => {
  const base: Transform = { position: [0, 0, 0], rotation: [0, 0, 0], space: 'world', positionSource: 'entity-position', rotationSource: 'entity-position', segment: 1, discontinuity: false };
  assert.equal(compatible(base, { ...base, position: [1, 0, 0] }, 100), true);
  for (const [label, to, gap] of [
    ['teleport flag', { ...base, discontinuity: true }, 100],
    ['space change', { ...base, space: 'unverified' as const }, 100],
    ['segment change', { ...base, segment: 2 }, 100],
    ['source change', { ...base, positionSource: 'player-tick' as const }, 100],
    ['rotation source change', { ...base, rotationSource: 'base-entity' as const }, 100],
    ['zero gap', base, 0],
    ['gap over 1 s', base, 1001],
  ] as const) assert.equal(compatible(base, to, gap), false, label);

  const spawn = structuredClone(fixture.events[0]), movement = structuredClone(fixture.events[1]) as any;
  // An entity that stays in place has no movement, so the last sample is elsewhere.
  const moved = structuredClone(movement);
  moved.set.transform.position = moved.set.transform.position.map((value: number) => value + 0.1);
  for (const clear of [false, true]) for (const newSample of [false, true]) {
    const parent: ReplayEvent = { tMs: 100, seq: 1, kind: 'entity.patch', entity: '9007199254740993:0', set: clear ? {} : { parent: { networkId: null, entity: null, bone: null } }, clear: clear ? ['parent'] : [] };
    const events: ReplayEvent[] = [spawn, parent];
    if (newSample) events.push({ ...structuredClone(movement), tMs: 120, seq: 2 });
    events.push({ ...structuredClone(moved), tMs: 200, seq: newSample ? 3 : 2 });
    const archive = await ReplayArchive.open(await archiveBlob((entries, m) => replaceTimeline(entries, m, events)));
    try {
      const direct = await new ReplayEngine(archive).seek(150), forward = new ReplayEngine(archive);
      await forward.seek(0);
      assert.deepEqual(await forward.seek(150), direct);
      assert.equal(direct.endpoints.length, newSample ? 1 : 0);
      if (newSample) assert.equal(direct.endpoints[0].fromMs, 120);
    } finally { await archive.close(); }
  }

  for (const newSample of [false, true]) {
    const events: ReplayEvent[] = [spawn, { ...movement, tMs: 29800, seq: 1 }, { tMs: 29900, seq: 2, kind: 'entity.patch', entity: '9007199254740993:0', set: {}, clear: ['parent'] }];
    if (newSample) events.push({ ...structuredClone(movement), tMs: 29950, seq: 3 });
    events.push({ ...structuredClone(moved), tMs: 30200, seq: events.length });
    const archive = await ReplayArchive.open(await archiveBlob((entries, m) => replaceTimeline(entries, m, events)));
    try {
      const calls: string[] = [], read = archive.events.bind(archive);
      archive.events = async (index, signal) => {
        calls.push(index.path);
        return read(index, signal);
      };
      const direct = await new ReplayEngine(archive).seek(30100);
      assert.ok(!calls.includes('events/000000.jsonl'), 'old transform history must not be read');
      const forward = new ReplayEngine(archive);
      await forward.seek(29999);
      assert.deepEqual(await forward.seek(30100), direct);
      assert.equal(direct.endpoints.length, newSample ? 1 : 0);
      if (newSample) assert.equal(direct.endpoints[0].fromMs, 29950);
    } finally { await archive.close(); }
  }

  const unknown = structuredClone(fixture.checkpointRecords['checkpoints/000001/000000.jsonl'][0].components.transform!);
  unknown.position = [0, 0, 2];
  unknown.discontinuity = false;
  const patch: ReplayEvent = { tMs: 30050, seq: fixture.events.filter(event => event.tMs <= 30000).at(-1)!.seq + 1, kind: 'entity.patch', entity: '9007199254740993:1', set: { transform: unknown }, clear: [] };
  const archive = await ReplayArchive.open(await archiveBlob((entries, m) => replaceTimeline(entries, m, [...fixture.events.filter(event => event.tMs <= 30000), patch])));
  try {
    const direct = await new ReplayEngine(archive).seek(30025), forward = new ReplayEngine(archive);
    await forward.seek(29999);
    assert.deepEqual(await forward.seek(30025), direct);
    assert.deepEqual(direct.endpoints, []);
  } finally { await archive.close(); }
});

test('incremental advance matches direct seeks across 0 -> late -> early -> end -> 0', async () => {
  const archive = await ReplayArchive.open(await archiveBlob());
  try {
    const engine = new ReplayEngine(archive), opened = await engine.seek(0);
    let local = new Map(opened.entities.map(row => [row.entity, row]));
    async function advance(target: number): Promise<AdvanceDelta> {
      const delta = await engine.advance(target);
      applyDelta(local, delta);
      const direct = await new ReplayEngine(archive).seek(target);
      assert.equal(delta.tMs, target);
      assert.equal(delta.afterSeq, direct.afterSeq);
      assert.ok(sameValue(semantic(target, delta.afterSeq, [...local.values()], delta.chat, delta.endpoints), semantic(target, direct.afterSeq, direct.entities, direct.chat, direct.endpoints)), `incremental state differs at ${target}`);
      return delta;
    }
    const first = await advance(100);
    assert.equal(first.changed.length, 1);
    await advance(400);
    const removal = await advance(500);
    assert.ok(removal.removed.includes('9007199254740993:0'));
    assert.ok(!local.has('9007199254740993:0'));
    await advance(1000);
    await advance(29999);
    await advance(30050);
    const early = await engine.seek(100);
    local = new Map(early.entities.map(row => [row.entity, row]));
    const directEarly = await new ReplayEngine(archive).seek(100);
    assert.ok(sameValue(semantic(100, early.afterSeq, early.entities, early.chat, early.endpoints), semantic(100, directEarly.afterSeq, directEarly.entities, directEarly.chat, directEarly.endpoints)), 'a backward seek must match a direct seek');
    await advance(400);
    await advance(1000);
    const end = await engine.seek(31000);
    local = new Map(end.entities.map(row => [row.entity, row]));
    const directEnd = await new ReplayEngine(archive).seek(31000);
    assert.ok(sameValue(semantic(31000, end.afterSeq, end.entities, end.chat, end.endpoints), semantic(31000, directEnd.afterSeq, directEnd.entities, directEnd.chat, directEnd.endpoints)));
    const zero = await engine.seek(0), directZero = await new ReplayEngine(archive).seek(0);
    assert.ok(sameValue(semantic(0, zero.afterSeq, zero.entities, zero.chat, zero.endpoints), semantic(0, directZero.afterSeq, directZero.entities, directZero.chat, directZero.endpoints)));
  } finally { await archive.close(); }
});

test('bounded advance splits same-timestamp bursts and matches a direct seek', async () => {
  const spawn = structuredClone(fixture.events[0]), patch = structuredClone(fixture.events[1]) as any;
  const events: ReplayEvent[] = [spawn];
  for (let i = 1; i <= 5000; i++) events.push({ ...structuredClone(patch), tMs: 500, seq: i });
  const archive = await ReplayArchive.open(await archiveBlob((entries, m) => replaceTimeline(entries, m, events)));
  try {
    const engine = new ReplayEngine(archive, 1200);
    const opened = await engine.seek(0);
    const local = new Map(opened.entities.map(row => [row.entity, row]));
    const direct = await new ReplayEngine(archive).seek(500);
    let afterSeq = opened.afterSeq, advances = 0;
    while (afterSeq < direct.afterSeq) {
      const delta = await engine.advance(500);
      advances++;
      applyDelta(local, delta);
      assert.ok(delta.afterSeq > afterSeq, 'each advance must make progress');
      afterSeq = delta.afterSeq;
      assert.equal(delta.tMs, 500, 'a same-timestamp batch keeps the recorded time');
    }
    assert.ok(advances > 1, 'a large burst must be split across several advances');
    assert.ok(sameValue(semantic(500, direct.afterSeq, [...local.values()], direct.chat, direct.endpoints), semantic(500, direct.afterSeq, direct.entities, direct.chat, direct.endpoints)), 'split-burst replay must equal a direct seek');
  } finally { await archive.close(); }
});

test('a high-speed checkpoint jump obeys the same advance cap', async () => {
  const transform = (x: number): Transform => ({ position: [x, 0, 0], rotation: [0, 0, 0], space: 'world', positionSource: 'entity-position', rotationSource: 'entity-position', segment: 0, discontinuity: false });
  const events: ReplayEvent[] = [{ tMs: 91000, seq: 0, kind: 'entity.spawn', entity: '1:0', components: { network: { prefabId: 42, group: 0 }, transform: transform(0) } }];
  for (let i = 1; i <= 3000; i++) events.push({ tMs: 91000, seq: i, kind: 'entity.patch', entity: '1:0', set: { transform: transform(i % 10) }, clear: [] });
  const archive = await ReplayArchive.open(await archiveBlob((entries, m) => {
    for (const path of [...entries.keys()]) if (path.startsWith('events/') || path.startsWith('aux/chat/') || path.startsWith('aux/stats/') || path.startsWith('aux/activity/') || path.startsWith('checkpoints/')) entries.delete(path);
    const path = 'events/000000.jsonl', bytes = jsonl(events);
    entries.set(path, bytes);
    m.durationMs = 95000;
    m.events = [{ path, bytes: bytes.length, records: events.length, firstTMs: 91000, lastTMs: 91000, firstSeq: 0, lastSeq: 3000 }];
    m.aux.chat = [];
    m.aux.stats = [];
    m.aux.activity = [];
    m.checkpoints = [0, 1, 2, 3].map(index => ({ tMs: index * 30000, afterSeq: -1, entities: 0, entries: [] }));
  }));
  try {
    const engine = new ReplayEngine(archive, 1000);
    await engine.seek(0);
    const delta = await engine.advance(95000, undefined, 100);
    assert.equal(delta.tMs, 91000, 'a capped jump stops at the last applied event');
    assert.equal(delta.afterSeq, 999);
    assert.equal(engine.afterSeq, 999);
  } finally { await archive.close(); }
});

test('aborted advances roll back staged state and retries match direct seeks', async () => {
  const transform = (position: [number, number, number]): Transform => ({ position, rotation: position, space: 'world', positionSource: 'player-tick', rotationSource: 'base-entity', segment: 0, discontinuity: false });
  const events: ReplayEvent[] = [
    { tMs: 0, seq: 0, kind: 'entity.spawn', entity: '1:0', components: { network: { prefabId: 42, group: 0 }, transform: transform([0, 0, 0]) } },
    { tMs: 100, seq: 1, kind: 'entity.patch', entity: '1:0', set: { transform: transform([0, 0, 2]) }, clear: [] },
    { tMs: 150, seq: 2, kind: 'entity.spawn', entity: '2:0', components: { network: { prefabId: 42, group: 0 }, transform: transform([5, 0, 0]) } },
    { tMs: 200, seq: 3, kind: 'entity.patch', entity: '1:0', set: { combat: { state: 0, health: 50, maxHealth: 100, maxHealthOverride: null } }, clear: [] },
    { tMs: 250, seq: 4, kind: 'entity.remove', entity: '1:0', rawMode: 0, reason: 'unknown' },
    { tMs: 300, seq: 5, kind: 'entity.spawn', entity: '1:1', components: { network: { prefabId: 42, group: 0 }, transform: transform([0, 0, 0]) } },
    { tMs: 350, seq: 6, kind: 'entity.patch', entity: '1:1', set: { transform: transform([0, 0, 2]) }, clear: [] },
    ...Array.from({ length: 2400 }, (_, i) => ({ tMs: 500, seq: 7 + i, kind: 'entity.patch' as const, entity: '1:1', set: { transform: transform([(i % 10) / 10, 0, 0]) }, clear: [] as [] })),
    { tMs: 700, seq: 2407, kind: 'entity.patch', entity: '1:1', set: { transform: transform([9, 0, 0]) }, clear: [] },
    { tMs: 800, seq: 2408, kind: 'entity.remove', entity: '1:1', rawMode: 0, reason: 'unknown' },
    { tMs: 900, seq: 2409, kind: 'entity.spawn', entity: '1:2', components: { network: { prefabId: 42, group: 0 }, transform: transform([1, 1, 1]) } },
  ];
  const archive = await ReplayArchive.open(await archiveBlob((entries, m) => replaceTimeline(entries, m, events)));
  try {
    const engine = new ReplayEngine(archive, 1200);
    const initial = await engine.seek(0), read = archive.events.bind(archive);
    const controller = new AbortController();
    let armed = true;
    archive.events = async (index, signal) => {
      const rows = await read(index, signal);
      if (armed) {
        armed = false;
        controller.abort();
      }
      return rows;
    };
    await assert.rejects(engine.advance(400, controller.signal), { name: 'AbortError' });
    archive.events = read;
    assert.deepEqual(await engine.seek(0), initial, 'the failed advance must not publish staged state');

    const local = new Map(initial.entities.map(row => [row.entity, row]));
    let delta = await engine.advance(400);
    applyDelta(local, delta);
    const direct400 = await new ReplayEngine(archive).seek(400);
    assert.ok(sameValue(semantic(400, delta.afterSeq, [...local.values()], delta.chat, delta.endpoints), semantic(400, direct400.afterSeq, direct400.entities, direct400.chat, direct400.endpoints)));

    const direct500 = await new ReplayEngine(archive).seek(500);
    let advances = 0;
    delta = await engine.advance(500);
    advances++;
    applyDelta(local, delta);
    while (delta.afterSeq < direct500.afterSeq) {
      assert.equal(delta.tMs, 500, 'a same-timestamp batch keeps the recorded time');
      delta = await engine.advance(500);
      advances++;
      applyDelta(local, delta);
    }
    assert.ok(advances > 1, 'the burst must be split across bounded advances');
    assert.ok(sameValue(semantic(500, delta.afterSeq, [...local.values()], delta.chat, delta.endpoints), semantic(500, direct500.afterSeq, direct500.entities, direct500.chat, direct500.endpoints)), 'split-burst replay must equal a direct seek');
    assert.deepEqual(direct500.endpoints.map(p => [p.entity, p.fromMs, p.toMs]), [['1:1', 500, 700]]);

    const at900 = await engine.advance(900);
    applyDelta(local, at900);
    const direct900 = await new ReplayEngine(archive).seek(900);
    assert.ok(sameValue(semantic(900, at900.afterSeq, [...local.values()], at900.chat, at900.endpoints), semantic(900, direct900.afterSeq, direct900.entities, direct900.chat, direct900.endpoints)));
    assert.deepEqual(at900.removed, ['1:1']);
    assert.deepEqual([...local.keys()].sort(), ['1:2', '2:0']);

    const retry = new AbortController();
    let called = false;
    archive.events = async (index, signal) => {
      const rows = await read(index, signal);
      if (!called) {
        called = true;
        retry.abort();
      }
      return rows;
    };
    await assert.rejects(engine.seek(31000, retry.signal), { name: 'AbortError' });
    archive.events = read;
    assert.ok(sameValue(await engine.seek(31000), await new ReplayEngine(archive).seek(31000)));
  } finally { await archive.close(); }
});

test('a semantic error mid-advance rolls back staged state', async () => {
  const transform = (position: [number, number, number]): Transform => ({ position, rotation: position, space: 'world', positionSource: 'player-tick', rotationSource: 'base-entity', segment: 0, discontinuity: false });
  const events: ReplayEvent[] = [
    { tMs: 0, seq: 0, kind: 'entity.spawn', entity: '1:0', components: { network: { prefabId: 42, group: 0 }, transform: transform([0, 0, 0]) } },
    { tMs: 100, seq: 1, kind: 'entity.patch', entity: '1:0', set: { transform: transform([0, 0, 2]), combat: { state: 0, health: 50, maxHealth: 100, maxHealthOverride: null } }, clear: [] },
    { tMs: 150, seq: 2, kind: 'entity.spawn', entity: '2:0', components: { network: { prefabId: 42, group: 0 }, transform: transform([5, 0, 0]) } },
    { tMs: 200, seq: 3, kind: 'entity.spawn', entity: '1:0', components: { network: { prefabId: 42, group: 0 }, transform: transform([9, 0, 0]) } },
  ];
  const archive = await ReplayArchive.open(await archiveBlob((entries, m) => {
    for (const path of [...entries.keys()]) if (path.startsWith('events/') || path.startsWith('aux/chat/') || path.startsWith('aux/stats/') || path.startsWith('aux/activity/') || path.startsWith('checkpoints/')) entries.delete(path);
    const path = 'events/000000.jsonl', bytes = jsonl(events);
    entries.set(path, bytes);
    m.events = [{ path, bytes: bytes.length, records: events.length, firstTMs: 0, lastTMs: 200, firstSeq: 0, lastSeq: 3 }];
    m.aux.chat = [];
    m.aux.stats = [];
    m.aux.activity = [];
    m.checkpoints[1].afterSeq = 3;
    m.checkpoints[1].entities = 0;
    m.checkpoints[1].entries = [];
  }));
  try {
    const engine = new ReplayEngine(archive), initial = await engine.seek(0);
    assert.equal(initial.afterSeq, 0);
    assert.equal(initial.endpoints[0]?.fromMs, 0, 'the initial sample time comes from the spawn at t=0');
    await assert.rejects(engine.advance(300), /Invalid spawn lifetime/);
    assert.deepEqual(await engine.seek(0), initial, 'the failed advance leaked staged state');
    const delta = await engine.advance(150);
    const fresh = await new ReplayEngine(archive).seek(150);
    assert.equal(delta.afterSeq, fresh.afterSeq);
    const local = new Map(delta.changed.map(row => [row.entity, row]));
    assert.deepEqual([...local.keys()].sort(), ['1:0', '2:0']);
    assert.deepEqual(delta.removed, []);
    assert.ok(sameValue(semantic(150, fresh.afterSeq, [...local.values()], delta.chat, delta.endpoints), semantic(150, fresh.afterSeq, fresh.entities, fresh.chat, fresh.endpoints)), 'advance after a semantic-error rollback differs from a direct seek');
  } finally { await archive.close(); }
});

test('activity comes from the aux log and advances deterministically', async () => {
  const player: ReplayEvent[] = [
    { tMs: 0, seq: 0, kind: 'entity.spawn', entity: '9007199254740993:0', components: { network: { prefabId: 42, group: 0 }, player: { steamId: '9007199254740995', name: 'Alice' }, affiliation: { clanId: '9007199254740997', teamId: '9007199254740999' }, combat: { state: 0, health: 100, maxHealth: 100, maxHealthOverride: null } } },
    { tMs: 100, seq: 1, kind: 'entity.patch', entity: '9007199254740993:0', set: { combat: { state: 1, health: 0, maxHealth: 100, maxHealthOverride: null } }, clear: [] },
    { tMs: 200, seq: 2, kind: 'entity.remove', entity: '9007199254740993:0', rawMode: 0, reason: 'unknown' },
    { tMs: 300, seq: 3, kind: 'entity.spawn', entity: '9007199254740993:1', components: { network: { prefabId: 42, group: 0 }, player: { steamId: '9007199254740995', name: 'Alice' }, affiliation: { clanId: '9007199254740997', teamId: '9007199254740999' }, combat: { state: 1, health: 0, maxHealth: 100, maxHealthOverride: null } } },
    { tMs: 400, seq: 4, kind: 'entity.remove', entity: '9007199254740993:1', rawMode: 0, reason: 'unknown' },
    { tMs: 500, seq: 5, kind: 'entity.spawn', entity: '9007199254740993:2', components: { network: { prefabId: 42, group: 0 }, player: { steamId: '9007199254740995', name: 'Alice' }, affiliation: { clanId: '9007199254740997', teamId: '9007199254740999' }, combat: { state: 0, health: 100, maxHealth: 100, maxHealthOverride: null }, flags: { entity: 0, player: 320 } } },
    { tMs: 600, seq: 6, kind: 'entity.patch', entity: '9007199254740993:2', set: { flags: { entity: 0, player: 64 } }, clear: [] },
    { tMs: 700, seq: 7, kind: 'entity.remove', entity: '9007199254740993:2', rawMode: 0, reason: 'unknown' },
    { tMs: 800, seq: 8, kind: 'entity.spawn', entity: '9007199254740993:3', components: { network: { prefabId: 42, group: 0 }, player: { steamId: '9007199254740995', name: 'Alice' }, affiliation: { clanId: '9007199254740997', teamId: '9007199254740999' }, combat: { state: 0, health: 100, maxHealth: 100, maxHealthOverride: null } } },
    { tMs: 900, seq: 9, kind: 'entity.remove', entity: '9007199254740993:3', rawMode: 0, reason: 'unknown' },
  ];
  const activity: ActivityEvent[] = [
    { tMs: 100, seq: 0, kind: 'died', steamId: '9007199254740995', name: 'Alice', clanId: '9007199254740997' },
    { tMs: 400, seq: 1, kind: 'died', steamId: '9007199254740995', name: 'Alice', clanId: '9007199254740997' },
    { tMs: 600, seq: 2, kind: 'disconnected', steamId: '9007199254740995', name: 'Alice', clanId: '9007199254740997' },
    { tMs: 900, seq: 3, kind: 'left', steamId: '9007199254740995', name: 'Alice', clanId: '9007199254740997' },
  ];
  const archive = await ReplayArchive.open(await archiveBlob((entries, m) => replaceTimeline(entries, m, player, undefined, activity)));
  try {
    const engine = new ReplayEngine(archive);
    const snapshot = await engine.seek(1000);
    assert.deepEqual(snapshot.activity.map(event => [event.seq, event.kind, event.name, event.clanId]), [
      [0, 'died', 'Alice', '9007199254740997'],
      [1, 'died', 'Alice', '9007199254740997'],
      [2, 'disconnected', 'Alice', '9007199254740997'],
      [3, 'left', 'Alice', '9007199254740997'],
    ]);
    const early = await engine.seek(150);
    assert.deepEqual(early.activity.map(event => [event.seq, event.kind]), [[0, 'died']]);
    const advanced = await engine.advance(29000);
    assert.deepEqual(advanced.activity.map(event => event.seq), [0, 1, 2, 3]);
    const end = await engine.advance(31000);
    assert.deepEqual(end.activity.map(event => event.seq), [0, 1, 2, 3]);
    const fresh = await new ReplayEngine(archive).seek(1000);
    assert.deepEqual(fresh.activity.map(event => event.seq), [0, 1, 2, 3]);
  } finally { await archive.close(); }
});

test('chat advance keeps an exact bounded trailing window', async () => {
  const events: ReplayEvent[] = Array.from({ length: 130 }, (_, i) => ({ tMs: i * 10, seq: i, kind: 'chat.message', channel: 1, sender: { steamId: '1', name: 'A' }, text: `m${i}` } as ReplayEvent));
  const archive = await ReplayArchive.open(await archiveBlob((entries, manifest) => replaceTimeline(entries, manifest, events)));
  try {
    const engine = new ReplayEngine(archive), direct = await engine.seek(1000);
    assert.equal(direct.chat.length, 100);
    assert.deepEqual(direct.chat.map(event => event.seq), Array.from({ length: 100 }, (_, i) => i + 1));
    const delta = await engine.advance(1290);
    assert.equal(delta.chat.length, 100);
    assert.deepEqual(delta.chat.map(event => event.seq), Array.from({ length: 100 }, (_, i) => i + 30));
    const fresh = await new ReplayEngine(archive).seek(1290);
    assert.deepEqual(delta.chat.map(event => event.seq), fresh.chat.map(event => event.seq));
  } finally { await archive.close(); }
});

test('latest request gate accepts only the newest generation', () => {
  const gate = new LatestRequestGate(), first = gate.begin(), second = gate.begin();
  assert.equal(second > first, true);
  assert.equal(gate.accept(first), false);
  assert.equal(gate.accept(second), true);
  gate.cancel();
  assert.equal(gate.accept(second), false);
  assert.equal(gate.accept(gate.generation), true);
});

test('a checkpoint gives its rows in key order, whatever order the source has', async () => {
  const rows: EntityState[] = ['10:0', '1:0', '2:0'].map(entity => ({ entity, components: { network: { prefabId: 1, group: 0 } } }));
  const archive = await ReplayArchive.open(await archiveBlob((entries, m) => replaceTimeline(entries, m, fixture.events, rows)));
  try {
    const load = archive.checkpoint.bind(archive);
    archive.checkpoint = async (...request) => {
      const change = await load(...request);
      return { ...change, changed: [...change.changed].reverse() };
    };
    const snapshot = await new ReplayEngine(archive).seek(31_000);
    // Rows that spawn after the checkpoint follow.
    assert.deepEqual(snapshot.entities.slice(0, 3).map(row => row.entity), ['10:0', '1:0', '2:0']);
  } finally { await archive.close(); }
});
