import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { ASSET_SOURCE_REVISION } from '../../src/scene/assets.ts';
import { FIXED_SET, applyModelFixes } from '../../src/scene/modelFixes.ts';

/** A model whose named node sits below a moved parent. */
function model(name: string): { root: THREE.Group; node: THREE.Mesh } {
  const root = new THREE.Group();
  const parent = new THREE.Group();
  parent.position.set(0, 5, 0);
  const node = new THREE.Mesh(new THREE.BoxGeometry());
  node.name = name;
  node.scale.setScalar(100);
  parent.add(node);
  root.add(parent);
  return { root, node };
}

const placed = (node: THREE.Object3D): number[] => {
  node.updateWorldMatrix(true, false);
  return new THREE.Vector3(1, 2, 3).applyMatrix4(node.matrixWorld).toArray().map(v => Math.round(v * 1000) / 1000);
};

test('listed models get their node placed in the root frame', () => {
  const trike = model('trike_body_lod0');
  applyModelFixes(trike.root, 'models/494242bdeae9/Content/Vehicles/Bikes/pedaltrike.glb');
  assert.deepEqual(placed(trike.node), [1, 2, 3]);

  const lift = model('LOD0');
  applyModelFixes(lift.root, 'models/494242bdeae9/prefabs/Deployable/Modular Car Lift/electrical.modularcarlift.deployed.glb');
  assert.deepEqual(placed(lift.node), [3, 2, -1]);

  const glasses = model('Sunglasses_LOD0');
  applyModelFixes(glasses.root, 'models/494242bdeae9/prefabs/Misc/Summer_DLC/Sunglasses/skins03/sunglasses03.gold.glb');
  assert.deepEqual(placed(glasses.node), [0.002, 0.004, 0.006]);

  const snow = model('snow_area');
  applyModelFixes(snow.root, 'models/494242bdeae9/prefabs/Misc/XMas/snow_machine/Models/snowmachine.glb');
  assert.equal(snow.node.parent, null);
});

test('other models keep their nodes', () => {
  for (const [name, url] of [
    ['trike_body_lod0', 'models/494242bdeae9/Content/Vehicles/Bikes/pedalbike.glb'],
    // The same model from another set or source.
    ['trike_body_lod0', 'models/1/Content/Vehicles/Bikes/pedaltrike.glb'],
    ['LOD0', 'models/494242bdeae9/prefabs/Deployable/Bear Trap/beartrap.glb'],
    ['sunglasses_blocky_LOD0', 'models/494242bdeae9/prefabs/Misc/Twitch/Blocky_sunglasses/sunglasses_blocky.glb'],
  ]) {
    const { root, node } = model(name);
    applyModelFixes(root, url);
    assert.deepEqual(placed(node), [100, 205, 300]);
  }
});

test('the fixes belong to the model set that the viewer downloads', () => {
  assert.equal(FIXED_SET, `models/${ASSET_SOURCE_REVISION.slice(0, 12)}/`);
});
