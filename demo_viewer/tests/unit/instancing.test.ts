import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { InstanceBatch } from '../../src/scene/instanceBatch.ts';
import { matrix, root } from './sceneFixtures.ts';

const white = new THREE.Color(0xffffff);

test('instanced meshes keep pivots and fold mirrored subtrees', () => {
  {
    const source = root();
    source.children[0].position.set(0, 0, 2);
    const original = (source.children[0] as THREE.Mesh).geometry;
    const batch = new InstanceBatch(new THREE.Group(), source, 'mesh-z-negate');
    batch.set('1:0/body', matrix(10), white);
    batch.flush();
    const actual = new THREE.Matrix4();
    batch.meshes[0].getMatrixAt(0, actual);
    const point = new THREE.Vector3().setFromMatrixPosition(actual);
    assert.ok(point.distanceTo(new THREE.Vector3(10, 0, 2)) < 1e-10);
    assert.ok(Math.abs(actual.determinant() - 1) < 1e-10);
    const corrected = batch.meshes[0].geometry;
    assert.notEqual(corrected, original);
    const origPos = original.getAttribute('position');
    const corrPos = corrected.getAttribute('position');
    assert.equal(corrPos.count, origPos.count);
    for (let i = 0; i < origPos.count; i++) assert.ok(Math.abs(corrPos.getZ(i) + origPos.getZ(i)) < 1e-10);
    const origIndex = original.index!.array;
    const corrIndex = corrected.index!.array;
    assert.equal(corrIndex.length, origIndex.length);
    for (let i = 0; i < origIndex.length; i += 3) {
      assert.equal(corrIndex[i], origIndex[i]);
      assert.equal(corrIndex[i + 1], origIndex[i + 2]);
      assert.equal(corrIndex[i + 2], origIndex[i + 1]);
    }
    batch.dispose();
  }
  {
    const group = new THREE.Group();
    const pod = new THREE.Group();
    pod.scale.set(-1, 1, 1);
    pod.position.set(0, 0, 2);
    const mesh = new THREE.Mesh(new THREE.BoxGeometry(), new THREE.MeshStandardMaterial());
    pod.add(mesh);
    group.add(pod);
    const original = mesh.geometry;
    const batch = new InstanceBatch(new THREE.Group(), group);
    batch.set('1:0/body', matrix(10), white);
    batch.flush();
    const actual = new THREE.Matrix4();
    batch.meshes[0].getMatrixAt(0, actual);
    assert.ok(actual.determinant() > 0);
    assert.ok(new THREE.Vector3().setFromMatrixPosition(actual).distanceTo(new THREE.Vector3(10, 0, 2)) < 1e-10);
    const corrected = batch.meshes[0].geometry;
    assert.notEqual(corrected, original);
    const origPos = original.getAttribute('position');
    const corrPos = corrected.getAttribute('position');
    for (let i = 0; i < origPos.count; i++) assert.ok(Math.abs(corrPos.getX(i) + origPos.getX(i)) < 1e-10);
    const origIndex = original.index!.array;
    const corrIndex = corrected.index!.array;
    for (let i = 0; i < origIndex.length; i += 3) {
      assert.equal(corrIndex[i], origIndex[i]);
      assert.equal(corrIndex[i + 1], origIndex[i + 2]);
      assert.equal(corrIndex[i + 2], origIndex[i + 1]);
    }
    batch.dispose();
  }
});

test('mirror cache keys by geometry and axis', () => {
  const shared = new THREE.BoxGeometry(1, 1, 1);
  const normal = new THREE.Mesh(shared, new THREE.MeshStandardMaterial());
  const pod = new THREE.Group();
  pod.scale.set(-1, 1, 1);
  const mirrored = new THREE.Mesh(shared, new THREE.MeshStandardMaterial());
  pod.add(mirrored);
  const group = new THREE.Group();
  group.add(normal, pod);
  const batch = new InstanceBatch(new THREE.Group(), group, 'mesh-z-negate');
  batch.set('1:0/body', matrix(0), white);
  batch.flush();
  const src = shared.getAttribute('position');
  const normalPos = batch.meshes[0].geometry.getAttribute('position');
  const mirroredPos = batch.meshes[1].geometry.getAttribute('position');
  for (let i = 0; i < src.count; i++) {
    assert.ok(Math.abs(normalPos.getX(i) - src.getX(i)) < 1e-10, 'z-correction must keep X');
    assert.ok(Math.abs(normalPos.getZ(i) + src.getZ(i)) < 1e-10, 'z-correction must negate Z');
    assert.ok(Math.abs(mirroredPos.getX(i) + src.getX(i)) < 1e-10, 'mirrored subtree must negate X');
    assert.ok(Math.abs(mirroredPos.getZ(i) + src.getZ(i)) < 1e-10, 'mirrored subtree must negate Z');
  }
  batch.dispose();
});

