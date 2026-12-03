import assert from 'node:assert/strict';
import { test } from 'node:test';
import { float, parseJson } from '../../src/replay/checks.ts';
import { applyEvent, emptyState } from '../../src/replay/reducer.ts';
import { validateActivity, validateEvent } from '../../src/replay/validation.ts';
import { validateManifest } from '../../src/replay/manifestValidation.ts';
import { MAX_DURATION_MS, MAX_MANIFEST_BYTES, MAX_RECORD_BYTES, MAX_TOTAL_ENTRY_BYTES } from '../../src/replay/limits.ts';
import type { ActivityEvent, ComponentName, Manifest, ReplayEvent, SpawnEvent } from '../../src/replay/types.ts';
import { fixture } from './conformance.ts';

const encode = (value: unknown): Uint8Array => new TextEncoder().encode(JSON.stringify(value));

test('shared conformance values validate and preserve large IDs, clears, ties and lifetimes', () => {
  validateManifest(fixture.manifest, 0);
  for (const event of fixture.events) validateEvent(event, fixture.manifest.durationMs);
  for (const row of fixture.activity ?? []) validateActivity(row, fixture.manifest.durationMs);
  for (const expected of fixture.expected) {
    const state = emptyState();
    for (const event of fixture.events) if (event.tMs <= expected.tMs) applyEvent(state, event);
    assert.equal(state.afterSeq, expected.afterSeq);
    assert.deepEqual([...state.entities.values()], expected.entities);
  }
});

test('conformance fixture exercises a pending identity, partial vectors, and a null mount index', () => {
  const key = '9007199254741011:0';
  const spawn = fixture.events.find(event => event.kind === 'entity.spawn' && event.entity === key);
  assert.ok(spawn && spawn.kind === 'entity.spawn');
  assert.equal(spawn.components.player!.steamId, null);
  assert.deepEqual(spawn.components.transform!.position, [1, null, 3]);
  assert.deepEqual(spawn.components.transform!.rotation, [null, 90, null]);
  assert.equal(spawn.components.baseVehicle!.mountPoints[0].index, null);
  const state = emptyState();
  for (const event of fixture.events) if (event.seq <= spawn.seq) applyEvent(state, event);
  assert.equal(state.entities.get(key)!.components.player!.steamId, null);
  const patch = fixture.events.find(event => event.kind === 'entity.patch' && event.entity === key);
  assert.ok(patch && patch.kind === 'entity.patch');
  applyEvent(state, patch);
  assert.equal(state.entities.get(key)!.components.player!.steamId, '9007199254741009');
  assert.equal(state.entities.get(key)!.components.baseVehicle!.mountPoints[0].index, null);
});

