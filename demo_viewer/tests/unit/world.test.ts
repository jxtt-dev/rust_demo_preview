import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { WorldObjects } from '../../src/scene/worldObjects.ts';
import type { EntityVisual } from '../../src/scene/worldObjects.ts';
import type { AssetCatalog, AssetHandle } from '../../src/scene/assets.ts';
import type { AdvanceDelta, EntityState, IOSlot, Snapshot, Transform, Vec3 } from '../../src/replay/types.ts';
import { Assets, bounds, catalog, entity, model, npc, player, lock, root, snapshot, tick, wall } from './sceneFixtures.ts';
import { VisibilityController } from '../../src/scene/visibility.ts';

const slot = (index: number, connectedEntity: string, connectedToSlot: number): IOSlot => ({
  slot: index, niceName: null, rawType: 3, connectedId: connectedEntity.split(':')[0], connectedEntity, connectedToSlot,
  inUse: true, colour: 4, thickness: 0.05, origin: [0, 0, 0], points: [[1, 2, 3, 99]],
});

const tform = (position: Vec3, rotation: Vec3 = [0, 0, 0], space: Transform['space'] = 'world'): Transform => ({
  position, rotation, space, positionSource: 'base-entity', rotationSource: 'base-entity', segment: 0, discontinuity: false,
});

function moved(row: EntityState, position: Vec3, extras: Partial<EntityState['components']> = {}): EntityState {
  const copy = structuredClone(row);
  copy.components.transform = tform(position);
  Object.assign(copy.components, extras);
  return copy;
}

function advance(tMs: number, overrides: Partial<AdvanceDelta> = {}): AdvanceDelta {
  return { tMs, afterSeq: 0, changed: [], removed: [], chat: [], activity: [], endpoints: [], ...overrides };
}

test('IO slots with null origin and points keep derived geometry', async () => {
  const a = entity('1:0', wall, [1, 2, 3]);
  const b = entity('2:0', wall, [4, 5, 6]);
  const link = slot(0, '2:0', 1);
  link.origin = [1, null, 3];
  link.points = [[1, null, 3, 99], null];
  a.components.io = { inputs: [], outputs: [link] };
  const world = new WorldObjects(new THREE.Group(), catalog, new Assets());
  world.setSnapshot(snapshot([a, b]));
  await tick();
  assert.equal(world.diagnostics.connections.length, 1);
  const observation = world.diagnostics.connections[0].observations[0];
  assert.deepEqual(observation.origin, [1, null, 3]);
  assert.deepEqual(observation.points, [[1, null, 3, 99], null]);
  assert.equal(world.diagnostics.connectionGeometry.get(world.diagnostics.connections[0].key), 'derived-entity-endpoints');
  world.dispose();
});

test('an IO slot warning is counted once per row', async () => {
  const row = entity('1:0', wall, [1, 2, 3]);
  const missing: IOSlot = { ...slot(0, '2:0', 1), connectedId: '2', connectedEntity: null };
  row.components.io = { inputs: [], outputs: [missing] };
  const world = new WorldObjects(new THREE.Group(), catalog, new Assets());
  world.setSnapshot(snapshot([row]));
  await tick();
  const warning = world.warnings.find(entry => entry.code === 'io-reference');
  assert.ok(warning);
  assert.equal(warning.count, 1);
  world.dispose();
});

test('a row without a skin component draws its model as skin 0', async () => {
  // Exports leave out the skin component when the packet omits the zero default.
  const row = entity();
  delete row.components.skin;
  const assets = new Assets();
  const world = new WorldObjects(new THREE.Group(), catalog, assets);
  world.setSnapshot(snapshot([row]));
  await tick();
  assert.deepEqual(assets.acquired, ['wood']);
  assert.equal(world.entities[0].proxy, true);
  assert.equal(world.entities[0].referenceProxy, true);
  assert.ok(!world.warnings.some(warning => warning.code === 'proxy'));
  world.dispose();
});

test('a sub-entity with no model draws nothing, and an unparented one draws a proxy', async () => {
  const host = entity('1:0');
  const child = entity('2:0', 999, [0, 1, 0]);
  child.components.parent = { networkId: '1', entity: '1:0', bone: null };
  const loose = entity('3:0', 999, [5, 0, 0]);
  const unbound: AssetCatalog = { ...catalog, prefabs: { ...catalog.prefabs, 999: { name: 'furnace.io', path: 'assets/prefabs/deployable/furnace.io.prefab', category: 'deployable', kind: 'none' } } };
  const world = new WorldObjects(new THREE.Group(), unbound, new Assets());
  world.setSnapshot(snapshot([host, child, loose]));
  await tick();
  const row = (key: string) => world.entities.find(entry => entry.entity === key)!;
  assert.equal(row('2:0').proxy, false);
  assert.equal(row('2:0').rendered, false);
  assert.equal(row('3:0').proxy, true);
  assert.ok(!world.warnings.some(warning => warning.code === 'proxy' && warning.entity === '2:0'));
  world.dispose();
});

