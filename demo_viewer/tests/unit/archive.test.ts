import assert from 'node:assert/strict';
import { test } from 'node:test';
import { crc32, deflateSync } from 'node:zlib';
import { BoundedBlobReader, boundedSink, ReplayArchive } from '../../src/replay/archive.ts';
import { ReplayEngine } from '../../src/replay/engine.ts';
import { validatePath } from '../../src/replay/checks.ts';
import { validateManifest } from '../../src/replay/manifestValidation.ts';
import { ZIP_METADATA_BYTES } from '../../src/replay/limits.ts';
import { archiveBlob, encode, fixture, jsonl, replaceTimeline } from './conformance.ts';
import type { ActivityEvent, Manifest, PlayerCatalog, ReplayEvent, SpawnEvent } from '../../src/replay/types.ts';

test('corrupt, oversized or inconsistent archive data fails safely', async () => {
  const chunks: Uint8Array[] = [], sink = new AbortController();
  const writer = boundedSink('events/000000.jsonl', 3, 3, chunks, sink.signal).getWriter();
  await writer.write(new Uint8Array([1, 2]));
  await assert.rejects(writer.write(new Uint8Array([3, 4])), /Decoded entry exceeds byte limit/);
  assert.equal(chunks.length, 1);
  assert.equal(chunks[0].length, 2);
  await assert.rejects(boundedSink('events/000000.jsonl', 3, 3, [], sink.signal).getWriter().close(), /Decoded entry byte count mismatch/);
  sink.abort();
  await assert.rejects(boundedSink('events/000000.jsonl', 3, 3, [], sink.signal).getWriter().write(new Uint8Array([1])), { name: 'AbortError' });

  const overrun = await ReplayArchive.open(await archiveBlob(undefined, false, 0, true));
  try { await assert.rejects(new ReplayEngine(overrun).seek(0), /Invalid uncompressed size/); }
  finally { await overrun.close(); }

  const blob = await archiveBlob(), bytes = new Uint8Array(await blob.arrayBuffer());
  const needle = new TextEncoder().encode('Example Ω');
  let found = -1;
  for (let i = 0; i <= bytes.length - needle.length; i++) if (needle.every((value, j) => value === bytes[i + j])) { found = i; break; }
  assert.ok(found >= 0);
  bytes[found] ^= 1;
  const crc = await ReplayArchive.open(new Blob([bytes]));
  try { await assert.rejects(new ReplayEngine(crc).seek(0), /Invalid CRC32/); } finally { await crc.close(); }
  await assert.rejects(ReplayArchive.open(blob.slice(0, blob.size - 5)), /End of central directory not found/);

  const compressed = await ReplayArchive.open(await archiveBlob(undefined, true, 6));
  try {
    const aborted = new AbortController();
    aborted.abort();
    await assert.rejects(new ReplayEngine(compressed).seek(0, aborted.signal), { name: 'AbortError' });
    assert.equal((await new ReplayEngine(compressed).seek(400)).afterSeq, 7);
  } finally { await compressed.close(); }

  const mutations = [
    { name: 'duplicate sequence', change: (events: any[]) => { events[1].seq = 0; }, error: /events\/000000\.jsonl:1: Entry event sequence\/time regression/ },
    { name: 'time regression', change: (events: any[]) => { events[2].tMs = 99; }, error: /events\/000000\.jsonl:2: Entry event sequence\/time regression/ },
    { name: 'patch of a missing lifetime', change: (events: any[]) => { events[1].entity = '9007199254740993:1'; }, error: /Patch requires active lifetime/ },
  ];
  for (const mutation of mutations) {
    const archive = await ReplayArchive.open(await archiveBlob((entries, m) => {
      const events = structuredClone(fixture.events.slice(0, 10));
      mutation.change(events);
      const bytes = jsonl(events);
      entries.set(m.events[0].path, bytes);
      m.events[0].bytes = bytes.length;
    }));
    try {
      await assert.rejects(new ReplayEngine(archive).seek(250), mutation.error, mutation.name);
    } finally { await archive.close(); }
  }

  const badLine = await ReplayArchive.open(await archiveBlob((entries, m) => {
    const index = m.events[0], bytes = entries.get(index.path)!.slice(0, -1);
    entries.set(index.path, bytes);
    index.bytes = bytes.length;
  }));
  try { await assert.rejects(new ReplayEngine(badLine).seek(0), /JSONL line ending\/record mismatch/); } finally { await badLine.close(); }
});