test('partial-null component vectors validate and reject non-numeric components', () => {
  const spawn = {
    tMs: 0, seq: 0, kind: 'entity.spawn', entity: '77:0',
    components: {
      network: { prefabId: 1, group: null },
      transform: { position: [1, null, 3], rotation: [null, 90, null], space: 'world', positionSource: 'base-entity', rotationSource: 'base-entity', segment: 0, discontinuity: false },
      player: { steamId: null, name: null },
      modelState: { waterLevel: null, lookDir: [1, null, 3], flags: null, poseType: null, velocity: [null, 2, null], ladderType: null },
      io: { inputs: [{ slot: 0, niceName: null, rawType: null, connectedId: null, connectedEntity: null, connectedToSlot: null, inUse: null, colour: null, thickness: null, origin: [1, null, 3], points: [[1, null, 3, null], null] }], outputs: [] },
      baseVehicle: { mountPoints: [{ index: null, mountableId: null, mountableEntity: null }] },
      helicopter: { tiltRot: [1, null, 3], leftGunRot: [null, 1, null], rightGunRot: [1, 2, null], spotlightDir: [null, null, 3], weakSpotHealths: [] },
      hotAirBalloon: { inflationAmount: null, velocity: [1, null, 3], sinceLastBlast: null },
      samSite: { aimDir: [1, null, 3] },
      playerBoat: { size: [1, null, 3], hasLock: null, lockCode: null, whitelistUsers: [], lastEditLocalPos: [null, 1, 2], lastEditLocalRot: [1, null, null], timeSinceLastUsed: null },
      cargoPlane: { startPos: [1, null, 3], endPos: [null, 1, 3], secondsToTake: null, secondsTaken: null, dropped: null, dropPosition: [1, 2, null] },
      mlrs: { targetPos: [1, null, 3], curHitPos: [null, 1, 3], rocketStorageId: null, rocketStorageEntity: null, dashboardStorageId: null, dashboardStorageEntity: null, ammoCount: null },
      ballistaGun: { magazine: null, reloadProgress: null, aimDir: [1, null, 3] },
      timedExplosive: { parentId: null, parentEntity: null, position: [1, null, 3], normal: [null, 1, 3], rfOn: null, rfFrequency: null, creatorId: null },
    },
  } as unknown as ReplayEvent;
  validateEvent(spawn, 31000);
  const paths = [
    'components.transform.position', 'components.transform.rotation',
    'components.modelState.lookDir', 'components.modelState.velocity',
    'components.io.inputs.0.origin', 'components.io.inputs.0.points.0',
    'components.helicopter.tiltRot', 'components.helicopter.leftGunRot', 'components.helicopter.rightGunRot', 'components.helicopter.spotlightDir',
    'components.hotAirBalloon.velocity', 'components.samSite.aimDir',
    'components.playerBoat.size', 'components.playerBoat.lastEditLocalPos', 'components.playerBoat.lastEditLocalRot',
    'components.cargoPlane.startPos', 'components.cargoPlane.endPos', 'components.cargoPlane.dropPosition',
    'components.mlrs.targetPos', 'components.mlrs.curHitPos', 'components.ballistaGun.aimDir',
    'components.timedExplosive.position', 'components.timedExplosive.normal',
  ];
  const at = (value: unknown, path: string): any => path.split('.').reduce<any>((node, part) => node[part], value);
  for (const path of paths) {
    const copy = structuredClone(spawn) as any;
    at(copy, path)[1] = 'x';
    assert.throws(() => validateEvent(copy, 31000), /Invalid float/, path);
  }
  const badPlayer = structuredClone(spawn) as any;
  badPlayer.components.player.steamId = 7;
  assert.throws(() => validateEvent(badPlayer, 31000), /Invalid decimal ID/);
  const badMount = structuredClone(spawn) as any;
  badMount.components.baseVehicle.mountPoints[0].index = '0';
  assert.throws(() => validateEvent(badMount, 31000), /Invalid integer/);
  const negativeMount = structuredClone(spawn) as any;
  negativeMount.components.baseVehicle.mountPoints[0].index = -1;
  assert.throws(() => validateEvent(negativeMount, 31000), /Invalid integer: -1/);
  const duplicateMount = structuredClone(spawn) as any;
  duplicateMount.components.baseVehicle.mountPoints = [
    { index: 0, mountableId: null, mountableEntity: null },
    { index: 0, mountableId: null, mountableEntity: null },
  ];
  assert.throws(() => validateEvent(duplicateMount, 31000), /duplicate mount index/);
  const resolvedMount = structuredClone(spawn) as any;
  resolvedMount.components.baseVehicle.mountPoints = [{ index: null, mountableId: '1', mountableEntity: '1:0' }];
  assert.throws(() => validateEvent(resolvedMount, 31000), /resolved mount requires a seat index/);

  const fx = {
    tMs: 0, seq: 0, kind: 'fx.event', pooledStringId: 1, pooledStringName: null,
    effectType: null, number: null, targetId: null, origin: [1, null, 3], normal: [null, 1, 3],
    scale: null, bone: null, sourceSteamId: null, distanceOverride: null, sourceEntityId: null,
  } as unknown as ReplayEvent;
  validateEvent(fx, 31000);
  for (const field of ['origin', 'normal']) {
    const copy = structuredClone(fx) as any;
    copy[field][2] = 'x';
    assert.throws(() => validateEvent(copy, 31000), /Invalid float/, field);
  }

  const voice = { tMs: 0, seq: 0, kind: 'voice.event', speakerId: '4294967295', bytes: 0, file: null, offset: null } as unknown as ReplayEvent;
  validateEvent(voice, 31000);
  assert.throws(() => validateEvent({ ...voice, speakerId: '4294967296' } as ReplayEvent, 31000), /ID outside 32-bit range/);
  assert.throws(() => validateEvent({ ...voice, speakerId: '01' } as ReplayEvent, 31000), /Invalid u32 decimal ID/);

  const activity: ActivityEvent = { tMs: 0, seq: 0, kind: 'died', steamId: null, name: null, clanId: null };
  validateActivity(activity, 31000);
  assert.throws(() => validateActivity({ ...activity, steamId: 7 as unknown as string }, 31000), /Invalid decimal ID/);

  const manifest = structuredClone(fixture.manifest);
  manifest.decor = [{ prefabId: 1, position: [1, null, 3] as unknown as [number, number, number], rotation: [0, 0, 0], scale: [1, 1, 1] }];
  assert.throws(() => validateManifest(manifest, 0), /Invalid float/);
});