test('snapshots restore models and remove ghosts', async () => {
  const scene = new THREE.Group();
  const assets = new Assets();
  const world = new WorldObjects(scene, catalog, assets);
  const a = entity();
  const person = entity('2:0', player);
  const bot = entity('3:0', npc);
  person.components.player = { steamId: '9007199254740993', name: 'Earlier name' };
  person.components.affiliation = { clanId: '-42', teamId: null };
  bot.components.player = { steamId: '0', name: 'Not a human' };
  a.components.io = { inputs: [], outputs: [slot(0, '2:0', 0)] };
  world.setSnapshot(snapshot([a, person, bot]));
  await tick();
  assert.equal(world.entities.length, 2);
  assert.equal(world.entities.find(row => row.category === 'player')!.name, 'Earlier name');
  assert.equal(world.diagnostics.connections.length, 1);
  assert.equal(world.diagnostics.connectionGeometry.get(world.diagnostics.connections[0].key), 'derived-entity-endpoints');
  assert.equal(world.diagnostics.usage.instances, 2);
  assert.equal(world.diagnostics.usage.pendingModels, 0);

  const later = structuredClone(a);
  later.components.building!.grade = 2;
  world.setSnapshot(snapshot([later]));
  await tick();
  assert.deepEqual(assets.acquired, ['wood', 'stone']);
  assert.equal(world.diagnostics.usage.instances, 1);
  assert.equal(world.diagnostics.connectionGeometry.get(world.diagnostics.connections[0].key), 'unavailable');
  const missing = world.warnings.find(warning => warning.code === 'io-placement');
  assert.ok(missing?.message.includes('not drawn') && missing.message.includes('1:0') && missing.message.includes('2:0'));

  const skinned = structuredClone(later);
  skinned.components.skin!.id = '10225';
  world.setSnapshot(snapshot([skinned]));
  await tick();
  assert.equal(assets.acquired.at(-1), 'brutalist');

  world.setSnapshot(snapshot([a, person]));
  await tick();
  assert.equal(world.diagnostics.usage.instances, 2);
  assert.equal(assets.usage.models, 1);

  const unknown = structuredClone(a);
  unknown.components.skin!.id = '99999';
  world.setSnapshot(snapshot([unknown]));
  assert.equal(world.entities[0].proxy, true);
  assert.equal(world.entities[0].referenceProxy, true);
  assert.ok(world.warnings.some(warning => warning.code === 'asset-fallback' && warning.message.includes('base')));
  assert.equal(assets.usage.models, 1);

  const modelChange = structuredClone(a);
  modelChange.components.building!.modelId = '9007199254740993';
  world.setSnapshot(snapshot([modelChange]));
  await tick();
  assert.equal(world.entities[0].proxy, true);
  assert.ok(world.warnings.some(warning => warning.code === 'model-reference'));
  assert.equal(world.entities[0].referenceProxy, true);
  assert.equal(world.entities[0].rawModel, '9007199254740993');

  world.setSnapshot(snapshot([]));
  assert.equal(world.diagnostics.usage.instances, 0);
  assert.equal(world.diagnostics.connections.length, 0);
  world.dispose();
  assert.equal(scene.children.length, 0);
  assert.equal(assets.usage.models, 0, 'every model is released');
  assert.equal(assets.disposed, false, 'the scene owns the library');
});

test('late asset loads cannot resurrect removed entities', async () => {
  const pending: ((handle: AssetHandle) => void)[] = [];
  const assets = new Assets();
  assets.acquire = () => new Promise(resolve => pending.push(resolve));
  const scene = new THREE.Group();
  const world = new WorldObjects(scene, catalog, assets);
  world.setSnapshot(snapshot([entity()]));
  await tick();
  world.setSnapshot(snapshot([]));
  world.setSnapshot(snapshot([entity('2:0')]));
  await tick();
  let releases = 0;
  const handle = (): AssetHandle => ({ scene: root(), model, bounds, levels: [{ error: 0, triangles: 1 }], release: () => releases++ });
  pending[0](handle());
  await tick();
  assert.equal(releases, 1);
  assert.equal(world.diagnostics.usage.pendingModels, 1);
  world.dispose();
  pending[1](handle());
  await tick();
  assert.equal(releases, 2);
  assert.equal(scene.children.length, 0);
});