test('mirroring supports interleaved vertex data', () => {
  const base = new THREE.BoxGeometry(1, 1, 1);
  const position = base.getAttribute('position');
  // Interleaved position (3 floats) + an extra float per vertex, stride 6.
  const data = new THREE.InterleavedBuffer(new Float32Array(position.count * 6), 6);
  for (let i = 0; i < position.count; i++) {
    data.array[i * 6] = position.getX(i);
    data.array[i * 6 + 1] = position.getY(i);
    data.array[i * 6 + 2] = position.getZ(i);
    data.array[i * 6 + 5] = 1;
  }
  base.setAttribute('position', new THREE.InterleavedBufferAttribute(data, 3, 0));
  const source = new THREE.Group();
  source.add(new THREE.Mesh(base, new THREE.MeshStandardMaterial()));
  const mirrored = new InstanceBatch(new THREE.Group(), source, 'mesh-z-negate');
  mirrored.set('1:0/body', matrix(0), white);
  mirrored.flush();
  const corrected = (mirrored.meshes[0].geometry.getAttribute('position') as THREE.InterleavedBufferAttribute).data;
  for (let i = 0; i < position.count; i++) {
    assert.ok(Math.abs(corrected.array[i * 6 + 2] + position.getZ(i)) < 1e-10);
    assert.ok(Math.abs(corrected.array[i * 6] - position.getX(i)) < 1e-10);
    assert.equal(corrected.array[i * 6 + 5], 1, 'other interleaved components stay untouched');
  }
  mirrored.dispose();
});

test('mirroring flips the tangent handedness w', () => {
  const makeTangent = (): THREE.BufferGeometry => {
    const geometry = new THREE.BoxGeometry(1, 1, 1);
    const count = geometry.getAttribute('position').count;
    const tangent = new THREE.Float32BufferAttribute(new Float32Array(count * 4), 4);
    for (let i = 0; i < count; i++) tangent.setXYZW(i, 1, 0, 0, 1);
    geometry.setAttribute('tangent', tangent);
    return geometry;
  };
  const check = (geometry: THREE.BufferGeometry, interleaved: boolean): void => {
    const source = new THREE.Group();
    source.add(new THREE.Mesh(geometry, new THREE.MeshStandardMaterial()));
    const batch = new InstanceBatch(new THREE.Group(), source, 'mesh-z-negate');
    batch.set('1:0/body', matrix(0), white);
    batch.flush();
    const tangent = batch.meshes[0].geometry.getAttribute('tangent');
    const count = batch.meshes[0].geometry.getAttribute('position').count;
    const value = (i: number, k: number): number => interleaved
      ? (tangent as THREE.InterleavedBufferAttribute).data.array[(tangent as THREE.InterleavedBufferAttribute).offset + i * (tangent as THREE.InterleavedBufferAttribute).data.stride + k]
      : (tangent as THREE.BufferAttribute).getComponent(i, k);
    for (let i = 0; i < count; i++) {
      assert.ok(Math.abs(value(i, 2)) < 1e-10, 'the Z reflection keeps a zero Z tangent');
      assert.equal(value(i, 3), -1, 'the reflected bitangent flips the tangent w sign');
    }
    batch.dispose();
  };

  check(makeTangent(), false);

  const packed = makeTangent();
  const count = packed.getAttribute('position').count;
  const data = new THREE.InterleavedBuffer(new Float32Array(count * 8), 8);
  for (let i = 0; i < count; i++) {
    data.array[i * 8 + 4] = 1; // tangent x
    data.array[i * 8 + 7] = 1; // tangent w
  }
  packed.setAttribute('tangent', new THREE.InterleavedBufferAttribute(data, 4, 4));
  check(packed, true);
});

test('instances grow on demand and reuse swapped slots', () => {
  const batch = new InstanceBatch(new THREE.Group(), root());
  for (let i = 0; i < 20; i++) batch.set(`${i}:0/body`, matrix(i), white);
  batch.flush();
  assert.equal(batch.count, 20);
  assert.equal(batch.meshes[0].count, 20);
  assert.deepEqual(batch.keys.slice(0, 3), ['0:0/body', '1:0/body', '2:0/body']);

  batch.remove('1:0/body');
  assert.equal(batch.count, 19);
  assert.equal(batch.keys[1], '19:0/body', 'the last instance moves into the freed slot');
  const actual = new THREE.Matrix4();
  batch.meshes[0].getMatrixAt(1, actual);
  assert.ok(Math.abs(new THREE.Vector3().setFromMatrixPosition(actual).x - 19) < 1e-10);
  batch.flush();

  // Re-setting the moved key keeps it in place.
  batch.set('19:0/body', matrix(19), white);
  assert.equal(batch.keys[1], '19:0/body');
  assert.equal(batch.count, 19);
  batch.dispose();
});

test('a capacity spike shrinks again after the instances are gone', () => {
  const batch = new InstanceBatch(new THREE.Group(), root());
  for (let i = 0; i < 100; i++) batch.set(`${i}:0/body`, matrix(i), white);
  batch.flush();
  assert.ok(batch.meshes[0].instanceMatrix.count >= 100);
  const spiked = batch.meshes[0].instanceMatrix.count;
  for (let i = 0; i < 100; i++) batch.remove(`${i}:0/body`);
  batch.flush();
  assert.equal(batch.count, 0);
  assert.ok(batch.meshes[0].instanceMatrix.count < spiked, 'the buffer shrank after the spike');
});

test('a disposed batch ignores later writes', () => {
  const group = new THREE.Group();
  const batch = new InstanceBatch(group, root());
  batch.set('1:0/body', matrix(0), white);
  batch.flush();
  batch.dispose();
  assert.equal(group.children.length, 0);
  batch.set('2:0/body', matrix(1), white);
  batch.flush();
  assert.equal(batch.count, 0);
  assert.equal(group.children.length, 0);
});
