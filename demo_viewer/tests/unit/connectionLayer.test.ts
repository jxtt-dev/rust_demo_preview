import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { ConnectionLayer } from '../../src/scene/connectionLayer.ts';
import type { IOSlot } from '../../src/replay/types.ts';
import { entity, wall } from './sceneFixtures.ts';

function slot(index: number, connectedEntity: string, connectedToSlot: number): IOSlot {
  return {
    slot: index, niceName: null, rawType: 3, connectedId: connectedEntity.split(':')[0], connectedEntity, connectedToSlot,
    inUse: true, colour: 4, thickness: 0.05, origin: [0, 0, 0], points: [[1, 2, 3, 99]],
  };
}

test('the connection layer lists registry links and their endpoint geometry', () => {
  const group = new THREE.Group();
  const layer = new ConnectionLayer(group);
  const source = entity('1:0', wall, [1, 0, 0]);
  source.components.io = { inputs: [], outputs: [slot(0, '2:0', 1)] };
  const target = entity('2:0', wall, [4, 0, 0]);

  layer.add(source.entity, source);
  layer.add(target.entity, target);
  layer.rebuild();

  assert.equal(layer.connections.length, 1);
  assert.deepEqual([...layer.endpoints].sort(), ['1:0', '2:0']);
  assert.equal(layer.has('1:0'), true);

  layer.lay(new Map(), new Map(), () => false);
  assert.equal(layer.geometry.get(layer.connections[0].key), 'unavailable');

  layer.lay(new Map([
    ['1:0', new THREE.Matrix4()],
    ['2:0', new THREE.Matrix4()],
  ]), new Map(), () => false);
  assert.equal(layer.geometry.get(layer.connections[0].key), 'derived-entity-endpoints');

  const pose = { matrix: new THREE.Matrix4(), rotationKnown: true, spaceUnverified: false, composed: false };
  layer.lay(new Map([['1:0', new THREE.Matrix4()]]), new Map([['2:0', pose]]), key => key === '2:0');
  assert.equal(layer.geometry.get(layer.connections[0].key), 'unavailable', 'a row with a visual does not fall back to its pose');
  layer.lay(new Map([['1:0', new THREE.Matrix4()]]), new Map([['2:0', pose]]), () => false);
  assert.equal(layer.geometry.get(layer.connections[0].key), 'derived-entity-endpoints', 'a row with no visual uses its pose');

  layer.remove('1:0');
  layer.rebuild();
  assert.equal(layer.connections.length, 0);
  layer.dispose(group);
});