test('strict bounded JSON rejects duplicates, BOM, bad UTF-8, nonfinite numbers and malformed rows', () => {
  const cases: [string, RegExp][] = [
    ['{"x":0,"x":1}', /Duplicate JSON key/],
    ['\ufeff{}', /Invalid JSON scalar/],
    ['{"x":1e999}', /Nonfinite JSON number/],
    ['{"x":"\\ud800"}', /Invalid text/],
    ['{"unknown":undefined}', /Invalid JSON scalar/],
    ['{"x":1,}', /Expected JSON key/],
    ['{"x":1} x', /Trailing JSON content/],
    ['{"x":', /Invalid JSON scalar/],
  ];
  for (const [value, error] of cases) assert.throws(() => parseJson(new TextEncoder().encode(value)), error, value);
  assert.throws(() => parseJson(new Uint8Array([0xff])), TypeError);
  assert.deepEqual(parseJson(encode({ zero: 0, false: false, empty: [], text: '世界' })), { zero: 0, false: false, empty: [], text: '世界' });
});

test('runtime event validators name each rejected mutation', () => {
  const spawn = structuredClone(fixture.events[0]);
  const cases: [(value: any) => void, RegExp][] = [
    [(value: any) => { value.extra = 1; }, /Unknown object field/],
    // eslint-disable-next-line no-loss-of-precision -- an unsafe integer literal is the point of the case
    [(value: any) => { value.components.player.steamId = 9007199254740995; }, /Invalid decimal ID/],
    [(value: any) => { value.components.player.steamId = '18446744073709551616'; }, /ID outside 64-bit range/],
    [(value: any) => { delete value.components.combat.health; }, /Missing field: health/],
    [(value: any) => { value.components.transform.positionSource = null; }, /Transform source\/value mismatch/],
    [(value: any) => { value.components.player = null; }, /Expected object/],
    [(value: any) => { value.components.door = { open: false }; }, /Unknown object field/],
    [(value: any) => { value.components.parent = { networkId: '1', entity: '2:0', bone: null }; }, /Lifetime reference differs from raw ID/],
    [(value: any) => { value.source = null; }, /Expected object/],
  ];
  for (const [change, error] of cases) {
    const event = structuredClone(spawn);
    change(event);
    assert.throws(() => validateEvent(event, 31000), error);
  }
  const patch = structuredClone(fixture.events[1]) as Extract<ReplayEvent, { kind: 'entity.patch' }>;
  patch.clear = ['transform'];
  assert.throws(() => validateEvent(patch, 31000), /Invalid patch clear\/set/);
  const state = emptyState();
  applyEvent(state, fixture.events[0]);
  assert.throws(() => applyEvent(state, fixture.events[0]), /sequence\/time regression/);
  assert.throws(() => applyEvent(emptyState(), { ...fixture.events[0], entity: '9007199254740993:1' } as unknown as ReplayEvent), /Invalid spawn lifetime/);
});

test('component names from the object prototype are unknown fields', () => {
  const crafted = structuredClone(fixture.events[0]) as any;
  crafted.components.constructor = {};
  assert.throws(() => validateEvent(crafted, 31000), /Unknown object field/);

  const proto = structuredClone(fixture.events[0]) as any;
  Object.defineProperty(proto.components, '__proto__', { value: {}, enumerable: true, configurable: true });
  assert.throws(() => validateEvent(proto, 31000), /Unknown object field/);
});

