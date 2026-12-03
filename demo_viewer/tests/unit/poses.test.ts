import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { lockSocketPose, nativeQuaternion, rendererMatrix, resolvePoses } from '../../src/scene/poses.ts';
import { Assets, bounds, catalog, entity, lock, player, snapshot, tick, wall } from './sceneFixtures.ts';
import { WorldObjects } from '../../src/scene/worldObjects.ts';
import type { Vec3 } from '../../src/replay/types.ts';

test('renderer basis mirrors one X axis', () => {
  const native = new THREE.Matrix4().compose(new THREE.Vector3(2, 3, 7), nativeQuaternion([0, 90, 0]), new THREE.Vector3(1, 1, 1));
  const rendered = rendererMatrix(native);
  assert.deepEqual(new THREE.Vector3().setFromMatrixPosition(rendered).toArray(), [-2, 3, 7]);
  assert.ok(new THREE.Vector3(0, 0, -1).transformDirection(rendered).distanceTo(new THREE.Vector3(1, 0, 0)) < 1e-10);
  assert.ok(Math.abs(rendered.determinant() - 1) < 1e-10);
});

test('poses fold parents and withhold invalid placement', () => {
  const parent = entity('1:0', wall, [10, 0, 0]);
  parent.components.transform!.rotation = [0, 90, 0];
  const child = entity('2:0', lock, [0, 0, 2]);
  child.components.transform!.space = 'parent-local';
  child.components.parent = { networkId: '1', entity: '1:0', bone: null };
  const missing = structuredClone(child);
  missing.entity = '3:0';
  missing.components.parent!.entity = null;
  const noPosition = entity('4:0', lock);
  noPosition.components.transform!.position = null;
  noPosition.components.lock = { hasAuth: null, hasCode: null, hasGuestAuth: null, hasGuestCode: null };
  const cycle = entity('5:0');
  cycle.components.transform!.space = 'parent-local';
  cycle.components.parent = { networkId: '5', entity: '5:0', bone: null };
  const unverified = entity('6:0', wall, [2, 3, 4]);
  unverified.components.transform!.space = 'unverified';
  const localChild = entity('7:0', lock, [1, 2, 3]);
  localChild.components.transform!.space = 'unverified';
  localChild.components.parent = { networkId: '1', entity: '1:0', bone: 7 };
  const warnings: string[] = [];
  const poses = resolvePoses(snapshot([parent, child, missing, noPosition, cycle, unverified, localChild]), (_, key) => warnings.push(key));
  const position = new THREE.Vector3().setFromMatrixPosition(poses.get('2:0')!.matrix);
  assert.ok(position.distanceTo(new THREE.Vector3(12, 0, 0)) < 1e-10);
  assert.equal(poses.size, 4);
  assert.ok(warnings.includes('3:0'));
  assert.ok(warnings.includes('4:0'));
  assert.ok(warnings.includes('5:0'));
  assert.ok(!warnings.includes('7:0'));
  assert.deepEqual(new THREE.Vector3().setFromMatrixPosition(poses.get('6:0')!.matrix).toArray(), [2, 3, 4]);
  assert.equal(poses.get('6:0')!.spaceUnverified, true);
  assert.equal(poses.get('2:0')!.spaceUnverified, false);
  const folded = new THREE.Vector3().setFromMatrixPosition(poses.get('7:0')!.matrix);
  assert.ok(folded.distanceTo(new THREE.Vector3(13, 2, -1)) < 1e-10);
  assert.equal(poses.get('7:0')!.composed, true);
  child.components.parent!.bone = 0;
  assert.equal(resolvePoses(snapshot([parent, child]), () => {}).has('2:0'), true);
});

test('lockSocketPose puts a lock on the thin host face, at the bounds middle', () => {
  const socket = lockSocketPose(new THREE.Matrix4().makeTranslation(4, 0, 0), bounds);
  // Bounds are 4 m wide in X and 1 m deep in Z: the thin Z face wins.
  assert.ok(new THREE.Vector3().setFromMatrixPosition(socket).distanceTo(new THREE.Vector3(4, 1, 1)) < 1e-10);
});

