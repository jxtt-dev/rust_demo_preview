import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { drawnTriangles, flatGroup, flattenModel, modelParts } from '../../src/scene/modelParts.ts';

test('a downloaded model has one detail level per part', () => {
  const root = new THREE.Group();
  root.add(new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshBasicMaterial()));
  const { parts } = modelParts(flattenModel(root, 'none', own => own), 'none');
  assert.equal(parts.length, 1);
  assert.deepEqual(parts[0].levels, [parts[0].geometry]);
  assert.equal(drawnTriangles(parts[0].geometry), 12);
});

test('a flat model keeps the levels of its parts', () => {
  const geometry = new THREE.BoxGeometry(1, 1, 1);
  geometry.setDrawRange(0, 30);
  const reduced = new THREE.BufferGeometry().copy(geometry);
  reduced.setDrawRange(30, 6);
  const part = { geometry, levels: [geometry, reduced], material: new THREE.MeshBasicMaterial(), color: new THREE.Color() };
  const { parts, owned } = modelParts(flatGroup([part]), 'none');
  assert.equal(owned, false);
  assert.deepEqual(parts[0].levels.map(drawnTriangles), [10, 2]);
});