test('a late parent link patch derives placement from the new host', async () => {
  const host = entity('1:0', wall, [10, 0, 0]);
  const child = entity('2:0', wall, [0.5, 0, 0]);
  child.components.parent = { networkId: '1', entity: null, bone: 0 };
  const world = new WorldObjects(new THREE.Group(), catalog, new Assets());
  world.setSnapshot(snapshot([host, child]));
  await tick();
  assert.equal(world.entities.find(row => row.entity === '2:0')!.placement, 'verified');

  const linked = structuredClone(child);
  linked.components.parent = { networkId: '1', entity: '1:0', bone: 0 };
  linked.components.transform!.space = 'parent-local';
  world.applyDelta(advance(100, { afterSeq: 1, changed: [linked] }));
  await tick();
  const view = world.entities.find(row => row.entity === '2:0')!;
  assert.equal(view.placement, 'derived-parent');
  assert.ok(view.position!.every((value, index) => Math.abs(value - [-10.5, 0, 0][index]) < 1e-6));
  world.dispose();
});

test('an IO connection line ends at the rendered lock socket', async () => {
  const scene = new THREE.Group();
  const host = entity('1:0', wall, [10, 0, 0]);
  host.components.transform!.rotation = [0, 90, 0];
  const lockRow = entity('2:0', lock);
  lockRow.components.transform = { ...lockRow.components.transform!, position: null, rotation: null, positionSource: null, rotationSource: null };
  lockRow.components.lock = { hasAuth: null, hasCode: null, hasGuestAuth: null, hasGuestCode: null };
  lockRow.components.parent = { networkId: '1', entity: '1:0', bone: 0 };
  host.components.io = { inputs: [], outputs: [slot(0, '2:0', 0)] };
  const world = new WorldObjects(scene, catalog, new Assets());
  world.setConnectionsVisible(true);
  world.setSnapshot(snapshot([host, lockRow]));
  await tick();
  const lockView = world.entities.find(row => row.entity === '2:0')!;
  assert.ok(lockView.position);
  assert.ok(lockView.position.every((value, index) => Math.abs(value - [-11, 1, 0][index]) < 1e-6));
  const line = scene.children.find(child => child instanceof THREE.LineSegments && child.visible) as THREE.LineSegments | undefined;
  assert.ok(line, 'the connection line draws');
  const positions = line.geometry.getAttribute('position');
  const expected = new THREE.Vector3(...lockView.position);
  let endsAtLock = false;
  for (let i = 0; i < positions.count; i++) {
    if (new THREE.Vector3(positions.getX(i), positions.getY(i), positions.getZ(i)).distanceTo(expected) < 1e-6) endsAtLock = true;
  }
  assert.ok(endsAtLock, 'the lock endpoint uses its rendered socket, not the recorded pose');
  assert.equal(world.diagnostics.connectionGeometry.get(world.diagnostics.connections[0].key), 'derived-entity-endpoints');
  world.dispose();
});

test('a lock with no host does not supply a connection endpoint pose', async () => {
  const scene = new THREE.Group();
  const host = entity('1:0', wall, [10, 0, 0]);
  const lockRow = entity('2:0', lock);
  lockRow.components.lock = { hasAuth: null, hasCode: null, hasGuestAuth: null, hasGuestCode: null };
  host.components.io = { inputs: [], outputs: [slot(0, '2:0', 0)] };
  const world = new WorldObjects(scene, catalog, new Assets());
  world.setConnectionsVisible(true);
  world.setSnapshot(snapshot([host, lockRow]));
  await tick();
  const lockView = world.entities.find(row => row.entity === '2:0')!;
  assert.equal(lockView.placement, 'withheld');
  assert.equal(lockView.rendered, false);
  assert.equal(world.diagnostics.connectionGeometry.get(world.diagnostics.connections[0].key), 'unavailable');
  assert.ok(world.warnings.some(warning => warning.code === 'io-placement'));
  world.dispose();
});