test('archive metadata, paths and entry indexes are validated before decode', async () => {
  const reader = new BoundedBlobReader(new Blob([new Uint8Array(64)]));
  for (const [offset, length] of [[0, ZIP_METADATA_BYTES + 1], [-1, 1], [63, 2], [0.5, 1], [0, NaN]]) {
    await assert.rejects(reader.readUint8Array(offset, length), /ZIP metadata read outside bounds/);
  }
  assert.equal((await reader.readUint8Array(0, 16)).length, 16);

  const bytes = new Uint8Array(await (await archiveBlob()).arrayBuffer());
  const from = new TextEncoder().encode('events/000001.jsonl'), to = new TextEncoder().encode('events/000000.jsonl');
  let count = 0;
  for (let i = 0; i <= bytes.length - from.length; i++) if (from.every((value, j) => value === bytes[i + j])) { bytes.set(to, i); count++; }
  assert.ok(count >= 2);
  await assert.rejects(ReplayArchive.open(new Blob([bytes])), /Duplicate or excess ZIP entries/);

  for (const path of ['../x', '/x', 'a//b', 'a/./b', 'C:/x', 'a%20b', 'a\\b', 'UPPER']) assert.throws(() => validatePath(path), /Unsafe archive path/);
  const edits = [
    { edit: (entries: Map<string, Uint8Array>) => entries.set('extra.json', encode({})), error: /Unlisted or missing ZIP entries/ },
    { edit: (_: Map<string, Uint8Array>, m: Manifest) => { m.events[0].bytes--; }, error: /Missing entry or size mismatch: events\/000000\.jsonl/ },
    { edit: (_: Map<string, Uint8Array>, m: Manifest) => { m.events[0].firstSeq = 1; }, error: /manifest\.json:0: Invalid timeline sequence index/ },
    { edit: (_: Map<string, Uint8Array>, m: Manifest) => { m.checkpoints[1].afterSeq = m.events.at(-1)!.lastSeq + 1; }, error: /manifest\.json:0: Invalid checkpoint cursor\/time/ },
    { edit: (_: Map<string, Uint8Array>, m: Manifest) => { m.version = 2 as 1; }, error: /manifest\.json:0: Invalid value: 2/ },
  ];
  for (const { edit, error } of edits) await assert.rejects(ReplayArchive.open(await archiveBlob(edit)), error);
});

test('embedded terrain uses bounded finite heights and PNG dimensions', async () => {
  const terrainEntries = (entries: Map<string, Uint8Array>, manifest: Manifest): void => {
    const metadata = encode({ version: 1, width: 2, height: 2, origin: [0, 0, 0], stepX: [1, 0, 0], stepZ: [0, 0, 1], heightEncoding: 'float32-le-metres', heightOrder: 'row-z-column-x', surfaceWidth: 1, surfaceHeight: 1, surfaceOrder: 'row-z-column-x' });
    const heights = new Uint8Array(16), view = new DataView(heights.buffer);
    for (let i = 0; i < 4; i++) view.setFloat32(i * 4, i, true);
    const chunk = (type: string, content: Uint8Array): Buffer => {
      const name = Buffer.from(type), length = Buffer.alloc(4), crc = Buffer.alloc(4);
      length.writeUInt32BE(content.length);
      crc.writeUInt32BE(crc32(Buffer.concat([name, content])));
      return Buffer.concat([length, name, content, crc]);
    };
    const header = Buffer.alloc(13);
    header.writeUInt32BE(1);
    header.writeUInt32BE(1, 4);
    header[8] = 8;
    header[9] = 6;
    const surface = Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', header), chunk('IDAT', deflateSync(new Uint8Array([0, 100, 150, 200, 255]))), chunk('IEND', new Uint8Array())]);
    manifest.terrain = { metadata: { path: 'terrain/metadata.json', bytes: metadata.length, records: 1 }, heights: { path: 'terrain/heights.bin', bytes: heights.length, records: 0 }, surface: { path: 'terrain/surface.png', bytes: surface.length, records: 0 } };
    entries.set('terrain/metadata.json', metadata);
    entries.set('terrain/heights.bin', heights);
    entries.set('terrain/surface.png', surface);
  };
  const archive = await ReplayArchive.open(await archiveBlob(terrainEntries));
  try {
    const terrain = await archive.terrain();
    assert.ok(terrain);
    assert.deepEqual([...terrain.heights], [0, 1, 2, 3]);
    assert.equal(terrain.metadata.surfaceWidth, 1);
  } finally { await archive.close(); }
  const deflated = await ReplayArchive.open(await archiveBlob(terrainEntries, false, 6));
  try { await assert.rejects(deflated.terrain(), /terrain\/surface\.png: Terrain surface must be STORED/); }
  finally { await deflated.close(); }
  for (const corrupt of [
    (entries: Map<string, Uint8Array>) => {
      const bytes = entries.get('terrain/heights.bin')!;
      new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).setFloat32(0, NaN, true);
    },
    (entries: Map<string, Uint8Array>) => {
      const bytes = entries.get('terrain/surface.png')!;
      new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).setUint32(16, 4096);
    },
    (entries: Map<string, Uint8Array>, m: Manifest) => {
      const md = { ...JSON.parse(new TextDecoder().decode(entries.get('terrain/metadata.json')!)), surfaceWidth: 8193 };
      const fresh = encode(md);
      entries.set('terrain/metadata.json', fresh);
      m.terrain = { ...m.terrain!, metadata: { ...m.terrain!.metadata, bytes: fresh.length } };
    },
  ]) {
    const invalid = await ReplayArchive.open(await archiveBlob((entries, m) => {
      terrainEntries(entries, m);
      corrupt(entries, m);
    }));
    try { await assert.rejects(invalid.terrain()); } finally { await invalid.close(); }
  }
});