test('item names are required keys and inventory items keep their own UID space', () => {
  const row = (names: object) => ({
    kind: 'entity.spawn', entity: '1:0', tMs: 0, seq: 0,
    components: {
      network: { prefabId: 1, group: null }, skin: { id: '0' },
      inventory: { main: null, belt: { uid: '1', slots: 2, items: [{ uid: '10', itemId: 1, slot: 0, amount: 1, skinId: null, ...names }] }, wear: null },
    },
  } as any);
  const plain = row({ shortname: null, displayName: null });
  validateEvent(plain, 31000);
  const state = emptyState();
  applyEvent(state, plain);
  const item = state.entities.get('1:0')!.components.inventory!.belt!.items[0];
  assert.equal(item.shortname, null);
  assert.equal(item.displayName, null);
  const named = row({ shortname: 'ammo.rifle', displayName: '5.56 Rifle Ammo' });
  validateEvent(named, 31000);
  assert.throws(() => validateEvent(row({ displayName: null }), 31000), /Missing field: shortname/);
  assert.throws(() => validateEvent(row({ shortname: null }), 31000), /Missing field: displayName/);
  assert.throws(() => validateEvent(row({ shortname: 7, displayName: null }), 31000), /Invalid text/);
  assert.throws(() => validateEvent(row({ shortname: null, displayName: ['x'] }), 31000), /Invalid text/);
});

test('manifest presence rules match the format: terrain key, demo fields, checksum case, timestamps', () => {
  const base = (): Manifest => structuredClone(fixture.manifest);

  const noTerrain = base();
  delete (noTerrain as unknown as Record<string, unknown>).terrain;
  assert.throws(() => validateManifest(noTerrain, 0), /Missing field: terrain/);

  const withName = base();
  (withName.demo as unknown as Record<string, unknown>).name = 'Synthetic example';
  assert.throws(() => validateManifest(withName, 0), /Unknown object field/);

  const upperChecksum = base();
  upperChecksum.map.checksum = 'sha256:ABC';
  assert.throws(() => validateManifest(upperChecksum, 0), /Invalid map checksum/);
  const lowerChecksum = base();
  lowerChecksum.map.checksum = 'sha256:abc012';
  validateManifest(lowerChecksum, 0);

  const isoOnly = base();
  isoOnly.demo.recordedAtIso = '2026-01-01T00:00:00Z';
  assert.throws(() => validateManifest(isoOnly, 0), /recordedAtIso requires recordedAtRaw/);
  const both = base();
  both.demo.recordedAtRaw = '2026-01-01T00:00:00Z';
  both.demo.recordedAtIso = '2026-01-01T00:00:00Z';
  validateManifest(both, 0);

  const ignored = base();
  ignored.coverage.packets = [{ rawType: 1, count: 1, status: 'ignored' as never }];
  assert.throws(() => validateManifest(ignored, 0), /Invalid value: ignored/);

  const zeroBytes = base();
  zeroBytes.aux.players.bytes = 0;
  assert.throws(() => validateManifest(zeroBytes, 0), /Invalid integer: 0/);

  const extraField = base();
  (extraField as unknown as Record<string, unknown>).notAField = 1;
  assert.throws(() => validateManifest(extraField, 0), /Unknown object field/);
});

test('the 64 GiB total counts the declared manifest entry size', () => {
  const manifest = structuredClone(fixture.manifest);
  const manifestBytes = MAX_MANIFEST_BYTES;
  const base = [...manifest.events, ...manifest.checkpoints.flatMap(cp => cp.entries), manifest.aux.players, ...manifest.aux.chat, ...manifest.aux.stats, ...manifest.aux.activity].reduce((sum, item) => sum + item.bytes, 0);
  const limit = MAX_RECORD_BYTES + 1;
  const events = manifest.events;
  let remaining = MAX_TOTAL_ENTRY_BYTES - base - manifestBytes;
  let seq = events.at(-1)!.lastSeq + 1;
  // Single-record chunks fill the budget; tMs = duration keeps the checkpoint
  // coverage rule satisfied.
  while (remaining > 0) {
    const bytes = Math.min(limit, remaining);
    events.push({ path: `events/${String(events.length).padStart(6, '0')}.jsonl`, bytes, records: 1, firstTMs: manifest.durationMs, lastTMs: manifest.durationMs, firstSeq: seq, lastSeq: seq });
    remaining -= bytes;
    seq++;
  }
  validateManifest(manifest, manifestBytes);
  // One more declared byte crosses the total.
  events.push({ path: `events/${String(events.length).padStart(6, '0')}.jsonl`, bytes: 1, records: 1, firstTMs: manifest.durationMs, lastTMs: manifest.durationMs, firstSeq: seq, lastSeq: seq });
  assert.throws(() => validateManifest(manifest, manifestBytes), /Archive decoded byte budget exceeded/);
});