test('a cleared player transform removes the view-direction line', async () => {
  const scene = new THREE.Group();
  const world = new WorldObjects(scene, catalog, new Assets());
  const person = entity('1:0', player, [5, 0, 0]);
  person.components.player = { steamId: '7', name: 'Alice' };
  person.components.modelState = { waterLevel: null, lookDir: [0, 0, 1], flags: null, poseType: null, velocity: null, ladderType: null };
  world.setSnapshot(snapshot([person]));
  await tick();
  const viewLine = (): THREE.LineSegments | undefined => scene.children.find(child =>
    child instanceof THREE.LineSegments && (child.material as THREE.LineBasicMaterial).color.getHex() === 0x7fd4ff) as THREE.LineSegments | undefined;
  assert.equal(viewLine()?.visible, true, 'the placed player has a view line');

  const cleared = structuredClone(person);
  cleared.components.transform = { position: null, rotation: null, space: 'world', positionSource: null, rotationSource: null, segment: 0, discontinuity: false };
  world.applyDelta(advance(100, { afterSeq: 1, changed: [cleared] }));
  await tick();
  assert.equal(viewLine()?.visible, false, 'the line is removed with the pose');
  world.dispose();
});

function assertWorlds(actual: WorldObjects, expected: WorldObjects): void {
  const project = (row: EntityVisual) => ({
    entity: row.entity,
    name: row.name,
    category: row.category,
    prefabId: row.prefabId,
    position: row.position && [...row.position],
    clanId: row.clanId,
    selected: row.selected,
    proxy: row.proxy,
    rendered: row.rendered,
    rawModel: row.rawModel,
    renderKey: row.renderKey,
    referenceProxy: row.referenceProxy,
    placement: row.placement,
  });
  assert.deepEqual(actual.entities.map(project), expected.entities.map(project), 'entity visuals differ');
  const sortWarnings = (list: { code: string; entity: string | null; message: string; count?: number }[]) =>
    [...list].sort((a, b) => `${a.code}|${a.message}` < `${b.code}|${b.message}` ? -1 : `${a.code}|${a.message}` > `${b.code}|${b.message}` ? 1 : 0);
  assert.deepEqual(
    sortWarnings(actual.warnings.map(w => ({ code: w.code, entity: w.entity, message: w.message, count: w.count }))),
    sortWarnings(expected.warnings.map(w => ({ code: w.code, entity: w.entity, message: w.message, count: w.count }))),
    'warnings differ',
  );
  const sortConnections = (list: readonly { key: string }[]) => [...list].sort((a, b) => a.key < b.key ? -1 : a.key > b.key ? 1 : 0);
  const connections = (world: WorldObjects) => sortConnections(world.diagnostics.connections.map(c => ({
    key: c.key,
    source: c.source,
    target: c.target,
    observations: c.observations.map(o => ({ owner: o.owner, direction: o.direction, origin: o.origin, points: o.points, rawType: o.rawType, colour: o.colour, thickness: o.thickness, inUse: o.inUse })),
  })));
  assert.deepEqual(connections(actual), connections(expected), 'connections differ');
  const geometry = (world: WorldObjects) => sortConnections(world.diagnostics.connections.map(c => ({ key: c.key, value: world.diagnostics.connectionGeometry.get(c.key) })));
  assert.deepEqual(geometry(actual), geometry(expected), 'connection geometry differs');
  assert.equal(actual.diagnostics.usage.instances, expected.diagnostics.usage.instances, 'instance counts differ');
  assert.equal(actual.diagnostics.usage.batches, expected.diagnostics.usage.batches, 'batch counts differ');
  assert.equal(actual.diagnostics.usage.models, expected.diagnostics.usage.models, 'held model counts differ');
  assert.equal(actual.diagnostics.usage.pendingModels, expected.diagnostics.usage.pendingModels, 'pending model counts differ');
}