test('absent decoded fields arrive as null; an archive carrying them validates and applies', async () => {
  const absent: SpawnEvent = {
    tMs: 31000, seq: fixture.events.at(-1)!.seq + 1, kind: 'entity.spawn', entity: '4242:0',
    components: {
      network: { prefabId: null, group: null },
      transform: { position: null, rotation: null, space: 'unverified', positionSource: null, rotationSource: null, segment: 0, discontinuity: false },
      parent: { networkId: null, entity: null, bone: null },
      building: { modelId: null, grade: null, beingDemolished: null },
      affiliation: { clanId: null, teamId: null },
      inventory: { main: null, belt: { uid: null, slots: null, items: [{ uid: null, itemId: null, slot: null, amount: null, skinId: null, shortname: null, displayName: null }] }, wear: null },
      metabolism: { health: null, calories: null, hydration: null, heartrate: null, temperature: null, poison: null, radiationLevel: null, wetness: null, dirtyness: null, oxygen: null, bleeding: null, radiationPoisoning: null, comfort: null, pendingHealth: null, changedMask: null },
      modelState: { waterLevel: null, lookDir: null, flags: null, poseType: null, velocity: null, ladderType: null },
      heldItem: { itemUid: null },
      equipment: { mountedId: null, mountedEntity: null, underwear: null, respawnId: null },
      progression: { bagCount: null, shelterCount: null, bbsCount: null },
      misc: { mortarCooldown: null },
      lock: { hasCode: null, hasGuestCode: null, hasAuth: null, hasGuestAuth: null },
      io: { inputs: [{ slot: 0, niceName: null, rawType: null, connectedId: null, connectedEntity: null, connectedToSlot: null, inUse: null, colour: null, thickness: null, origin: null, points: [null, null] }], outputs: [] },
      resource: { stage: null, health: null },
      baseProjectile: { primaryMagazine: null },
      baseVehicle: { mountPoints: [{ index: null, mountableId: null, mountableEntity: null }] },
      horse: { stamina: null, maxStamina: null, gait: null, equipmentSpeedMod: null, breedIndex: null, towEntityId: null, towEntity: null, equipmentContainer: null, storageContainer: null, numStorageSlots: null, playerLeadingId: null, playerLeadingEntity: null, modifiers: [{ type: null, source: null, value: null, timeRemaining: null, duration: null }] },
      ballistaGun: { magazine: null, reloadProgress: null, aimDir: null },
    },
  };
  const archive = await ReplayArchive.open(await archiveBlob((entries, manifest) => replaceTimeline(entries, manifest, [...fixture.events, absent])));
  try {
    const snapshot = await new ReplayEngine(archive).seek(31000);
    const row = snapshot.entities.find(entity => entity.entity === '4242:0')!;
    assert.equal(row.components.transform!.position, null);
    assert.equal(row.components.inventory!.belt!.items[0].itemId, null);
    assert.deepEqual(row.components.io!.inputs[0].points, [null, null]);
    assert.equal(row.components.horse!.modifiers[0].value, null);
    assert.equal(row.components.baseProjectile!.primaryMagazine, null);
  } finally { await archive.close(); }
});