test('a placed lock uses the host pose surface, not its own world position', async () => {
  const world = new WorldObjects(new THREE.Group(), catalog, new Assets());
  const host = entity('1:0', wall, [10, 0, 0]);
  host.components.transform!.rotation = [0, 90, 0];
  // The lock records its own world position; the host socket still wins.
  const lockEntity = entity('2:0', lock, [50, 60, 70]);
  lockEntity.components.transform!.space = 'world';
  lockEntity.components.lock = { hasAuth: null, hasCode: null, hasGuestAuth: null, hasGuestCode: null };
  lockEntity.components.parent = { networkId: '1', entity: '1:0', bone: 398780380 };
  world.setSnapshot(snapshot([host, lockEntity]));
  await tick();
  const lockView = world.entities.find(row => row.entity === '2:0')!;
  assert.ok(lockView.position!.every((value, index) => Math.abs(value - [-11, 1, 0][index]) < 1e-6));
  assert.equal(lockView.placement, 'derived-parent');
  assert.equal(lockView.rendered, true);
  assert.equal(lockView.proxy, false);
  assert.ok(world.warnings.some(warning => warning.code === 'placement-derived'));
  world.dispose();
});

const unplaced = (key: string, prefab: number) => {
  const row = entity(key, prefab);
  row.components.transform = { ...row.components.transform!, position: null, rotation: null, positionSource: null, rotationSource: null };
  return row;
};

test('a position-less entity is withheld from drawing and kept in the entity list', async () => {
  const assets = new Assets();
  const world = new WorldObjects(new THREE.Group(), catalog, assets);
  world.setSnapshot(snapshot([unplaced('1:0', wall)]));
  await tick();
  const view = world.entities.find(row => row.entity === '1:0')!;
  assert.equal(view.position, null);
  assert.equal(view.rendered, false);
  assert.equal(view.placement, 'withheld');
  assert.deepEqual(assets.acquired, []);
  assert.ok(world.warnings.some(warning => warning.entity === '1:0' && warning.code === 'placement'));
  world.dispose();

  const placed = new Assets();
  const control = new WorldObjects(new THREE.Group(), catalog, placed);
  control.setSnapshot(snapshot([entity('1:0', wall, [1, 2, 3])]));
  await tick();
  assert.equal(control.entities.find(row => row.entity === '1:0')!.rendered, true);
  assert.ok(placed.acquired.length > 0);
  control.dispose();
});

test('a partially null position is withheld from drawing and kept in the entity list', async () => {
  const assets = new Assets();
  const world = new WorldObjects(new THREE.Group(), catalog, assets);
  const row = entity('1:0', wall);
  row.components.transform!.position = [1, null, 3];
  world.setSnapshot(snapshot([row]));
  await tick();
  const view = world.entities.find(candidate => candidate.entity === '1:0')!;
  assert.equal(view.position, null);
  assert.equal(view.rendered, false);
  assert.equal(view.placement, 'withheld');
  assert.equal(world.entities.length, 1);
  assert.deepEqual(assets.acquired, []);
  assert.equal(world.diagnostics.usage.instances, 0);
  assert.ok(world.warnings.some(warning => warning.entity === '1:0' && warning.code === 'placement'));
  assert.equal(resolvePoses(snapshot([row]), () => {}).has('1:0'), false);
  world.dispose();
});