test('deltas reproduce full snapshots', async () => {
  const wallRow = entity('1:0', wall, [1, 2, 3]);
  const alice = entity('2:0', player, [5, 5, 5]);
  alice.components.player = { steamId: '7', name: 'Alice' };
  alice.components.affiliation = { clanId: '42', teamId: null };
  const inc = new WorldObjects(new THREE.Group(), catalog, new Assets());
  const full = new WorldObjects(new THREE.Group(), catalog, new Assets());
  inc.setSnapshot(snapshot([wallRow, alice]));
  await tick();
  full.setSnapshot(snapshot([wallRow, alice]));
  await tick();
  assertWorlds(inc, full);

  const binspawn = entity('3:0', wall, [20, 0, 0]);
  const aliceToA = moved(alice, [6, 5, 5]);
  const steps: AdvanceDelta[] = [
    advance(100, {
      afterSeq: 3,
      changed: [binspawn, aliceToA],
      endpoints: [{ entity: '2:0', fromMs: 0, toMs: 100, from: alice.components.transform!, to: tform([6, 5, 5]) }],
    }),
    advance(250, {
      afterSeq: 6,
      changed: [moved(alice, [10, 5, 5]), moved(wallRow, [2, 3, 3])],
      endpoints: [
        { entity: '2:0', fromMs: 100, toMs: 250, from: tform([6, 5, 5]), to: tform([10, 5, 5]) },
        { entity: '1:0', fromMs: 0, toMs: 250, from: tform([1, 2, 3]), to: tform([2, 3, 3]) },
      ],
    }),
    advance(400, {
      afterSeq: 9,
      removed: ['3:0'],
      changed: [moved(alice, [12, 5, 5])],
      endpoints: [{ entity: '2:0', fromMs: 250, toMs: 400, from: tform([10, 5, 5]), to: tform([12, 5, 5]) }],
    }),
    advance(600, {
      afterSeq: 12,
      changed: [
        moved(alice, [0, 0, 0], { player: { steamId: '7', name: 'Bob' } }),
        (() => {
          const skinned = moved(wallRow, [2, 3, 3]);
          skinned.components.skin = { id: '10225' };
          return skinned;
        })(),
      ],
      endpoints: [{ entity: '2:0', fromMs: 400, toMs: 600, from: tform([12, 5, 5]), to: tform([0, 0, 0]) }],
    }),
  ];
  const rows = new Map([[wallRow.entity, wallRow], [alice.entity, alice]]);
  for (const delta of steps) {
    for (const row of delta.changed) rows.set(row.entity, row);
    for (const key of delta.removed) rows.delete(key);
    inc.applyDelta(delta);
    await tick();
    full.setSnapshot({ tMs: delta.tMs, afterSeq: delta.afterSeq, entities: [...rows.values()], endpoints: delta.endpoints, chat: [], activity: [] } satisfies Snapshot);
    await tick();
    assertWorlds(inc, full);
  }
  inc.dispose();
  full.dispose();
});

test('special deltas match full snapshots', async () => {
  const host = entity('1:0', wall, [10, 0, 0]);
  host.components.transform!.rotation = [0, 90, 0];
  const child = entity('2:0', wall, [0.45, 0.35, 0.48]);
  child.components.transform!.space = 'parent-local';
  child.components.parent = { networkId: '1', entity: '1:0', bone: 0 };
  const moveInc = new WorldObjects(new THREE.Group(), catalog, new Assets());
  const moveFull = new WorldObjects(new THREE.Group(), catalog, new Assets());
  moveInc.setSnapshot(snapshot([host, child]));
  await tick();
  moveFull.setSnapshot(snapshot([host, child]));
  await tick();
  assertWorlds(moveInc, moveFull);

  const hostMoved = structuredClone(host);
  hostMoved.components.transform = tform([20, 0, 0], [0, 90, 0]);
  moveInc.applyDelta(advance(100, { afterSeq: 1, changed: [hostMoved] }));
  await tick();
  moveFull.setSnapshot({ tMs: 100, afterSeq: 1, entities: [hostMoved, child], endpoints: [], chat: [], activity: [] });
  await tick();
  assertWorlds(moveInc, moveFull);
  assert.ok(moveInc.entities.find(row => row.entity === '2:0')!.position!.every((value, index) => Math.abs(value - [-20.48, 0.35, -0.45][index]) < 1e-6));

  moveInc.applyDelta(advance(200, { afterSeq: 2, removed: ['1:0'] }));
  await tick();
  moveFull.setSnapshot({ tMs: 200, afterSeq: 2, entities: [child], endpoints: [], chat: [], activity: [] });
  await tick();
  assertWorlds(moveInc, moveFull);
  const childView = moveInc.entities.find(row => row.entity === '2:0')!;
  assert.equal(childView.placement, 'withheld');
  assert.equal(childView.rendered, false);
  assert.ok(moveInc.warnings.some(warning => warning.code === 'placement' && warning.message.includes('Parent lifetime')));
  moveInc.dispose();
  moveFull.dispose();

  {
    const a = entity('1:0', wall, [1, 2, 3]);
    const b = entity('2:0', wall, [5, 0, 0]);
    const ioInc = new WorldObjects(new THREE.Group(), catalog, new Assets());
    const ioFull = new WorldObjects(new THREE.Group(), catalog, new Assets());
    ioInc.setSnapshot(snapshot([a, b]));
    await tick();
    ioFull.setSnapshot(snapshot([a, b]));
    await tick();
    assertWorlds(ioInc, ioFull);
    const connected = structuredClone(a);
    connected.components.io = { inputs: [], outputs: [slot(0, '2:0', 1)] };
    ioInc.applyDelta(advance(10, { afterSeq: 1, changed: [connected] }));
    await tick();
    ioFull.setSnapshot({ tMs: 10, afterSeq: 1, entities: [connected, b], endpoints: [], chat: [], activity: [] });
    await tick();
    assertWorlds(ioInc, ioFull);
    assert.equal(ioInc.diagnostics.connections.length, 1);
    assert.equal(ioInc.diagnostics.connections[0].observations.length, 1);
    assert.equal(ioInc.diagnostics.connectionGeometry.get(ioInc.diagnostics.connections[0].key), 'derived-entity-endpoints');

    const plain = structuredClone(a);
    ioInc.applyDelta(advance(20, { afterSeq: 2, changed: [plain] }));
    await tick();
    ioFull.setSnapshot({ tMs: 20, afterSeq: 2, entities: [plain, b], endpoints: [], chat: [], activity: [] });
    await tick();
    assertWorlds(ioInc, ioFull);
    assert.equal(ioInc.diagnostics.connections.length, 0);

    const reconnected = structuredClone(a);
    reconnected.components.io = { inputs: [], outputs: [slot(0, '2:0', 1)] };
    ioInc.applyDelta(advance(30, { afterSeq: 3, changed: [reconnected] }));
    await tick();
    ioInc.applyDelta(advance(40, { afterSeq: 4, removed: ['1:0'] }));
    await tick();
    assert.equal(ioInc.diagnostics.connections.length, 0);
    assert.equal(ioInc.entities.find(row => row.entity === '1:0'), undefined);
    ioInc.dispose();
    ioFull.dispose();
  }
});

