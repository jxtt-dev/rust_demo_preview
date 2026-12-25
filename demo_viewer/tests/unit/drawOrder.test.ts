import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { compareBlended, compareOpaque, contentOrder, setDrawOrder } from '../../src/scene/drawOrder.ts';

type Item = Parameters<typeof compareOpaque>[0];
let id = 0;

/** A material and geometry created in the given order, as a load would do it. */
function item(content: string, material: THREE.Material, z = 0, renderOrder = 0): Item & { content: string } {
  const geometry = new THREE.BufferGeometry();
  setDrawOrder(geometry, content);
  return { content, groupOrder: 0, renderOrder, z, id: id++, material, geometry: geometry as THREE.RenderItem['geometry'] };
}

function material(content: string): THREE.Material {
  const made = new THREE.MeshBasicMaterial();
  setDrawOrder(made, content);
  return made;
}

test('the draw order does not depend on the order of loading', () => {
  const names = ['wall', 'floor', 'door', 'roof', 'box'];
  for (const compare of [compareOpaque, compareBlended]) {
    const drawn = [names, [...names].reverse()].map(loaded => {
      const materials = new Map(loaded.map(name => [name.length, material(`m${name.length}`)]));
      return loaded.map(name => item(name, materials.get(name.length)!)).sort(compare).map(entry => entry.content);
    });
    assert.deepEqual(drawn[0], drawn[1]);
  }
});

test('the render order and the depth come before the content', () => {
  const shared = material('m');
  const list = [item('late', shared, 0, 1), item('far', shared, 5), item('near', shared, 1)];
  assert.deepEqual([...list].sort(compareOpaque).map(entry => entry.content), ['near', 'far', 'late']);
  assert.deepEqual([...list].sort(compareBlended).map(entry => entry.content), ['far', 'near', 'late']);
});

test('equal text gives equal numbers', () => {
  assert.equal(contentOrder('models/wall.glb#0'), contentOrder('models/wall.glb#0'));
  assert.notEqual(contentOrder('models/wall.glb#0'), contentOrder('models/wall.glb#1'));
});