test('a partially null rotation is unknown and uses the proxy fallback', async () => {
  const row = entity('1:0', wall, [1, 2, 3]);
  row.components.transform!.rotation = [null, 90, null];
  const pose = resolvePoses(snapshot([row]), () => {}).get('1:0')!;
  assert.equal(pose.rotationKnown, false);
  assert.deepEqual(new THREE.Vector3().setFromMatrixPosition(pose.matrix).toArray(), [1, 2, 3]);

  const world = new WorldObjects(new THREE.Group(), catalog, new Assets());
  world.setSnapshot(snapshot([row]));
  await tick();
  const view = world.entities.find(candidate => candidate.entity === '1:0')!;
  assert.equal(view.rendered, true);
  assert.equal(view.proxy, true);
  assert.ok(world.warnings.some(warning => warning.entity === '1:0' && warning.code === 'proxy' && warning.message === 'Model rotation is unknown.'));
  assert.ok(view.position && Math.abs(view.position[0] + 1) < 1e-10);

  const avatar = entity('2:0', player, [4, 5, 6]);
  avatar.components.player = { steamId: '7', name: 'P' };
  avatar.components.transform!.rotation = [null, 0, null];
  world.setSnapshot(snapshot([row, avatar]));
  await tick();
  assert.ok(world.warnings.some(warning => warning.code === 'rotation-unknown' && warning.entity === '2:0'));
  world.dispose();
});

test('a position-less lock inherits the host pose', () => {
  const host = entity('1:0', wall, [10, 0, 0]);
  const lockChild = unplaced('3:0', lock);
  lockChild.components.lock = { hasAuth: null, hasCode: null, hasGuestAuth: null, hasGuestCode: null };
  lockChild.components.parent = { networkId: '1', entity: '1:0', bone: 0 };
  const warnings: string[] = [];
  const poses = resolvePoses(snapshot([host, lockChild]), (_, key) => warnings.push(key));
  const lockPosition = new THREE.Vector3().setFromMatrixPosition(poses.get('3:0')!.matrix);
  assert.ok(lockPosition.distanceTo(new THREE.Vector3(10, 0, 0)) < 1e-10);
  assert.deepEqual(warnings, []);
});

test('a lock with a pose but no parent is withheld', async () => {
  const lockRow = entity('2:0', lock, [5, 6, 7]);
  lockRow.components.lock = { hasAuth: null, hasCode: null, hasGuestAuth: null, hasGuestCode: null };
  const world = new WorldObjects(new THREE.Group(), catalog, new Assets());
  world.setSnapshot(snapshot([lockRow]));
  await tick();
  const view = world.entities.find(row => row.entity === '2:0')!;
  assert.equal(view.placement, 'withheld');
  assert.equal(view.rendered, false);
  assert.ok(world.warnings.some(warning => warning.entity === '2:0' && warning.code === 'placement'));
  world.dispose();
});

test('interpolation is render-only and bounded', () => {
  const row = entity();
  const sample = snapshot([row]);
  const before = structuredClone(sample);
  sample.tMs = 50;
  sample.endpoints = [{ entity: row.entity, fromMs: 0, toMs: 100, from: row.components.transform!, to: { ...row.components.transform!, position: [3, 2, 3], rotation: [0, 90, 0] } }];
  const poses = resolvePoses(sample, () => {});
  assert.equal(new THREE.Vector3().setFromMatrixPosition(poses.get(row.entity)!.matrix).x, 2);
  assert.deepEqual(row, before.entities[0]);
  sample.endpoints[0].to.discontinuity = true;
  assert.equal(new THREE.Vector3().setFromMatrixPosition(resolvePoses(sample, () => {}).get(row.entity)!.matrix).x, 1);
});

test('interpolated endpoint rotations count as known', () => {
  const row = entity('1:0', wall, [1, 0, 0]);
  row.components.transform!.rotation = null;
  const sample = snapshot([row]);
  sample.tMs = 50;
  const from = { ...row.components.transform!, rotation: [0, 0, 0] as Vec3 };
  const to = { ...row.components.transform!, position: [3, 0, 0] as Vec3, rotation: [0, 90, 0] as Vec3 };
  sample.endpoints = [{ entity: row.entity, fromMs: 0, toMs: 100, from, to }];
  const pose = resolvePoses(sample, () => {}).get('1:0')!;
  assert.equal(pose.rotationKnown, true);
});