test('a duration or manifest size above its cap is rejected', () => {
  const event = fixture.events[0];
  assert.doesNotThrow(() => validateEvent(event, fixture.manifest.durationMs));
  assert.throws(() => validateEvent(event, MAX_DURATION_MS + 1), /Invalid duration/);
  const activity: ActivityEvent = { tMs: 0, seq: 0, kind: 'died', steamId: null, name: null, clanId: null };
  assert.throws(() => validateActivity(activity, MAX_DURATION_MS + 1), /Invalid duration/);
  assert.throws(() => validateManifest(structuredClone(fixture.manifest), MAX_MANIFEST_BYTES + 1), /Invalid manifest byte size/);
  assert.throws(() => validateManifest(structuredClone(fixture.manifest), -1), /Invalid manifest byte size/);
});

test('a single-record timeline chunk must have equal time and sequence endpoints', () => {
  const cases: [(manifest: Manifest) => void, string][] = [
    [(m) => { m.events[1] = { ...m.events[1], records: 1, firstSeq: 10, lastSeq: 10, lastTMs: 31000 }; }, 'events time'],
    [(m) => { m.aux.chat[0] = { ...m.aux.chat[0], records: 1, lastTMs: 500 }; }, 'aux/chat time'],
    [(m) => { m.aux.chat[0] = { ...m.aux.chat[0], records: 1, lastSeq: 8 }; }, 'aux/chat sequence'],
    [(m) => { m.aux.stats[0] = { ...m.aux.stats[0], lastTMs: 30001 }; }, 'aux/stats time'],
    [(m) => { m.aux.activity[0] = { ...m.aux.activity[0], lastTMs: 501 }; }, 'aux/activity time'],
  ];
  for (const [change, name] of cases) {
    const manifest = structuredClone(fixture.manifest);
    change(manifest);
    assert.throws(() => validateManifest(manifest, 0), /Single-record chunk requires equal time and sequence endpoints/, name);
  }
});

test('checkpoint coverage rejects an omitted known first event and an included future last event', () => {
  const omitted = structuredClone(fixture.manifest);
  omitted.checkpoints[1].afterSeq = 9;
  assert.throws(() => validateManifest(omitted, 0), /Checkpoint omits known first event/);
  const included = structuredClone(fixture.manifest);
  included.checkpoints[1].afterSeq = 12;
  assert.throws(() => validateManifest(included, 0), /Checkpoint includes known future last event/);
});

test('a non-root checkpoint with afterSeq -1 holds no entities', () => {
  const manifest = structuredClone(fixture.manifest);
  manifest.events = [];
  manifest.aux.chat = [];
  manifest.aux.stats = [];
  manifest.aux.activity = [];
  manifest.checkpoints[1] = { tMs: 30000, afterSeq: -1, entities: 1, entries: [{ path: 'checkpoints/000001/000000.jsonl', bytes: 1, records: 1 }] };
  assert.throws(() => validateManifest(manifest, 0), /Before-events state must be empty/);
  manifest.checkpoints[1] = { tMs: 30000, afterSeq: -1, entities: 0, entries: [] };
  validateManifest(manifest, 0);
});

test('a float accepts the largest f32 and rejects a larger value', () => {
  float(3.4028235e38);
  assert.throws(() => float(3.5e38), /Invalid float/);
  const stat = structuredClone(fixture.events.find(event => event.kind === 'stat.event')) as ReplayEvent & { value: { type: string; value: string } };
  stat.value = { type: 'number', value: '3.4028235e38' };
  validateEvent(stat, fixture.manifest.durationMs);
  stat.value = { type: 'number', value: '3.5e38' };
  assert.throws(() => validateEvent(stat, fixture.manifest.durationMs), /Invalid stat number/);
});

test('a stat number must fit the float32 range', () => {
  const duration = fixture.manifest.durationMs;
  const stat = structuredClone(fixture.events.find(event => event.kind === 'stat.event')) as ReplayEvent & { value: { type: string; value: string } };
  stat.value = { type: 'number', value: '1e39' };
  assert.throws(() => validateEvent(stat, duration), /Invalid stat number/);
  stat.value = { type: 'number', value: '340282366920938463463374607431768211456' };
  assert.throws(() => validateEvent(stat, duration), /Invalid stat number/);
  stat.value = { type: 'number', value: '3.4028234663852886e38' };
  validateEvent(stat, duration);
  // A value above F32_MAX still passes when it rounds to a finite float32.
  stat.value = { type: 'number', value: '3.4028235e38' };
  validateEvent(stat, duration);
  stat.value = { type: 'number', value: '3.4028236e38' };
  assert.throws(() => validateEvent(stat, duration), /Invalid stat number/);
});