test('unverified binding matches warn, and non-building unique-name matches still draw', async () => {
  const unverified: AssetCatalog = {
    ...catalog,
    bindings: { ...catalog.bindings, [`${wall}:wood`]: { model: 'wood', match: 'unique-name' } },
  };
  const assets = new Assets();
  const world = new WorldObjects(new THREE.Group(), unverified, assets);
  world.setSnapshot(snapshot([entity()]));
  await tick();
  assert.equal(world.entities[0].referenceProxy, false);
  assert.equal(world.entities[0].proxy, true);
  assert.deepEqual(assets.acquired, []);
  assert.ok(world.warnings.some(warning => warning.code === 'proxy' && warning.entity === '1:0'));
  world.dispose();

  // A non-building row has no reference-proxy rule, so it warns about the
  // single-file name match and still draws the model after it loads.
  const storage = 2820000001;
  const deployable: AssetCatalog = {
    ...catalog,
    prefabs: { ...catalog.prefabs, [storage]: { name: 'storage', path: 'assets/prefabs/deployable/storage/storage.prefab', category: 'deployable', kind: 'none' } },
    bindings: { ...catalog.bindings, [`${storage}:default`]: { model: 'wood', match: 'unique-name' } },
  };
  const named = new WorldObjects(new THREE.Group(), deployable, new Assets());
  named.setSnapshot(snapshot([entity('1:0', storage)]));
  await tick();
  assert.ok(named.warnings.some(warning => warning.code === 'asset-match' && warning.entity === '1:0'));
  named.dispose();
});

test('hide toggles drop a category from the batches and restore it', async () => {
  const storage = 2820000001;
  const doorPrefab = 2820000002;
  const withExtras: AssetCatalog = {
    ...catalog,
    prefabs: {
      ...catalog.prefabs,
      [storage]: { name: 'storage', path: 'assets/prefabs/deployable/storage/storage.prefab', category: 'deployable', kind: 'none' },
      [doorPrefab]: { name: 'door.hinged.wood', path: 'assets/prefabs/building/door.hinged/door.hinged.wood.prefab', category: 'building', kind: 'door' },
    },
    bindings: {
      ...catalog.bindings,
      [`${storage}:default`]: { model: 'wood', match: 'prefab-path' },
      [`${doorPrefab}:wood`]: { model: 'wood', match: 'template-match' },
      [`${doorPrefab}:default`]: { model: 'wood', match: 'template-match' },
    },
  };
  const world = new WorldObjects(new THREE.Group(), withExtras, new Assets());
  const building = entity('1:0', wall);
  const person = entity('2:0', player);
  person.components.player = { steamId: '7', name: 'Alice' };
  const door = entity('3:0', doorPrefab);
  const box = entity('4:0', storage);
  const unknown = entity('5:0', 0x7fffffff);
  world.setSnapshot(snapshot([building, person, door, box, unknown]));
  await tick();
  assert.equal(world.entities.length, 5);
  assert.equal(world.diagnostics.usage.instances, 5);

  const toggle = async (set: (show: boolean) => void, off: number): Promise<void> => {
    set(false);
    await tick();
    assert.equal(world.diagnostics.usage.instances, off);
    assert.equal(world.entities.length, 5, 'hidden rows keep their tracked visual state');
    set(true);
    await tick();
    assert.equal(world.diagnostics.usage.instances, 5);
  };

  await toggle(show => world.setBuildingsVisible(show), 3); // the wall and the hinged door
  await toggle(show => world.setPlayersVisible(show), 4);
  await toggle(show => world.setDoorsVisible(show), 4);
  await toggle(show => world.setDeployablesVisible(show), 4);
  await toggle(show => world.setPrefabsVisible(show), 4);

  world.setDoorsVisible(false);
  assert.equal(world.isHidden(doorPrefab, 'building'), true, 'labels read the same door toggle as the batches');
  assert.equal(world.isHidden(wall, 'building'), false);
  world.dispose();
});

