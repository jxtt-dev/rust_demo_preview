import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { attributeView, boundingSphere, vertexNormals } from '../../src/scene/geometryMath.ts';

const near = (actual: number, expected: number): void => assert.ok(Math.abs(actual - expected) < 1e-5, `${actual} is not ${expected}`);

test('normals and spheres match three.js', () => {
  const geometry = new THREE.TorusKnotGeometry(3, 1, 40, 9);
  const position = geometry.getAttribute('position').array as Float32Array;
  // A vertex that no triangle uses keeps a zero normal.
  const index = Array.from(geometry.index!.array).slice(0, -60);
  geometry.setIndex(index);
  geometry.deleteAttribute('normal');
  geometry.computeVertexNormals();
  geometry.computeBoundingSphere();
  const expected = geometry.getAttribute('normal').array;
  vertexNormals(position, index).forEach((value, i) => near(value, expected[i]));
  const sphere = boundingSphere(position);
  near(sphere.radius, geometry.boundingSphere!.radius);
  sphere.center.toArray().forEach((value, i) => near(value, geometry.boundingSphere!.center.toArray()[i]));
});

test('attributes read the same through a view', () => {
  const interleaved = new THREE.InterleavedBuffer(new Float32Array([0, 1, 2, 9, 3, 4, 5, 9]), 4);
  for (const attribute of [
    new THREE.BufferAttribute(new Float32Array([1, 2, 3, 4, 5, 6]), 3),
    new THREE.BufferAttribute(new Int16Array([32767, 0, -32767, 100, 200, 300]), 3, true),
    new THREE.BufferAttribute(new Uint16Array([1, 2, 3, 4]), 2),
    new THREE.InterleavedBufferAttribute(interleaved, 3, 1),
  ]) {
    const { array, offset, stride } = attributeView(attribute);
    for (let i = 0; i < attribute.count; i++) for (let k = 0; k < attribute.itemSize; k++) near(array[offset + i * stride + k], attribute.getComponent(i, k));
  }
});