test('a sync value is a tagged float or a raw 32-bit word', () => {
  const duration = fixture.manifest.durationMs;
  const sync = (value: unknown) => ({ tMs: 0, seq: 0, kind: 'sync.event', targetId: '7', syncKind: 2, value, secondaryId: null });
  validateEvent(sync({ type: 'float', value: 1.5 }), duration);
  validateEvent(sync({ type: 'raw', value: 0x7f80_0000 }), duration);
  validateEvent(sync({ type: 'raw', value: 4_294_967_295 }), duration);
  assert.throws(() => validateEvent(sync({ type: 'raw', value: 1.5 }), duration), /Invalid integer/);
  assert.throws(() => validateEvent(sync({ type: 'raw', value: 4_294_967_296 }), duration), /Invalid integer/);
  assert.throws(() => validateEvent(sync({ type: 'float', value: 1e39 }), duration), /Invalid float/);
  assert.throws(() => validateEvent(sync({ type: 'word', value: 1 }), duration), /Invalid value: word/);
  assert.throws(() => validateEvent(sync(1.5), duration), /Expected object/);
});

test('a patch can fill IO, parent, and mount links that were previously null', () => {
  const state = emptyState();
  const slot = (connectedId: string | null, connectedEntity: string | null) => ({ slot: 0, niceName: null, rawType: null, connectedId, connectedEntity, connectedToSlot: connectedEntity === null ? null : 0, inUse: null, colour: null, thickness: null, origin: null, points: [] });
  applyEvent(state, { tMs: 0, seq: 0, kind: 'entity.spawn', entity: '1:0', components: { network: { prefabId: 1, group: null }, io: { inputs: [], outputs: [slot('2', null)] }, baseVehicle: { mountPoints: [{ index: null, mountableId: '2', mountableEntity: null }] } } });
  applyEvent(state, { tMs: 1, seq: 1, kind: 'entity.spawn', entity: '3:0', components: { network: { prefabId: 3, group: null }, parent: { networkId: '2', entity: null, bone: null }, transform: { position: [1, 2, 3], rotation: [0, 0, 0], space: 'world', positionSource: 'base-entity', rotationSource: 'base-entity', segment: 0, discontinuity: false } } });
  applyEvent(state, { tMs: 2, seq: 2, kind: 'entity.spawn', entity: '2:0', components: { network: { prefabId: 2, group: null } } });
  applyEvent(state, {
    tMs: 3, seq: 3, kind: 'entity.patch', entity: '1:0', clear: [],
    set: { io: { inputs: [], outputs: [slot('2', '2:0')] }, baseVehicle: { mountPoints: [{ index: 0, mountableId: '2', mountableEntity: '2:0' }] } },
  });
  applyEvent(state, { tMs: 4, seq: 4, kind: 'entity.patch', entity: '3:0', clear: [], set: { parent: { networkId: '2', entity: '2:0', bone: null } } });
  const host = state.entities.get('1:0')!;
  assert.equal(host.components.io!.outputs[0].connectedEntity, '2:0');
  assert.equal(host.components.baseVehicle!.mountPoints[0].index, 0);
  assert.equal(host.components.baseVehicle!.mountPoints[0].mountableEntity, '2:0');
  assert.equal(state.entities.get('3:0')!.components.parent!.entity, '2:0');
});