test('a full snapshot drops the render keys of rows that left', async () => {
  const doorPrefab = 2820000002;
  const withDoor: AssetCatalog = {
    ...catalog,
    prefabs: {
      ...catalog.prefabs,
      [doorPrefab]: { name: 'door.hinged.wood', path: 'assets/prefabs/building/door.hinged/door.hinged.wood.prefab', category: 'building', kind: 'door' },
    },
    bindings: {
      ...catalog.bindings,
      [`${doorPrefab}:wood`]: { model: 'wood', match: 'template-match' },
      [`${doorPrefab}:default`]: { model: 'wood', match: 'template-match' },
    },
  };
  const assets = new Assets();
  const world = new WorldObjects(new THREE.Group(), withDoor, assets);
  world.setDoorsVisible(false);
  const door = entity('1:0', doorPrefab);
  const building = entity('2:0', wall);
  world.setSnapshot(snapshot([door, building]));
  await tick();
  assert.equal(assets.usage.models, 1, 'the hidden door keeps the shared model');

  // The hidden door leaves the snapshot; the visible wall still uses the model.
  world.setSnapshot(snapshot([building]));
  await tick();
  world.applyDelta(advance(100, { afterSeq: 1, removed: ['2:0'] }));
  await tick();
  assert.equal(assets.usage.models, 0, 'the leftover hidden key must not keep the model');
  world.dispose();
});

test('the visibility controller maps each toggle to its rows', () => {
  const controller = new VisibilityController(catalog);
  const view = (category: EntityVisual['category'], prefabId: number | null = null): EntityVisual =>
    ({ category, prefabId } as EntityVisual);
  assert.equal(controller.isHidden(null, 'player'), false);
  assert.equal(controller.set('players', false), true);
  assert.equal(controller.set('players', false), false, 'a repeated value reports no change');
  assert.equal(controller.playersVisible, false);
  assert.equal(controller.isHidden(null, 'player'), true);
  assert.equal(controller.isHidden(null, 'building'), false);
  assert.equal(controller.belongs('buildings')(view('building')), true);
  assert.equal(controller.belongs('buildings')(view('deployable')), false);
  assert.equal(controller.belongs('prefabs')(view('unknown')), true);
});

test('an empty parent index entry is dropped when the child leaves', async () => {
  const host = entity('1:0', wall, [10, 0, 0]);
  const child = entity('2:0', wall, [0.5, 0, 0]);
  child.components.transform!.space = 'parent-local';
  child.components.parent = { networkId: '1', entity: '1:0', bone: 0 };
  const world = new WorldObjects(new THREE.Group(), catalog, new Assets());
  world.setSnapshot(snapshot([host, child]));
  await tick();
  world.applyDelta(advance(100, { afterSeq: 1, removed: ['2:0'] }));
  await tick();
  const children = (world as unknown as { diff: { childrenIndex: Map<string, Set<string>> } }).diff.childrenIndex;
  assert.equal(children.has('1:0'), false);
  world.dispose();
});

