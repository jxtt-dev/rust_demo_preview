import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { DEFAULT_DECOR_DISTANCE, DecorObjects } from '../../src/scene/decorObjects.ts';
import type { AssetCatalog, AssetLibrary } from '../../src/scene/assets.ts';
import { Assets, model, tick } from './sceneFixtures.ts';
import type { DecorPlacement } from '../../src/replay/types.ts';

const CLIFF = 1657861052;
const CLIFF_MODEL = 'assets/bundled/prefabs/autospawn/decor/cliff_hills/cliff_hills_large_a.glb';

const catalog: AssetCatalog = {
  version: 1, revision: 'synthetic', prefabRevision: 'synthetic', source: { url: 'https://example.test', revision: 'synthetic' },
  gradeTokens: {}, skinTokens: {},
  prefabs: { [CLIFF]: { name: 'cliff_hills_large_a', path: 'assets/bundled/prefabs/autospawn/decor/cliff_hills/cliff_hills_large_a.prefab', category: 'excluded', kind: 'decor' } },
  models: { [CLIFF_MODEL]: model },
  bindings: { [`${CLIFF}:default`]: { model: CLIFF_MODEL, match: 'decor-prefab-path' } },
};

const placement = (prefabId: number, position: [number, number, number]): DecorPlacement =>
  ({ prefabId, position, rotation: [0, 0, 0], scale: [1, 1, 1] });

test('decor renders inside the distance and hides outside it', async () => {
  const assets = new Assets();
  const decor = new DecorObjects(new THREE.Group(), catalog, assets);
  decor.setPlacements([placement(CLIFF, [100, 5, 0])]);
  await tick();
  // Native +X mirrors to renderer -X, so the anchor sits at (-100, 5, 0).
  decor.update(new THREE.Vector3(-100, 5, 0));
  assert.equal(decor.inRangeCount, 1);
  decor.update(new THREE.Vector3(1900, 5, 0));
  assert.equal(decor.inRangeCount, 0);
  decor.setMaxDistance(2000);
  decor.update(new THREE.Vector3(1900, 5, 0));
  assert.equal(decor.inRangeCount, 1);
  decor.setMaxDistance(0);
  decor.update(new THREE.Vector3(1900, 5, 0));
  assert.equal(decor.inRangeCount, 0);
  decor.dispose();
});

test('decor batch membership follows the camera and the disposal order', async () => {
  const parent = new THREE.Group();
  const assets = new Assets();
  const decor = new DecorObjects(parent, catalog, assets);
  decor.setPlacements([placement(CLIFF, [0, 0, 0])]);
  await tick();
  assert.equal(assets.acquired.length, 1, 'the listed model loads once');
  decor.update(new THREE.Vector3(0, 0, 0));
  assert.equal(parent.children.length, 1, 'one instanced mesh is added');
  const mesh = parent.children[0] as THREE.InstancedMesh;
  assert.equal(mesh.count, 1);
  decor.update(new THREE.Vector3(1900, 0, 0));
  assert.equal(mesh.count, 0, 'the instance leaves the batch outside the distance');
  decor.update(new THREE.Vector3(0, 0, 0));
  assert.equal(mesh.count, 1);
  decor.dispose();
  assert.equal(parent.children.length, 0, 'dispose removes the mesh');
  assert.equal(assets.usage.models, 0, 'dispose releases the shared model');
});

test('decor re-tests membership only after the camera moves far enough', async () => {
  const decor = new DecorObjects(new THREE.Group(), catalog, new Assets());
  decor.setPlacements([placement(CLIFF, [10, 0, 0])]);
  await tick();
  decor.update(new THREE.Vector3(-10, 0, 0));
  assert.equal(decor.inRangeCount, 1);
  // A sub-metre move keeps the previous membership.
  decor.update(new THREE.Vector3(-10.5, 0, 0));
  assert.equal(decor.inRangeCount, 1);
  decor.setMaxDistance(0);
  decor.update(new THREE.Vector3(100, 0, 0));
  assert.equal(decor.inRangeCount, 0, 'a distance change re-tests immediately');
  decor.dispose();
});

test('a failed decor load is reported', async () => {
  const failing = { acquire: async () => { throw new Error('model download failed'); } } as unknown as Pick<AssetLibrary, 'acquire'>;
  const decor = new DecorObjects(new THREE.Group(), catalog, failing);
  decor.setPlacements([placement(CLIFF, [0, 0, 0])]);
  await tick();
  await tick();
  assert.equal(decor.loadErrors.length, 1);
  assert.match(decor.loadErrors[0], /model download failed/);
  decor.dispose();
});

test('unbound and unlisted decor models never load', async () => {
  const assets = new Assets();
  const decor = new DecorObjects(new THREE.Group(), catalog, assets);
  const listed: AssetCatalog = {
    ...catalog,
    bindings: { ...catalog.bindings, '999:default': { model: 'models/evil.glb', match: 'decor-prefab-path' } },
  };
  const other = new DecorObjects(new THREE.Group(), listed, assets);
  other.setPlacements([placement(999, [0, 0, 0]), placement(424242, [0, 0, 0]), placement(CLIFF, [10, 0, 0])]);
  await tick();
  assert.deepEqual(assets.acquired, [CLIFF_MODEL]);
  other.update(new THREE.Vector3(-10, 0, 0));
  assert.equal(other.inRangeCount, 1);
  decor.dispose();
  other.dispose();
});

test('decor distance clamps to 0..2000 and ignores nonfinite values', () => {
  const decor = new DecorObjects(new THREE.Group(), catalog, new Assets());
  assert.equal(DEFAULT_DECOR_DISTANCE, 800);
  decor.setMaxDistance(5000);
  decor.setPlacements([placement(CLIFF, [1500, 0, 0])]);
  decor.update(new THREE.Vector3(0, 0, 0));
  assert.equal(decor.inRangeCount, 1);
  decor.setMaxDistance(-5);
  decor.update(new THREE.Vector3(0, 0, 0));
  assert.equal(decor.inRangeCount, 0);
  decor.setMaxDistance(NaN);
  decor.update(new THREE.Vector3(0, 0, 0));
  assert.equal(decor.inRangeCount, 0, 'a non-finite value leaves the distance unchanged');
  decor.dispose();
});