test('vehicle and mount references validate, reject mismatches and enforce lifetimes', () => {
  let seq = -1;
  const spawn = (entity: string, components: any, kind: 'entity.spawn' | 'entity.patch' = 'entity.spawn') => {
    const event = kind === 'entity.spawn'
      ? { kind, entity, tMs: 100, seq: ++seq, components }
      : { kind, entity, tMs: 100, seq: ++seq, set: components, clear: [] as ComponentName[] };
    return event;
  };
  const state = emptyState();
  applyEvent(state, spawn('8056:0', { network: { prefabId: 168, group: null }, skin: { id: '0' }, flags: { entity: 0, player: null } }));
  applyEvent(state, spawn('8057:0', { network: { prefabId: 169, group: null }, skin: { id: '0' } }));
  applyEvent(state, spawn('9000:0', { network: { prefabId: 1, group: null }, baseMountable: { mountedId: null, mountedEntity: null } }));
  const fuel = '8056:0', storage = '8057:0', mounted = '9000:0';
  const vehicle = spawn('20001:0', {
    network: { prefabId: 2226588638, group: null }, transform: { position: [1, 2, 3], rotation: [0, 0, 0], space: 'world', positionSource: 'base-entity', rotationSource: 'base-entity', segment: 0, discontinuity: false },
    motorBoat: { storageId: '8057', storageEntity: storage, fuelStorageId: '8056', fuelStorageEntity: fuel },
    baseVehicle: { mountPoints: [{ index: 0, mountableId: '9000', mountableEntity: mounted }, { index: 1, mountableId: null, mountableEntity: null }] },
  });
  validateEvent(vehicle, 31000);
  applyEvent(state, vehicle);
  assert.equal(state.entities.get('20001:0')!.components.motorBoat!.storageEntity, storage);
  const patch = spawn('20001:0', { horse: { stamina: 1, maxStamina: 2, gait: 3, equipmentSpeedMod: 0, breedIndex: 0, towEntityId: null, towEntity: null, equipmentContainer: null, storageContainer: null, numStorageSlots: 20, playerLeadingId: null, playerLeadingEntity: null, modifiers: [] } }, 'entity.patch');
  patch.clear = ['baseMountable'];
  validateEvent(patch, 31000);
  applyEvent(state, patch);

  const base = { network: { prefabId: 2226588638, group: null }, skin: { id: '0' } } as any;
  const broken = (components: any) => assert.throws(
    () => validateEvent({ kind: 'entity.spawn', entity: '9:0', tMs: 0, seq: 0, components }, 31000), /reference/);
  broken({ ...base, motorBoat: { storageId: '5', storageEntity: '9:0', fuelStorageId: '5', fuelStorageEntity: '9:0' } });
  broken({ ...base, baseVehicle: { mountPoints: [{ index: 0, mountableId: '5', mountableEntity: '9:0' }] } });
  broken({ ...base, timedExplosive: { parentId: '1', parentEntity: '9:0', position: null, normal: null, rfOn: null, rfFrequency: null, creatorId: null } });
  broken({ ...base, baseMountable: { mountedId: null, mountedEntity: '9:0' } });

  const lifetimes = emptyState();
  const future = { kind: 'entity.spawn', entity: '1:0', tMs: 0, seq: 0,
    components: { network: { prefabId: 2226588638, group: null }, skin: { id: '0' },
      motorBoat: { storageId: '99', storageEntity: '99:0', fuelStorageId: null, fuelStorageEntity: null } } } as any;
  assert.throws(() => applyEvent(lifetimes, future), /unknown or future lifetime/);
  applyEvent(lifetimes, { kind: 'entity.spawn', entity: '99:0', tMs: 0, seq: 0, components: { network: { prefabId: 5, group: null }, skin: { id: '0' } } } as any);
  applyEvent(lifetimes, { ...future, tMs: 1, seq: 1 });
  assert.throws(() => applyEvent(lifetimes, { kind: 'entity.patch', entity: '1:0', tMs: 2, seq: 2, set: { baseMountable: { mountedId: '100', mountedEntity: '100:0' } }, clear: [] } as any), /unknown or future lifetime/);
});

test('horse containers keep a UID space separate from player inventory', () => {
  const event = { kind: 'entity.spawn', entity: '497279334:0', tMs: 0, seq: 0,
    components: { network: { prefabId: 497279334, group: null }, skin: { id: '0' },
      inventory: { main: null, belt: null, wear: { uid: '1', slots: 6, items: [{ uid: '10', itemId: 1, slot: 0, amount: 1, skinId: null, shortname: null, displayName: null }] } },
      horse: { stamina: null, maxStamina: null, gait: null, equipmentSpeedMod: null, breedIndex: null, towEntityId: null, towEntity: null,
        equipmentContainer: { uid: '2', slots: 2, items: [{ uid: '10', itemId: 2, slot: 0, amount: 1, skinId: null, shortname: null, displayName: null }] },
        storageContainer: null, numStorageSlots: null, playerLeadingId: null, playerLeadingEntity: null, modifiers: [] } } } as unknown as SpawnEvent;
  validateEvent(event, 31000);
});