test('activity rows use their own contiguous sequence and may end past the events', async () => {
  const events: ReplayEvent[] = [
    { tMs: 0, seq: 0, kind: 'entity.spawn', entity: '1:0', components: { network: { prefabId: 42, group: 0 }, player: { steamId: '9007199254740995', name: 'Alice' } } },
    { tMs: 100, seq: 1, kind: 'entity.remove', entity: '1:0', rawMode: 0, reason: 'unknown' },
  ];
  const activity: ActivityEvent[] = [
    { tMs: 100, seq: 0, kind: 'died', steamId: '9007199254740995', name: 'Alice', clanId: null },
    { tMs: 100, seq: 1, kind: 'disconnected', steamId: '9007199254740995', name: 'Alice', clanId: null },
    { tMs: 100, seq: 2, kind: 'left', steamId: '9007199254740995', name: 'Alice', clanId: null },
  ];
  const archive = await ReplayArchive.open(await archiveBlob((entries, manifest) => replaceTimeline(entries, manifest, events, undefined, activity)));
  try {
    const snapshot = await new ReplayEngine(archive).seek(100);
    assert.deepEqual(snapshot.activity.map(row => [row.seq, row.kind]), [[0, 'died'], [1, 'disconnected'], [2, 'left']]);
  } finally { await archive.close(); }

  // A gap in the activity sequence is rejected at the decode boundary. The
  // manifest index still declares the contiguous bounds, so the rows are read.
  const gap = activity.map(row => ({ ...row }));
  gap[2].seq = 3;
  const broken = await ReplayArchive.open(await archiveBlob((entries, manifest) => {
    replaceTimeline(entries, manifest, events, undefined, gap);
    manifest.aux.activity[0] = { ...manifest.aux.activity[0], lastSeq: 2, records: 3 };
  }));
  try { await assert.rejects(new ReplayEngine(broken).seek(100), /aux\/activity\/000000\.jsonl:2: Entry activity sequence\/time regression/); }
  finally { await broken.close(); }

  // The activity timeline is contiguous like events: it must start at 0.
  const manifest = structuredClone(fixture.manifest);
  manifest.aux.activity = [{ path: 'aux/activity/000000.jsonl', bytes: 128, records: 1, firstTMs: 0, lastTMs: 0, firstSeq: 1, lastSeq: 1 }];
  assert.throws(() => validateManifest(manifest, 0), /Invalid timeline sequence index/);

  // The end-no-later-than-events rule applies to chat and stats only.
  const pastEvents = structuredClone(manifest);
  pastEvents.aux.activity = [{ path: 'aux/activity/000000.jsonl', bytes: 128, records: 3, firstTMs: 0, lastTMs: 100, firstSeq: 0, lastSeq: 2 }];
  validateManifest(pastEvents, 0);
});

test('an empty JSONL line is rejected, as the format requires', async () => {
  const archive = await ReplayArchive.open(await archiveBlob((entries, m) => {
    const index = m.events[0];
    const rows = entries.get(index.path)!;
    const firstLf = rows.indexOf(10);
    const emptyLine = new Uint8Array(rows.length + 1);
    emptyLine.set(rows.subarray(0, firstLf + 1));
    emptyLine[firstLf + 1] = 10;
    emptyLine.set(rows.subarray(firstLf + 1), firstLf + 2);
    entries.set(index.path, emptyLine);
    index.bytes = emptyLine.length;
  }));
  try {
    await assert.rejects(new ReplayEngine(archive).seek(0), /Invalid JSONL record size\/count/);
  } finally { await archive.close(); }
});

test('the player catalog count and observations match the manifest and the timeline', async () => {
  const players = structuredClone(fixture.players) as PlayerCatalog;
  const mismatch = await ReplayArchive.open(await archiveBlob((entries, manifest) => {
    entries.set(manifest.aux.players.path, encode(players));
    manifest.aux.players.bytes = encode(players).length;
    manifest.aux.players.records = players.players.length + 1;
  }));
  try { await assert.rejects(mismatch.players(), /Player catalog count differs from the manifest/); } finally { await mismatch.close(); }

  const outside = structuredClone(fixture.players) as PlayerCatalog;
  outside.players[0].observations[0].tMs = fixture.manifest.durationMs + 1;
  const late = await ReplayArchive.open(await archiveBlob((entries, manifest) => {
    entries.set(manifest.aux.players.path, encode(outside));
    manifest.aux.players.bytes = encode(outside).length;
  }));
  try { await assert.rejects(late.players(), /Player observation outside timeline/); } finally { await late.close(); }
});