test('a model or selection refresh ends in the same state as a full pass', async () => {
  const host = entity('1:0', wall, [10, 0, 0]);
  const lockRow = entity('2:0', lock);
  lockRow.components.transform = { ...lockRow.components.transform!, position: null, rotation: null, positionSource: null, rotationSource: null };
  lockRow.components.lock = { hasAuth: null, hasCode: null, hasGuestAuth: null, hasGuestCode: null };
  lockRow.components.parent = { networkId: '1', entity: '1:0', bone: 0 };
  lockRow.components.io = { inputs: [], outputs: [slot(0, '1:0', 1)] };
  const lost = entity('3:0', wall);
  lost.components.transform = { ...lost.components.transform!, position: null };
  lost.components.io = { inputs: [], outputs: [{ ...slot(0, '1:0', 1), connectedToSlot: null }] };
  const person = entity('4:0', player, [5, 0, 5]);
  person.components.player = { steamId: '76561190000000001', name: 'A' } as EntityState['components']['player'];
  const rows = [lockRow, host, lost, person];

  const refreshed = new WorldObjects(new THREE.Group(), catalog, new Assets());
  refreshed.setSnapshot(snapshot(rows));
  const before = refreshed.getVisual('2:0')!.position;
  await tick();
  assert.notDeepEqual(refreshed.getVisual('2:0')!.position, before, 'the lock follows the bounds of the loaded host model');
  refreshed.setClanColors(true);
  for (const key of ['1:0', '4:0', '3:0', 'gone', '3:0']) refreshed.setSelection(key);

  const full = new WorldObjects(new THREE.Group(), catalog, new Assets());
  full.setSnapshot(snapshot(rows));
  await tick();
  full.setClanColors(true);
  full.setSelection('3:0');
  full.setSnapshot(snapshot(rows));
  assertWorlds(refreshed, full);
  refreshed.dispose();
  full.dispose();
});

test('a snapshot over an existing world equals a fresh world', async () => {
  const pipe = (key: string, target: string): EntityState => {
    const row = entity(key, wall, [Number(key.split(':')[0]), 2, 3]);
    row.components.io = { inputs: [], outputs: [slot(0, target, 1)] };
    return row;
  };
  const child = entity('5:0', wall, [1, 0, 0]);
  child.components.transform = tform([1, 0, 0], [0, 30, 0], 'parent-local');
  child.components.parent = { networkId: '2', entity: '2:0', bone: 0 };
  const rows = [entity('1:0', wall), entity('2:0', wall, [9, 0, 0]), pipe('3:0', '1:0'), pipe('4:0', '2:0'), child, entity('6:0', player, [5, 0, 5]), entity('7:0', npc)];
  const visible = structuredClone(rows[6]);
  visible.components.network.prefabId = wall;
  const cases: [string, EntityState[]][] = [
    ['nothing changed', rows],
    ['one parent moved', [rows[0], moved(rows[1], [20, 0, 0]), ...rows.slice(2)]],
    ['rows left', rows.filter((_, i) => i !== 1 && i !== 3)],
    ['a row came first', [entity('9:0', wall, [7, 7, 7]), ...rows]],
    ['the order changed', [...rows].reverse()],
    ['an excluded row became visible', [...rows.slice(0, 6), visible]],
    ['everything changed', rows.map(row => moved(row, [50, 1, 1]))],
    ['nothing is left', []],
  ];
  for (const [name, next] of cases) {
    const reused = new WorldObjects(new THREE.Group(), catalog, new Assets());
    reused.setSnapshot(snapshot(rows));
    await tick();
    reused.setSnapshot({ ...snapshot(structuredClone(next)), tMs: 5000 });
    const fresh = new WorldObjects(new THREE.Group(), catalog, new Assets());
    fresh.setSnapshot({ ...snapshot(structuredClone(next)), tMs: 5000 });
    await tick();
    assert.doesNotThrow(() => assertWorlds(reused, fresh), name);
    // Later deltas must build on the same rows and order.
    const delta = advance(6000, { changed: [entity('8:0', wall, [4, 4, 4])], removed: ['3:0'] });
    reused.applyDelta(structuredClone(delta));
    fresh.applyDelta(structuredClone(delta));
    await tick();
    assert.doesNotThrow(() => assertWorlds(reused, fresh), `${name}, then a delta`);
    reused.dispose();
    fresh.dispose();
  }
});

test('a model that arrives while its rows are hidden shows without a proxy later', async () => {
  const parent = new THREE.Group();
  const world = new WorldObjects(parent, catalog, new Assets());
  world.setSnapshot(snapshot([entity('1:0'), entity('2:0', wall, [4, 0, 0])]));
  world.setBuildingsVisible(false);
  await tick();
  assert.equal(world.diagnostics.usage.instances, 0);
  assert.ok(!world.warnings.some(warning => warning.code === 'asset-loading'));
  world.setBuildingsVisible(true);
  assert.equal(world.diagnostics.usage.instances, 2, 'two walls and no proxy box');
  world.dispose();
});
