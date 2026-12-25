import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { InstanceBatch } from '../../src/scene/instanceBatch.ts';
import { CullView } from '../../src/scene/cullView.ts';
import { joinSmallLevels, LevelRange, trustedLevels } from '../../src/scene/detailLevels.ts';
import { flatGroup } from '../../src/scene/modelParts.ts';
import { matrix, root } from './sceneFixtures.ts';

const white = new THREE.Color(0xffffff);

/** World positions of one instance's vertices, as the GPU computes them. */
function worldVertices(batch: InstanceBatch, mesh = 0, slot = 0): THREE.Vector3[] {
  const instance = new THREE.Matrix4();
  batch.meshes[mesh].getMatrixAt(slot, instance);
  assert.ok(instance.determinant() > 0, 'the GPU sees a right-handed instance');
  const position = batch.meshes[mesh].geometry.getAttribute('position');
  return Array.from({ length: position.count }, (_, i) => new THREE.Vector3().fromBufferAttribute(position, i).applyMatrix4(instance));
}

/** Check that every triangle still faces the way its recorded normals point. */
function assertWinding(geometry: THREE.BufferGeometry): void {
  const position = geometry.getAttribute('position');
  const normal = geometry.getAttribute('normal');
  const corner = (i: number): number => geometry.index ? geometry.index.getX(i) : i;
  const [a, b, c, n] = [new THREE.Vector3(), new THREE.Vector3(), new THREE.Vector3(), new THREE.Vector3()];
  for (let i = 0; i < (geometry.index?.count ?? position.count); i += 3) {
    a.fromBufferAttribute(position, corner(i));
    b.fromBufferAttribute(position, corner(i + 1)).sub(a);
    c.fromBufferAttribute(position, corner(i + 2)).sub(a);
    n.fromBufferAttribute(normal, corner(i));
    assert.ok(b.cross(c).dot(n) > 0, `triangle ${i / 3} faces its normal`);
  }
}

function close(actual: readonly THREE.Vector3[], expected: readonly THREE.Vector3[], message: string): void {
  assert.equal(actual.length, expected.length);
  actual.forEach((point, i) => assert.ok(point.distanceTo(expected[i]) < 1e-5, `${message}: vertex ${i}`));
}

function vertices(geometry: THREE.BufferGeometry, place: (point: THREE.Vector3) => THREE.Vector3): THREE.Vector3[] {
  const position = geometry.getAttribute('position');
  return Array.from({ length: position.count }, (_, i) => place(new THREE.Vector3().fromBufferAttribute(position, i)));
}

test('instanced meshes keep pivots and fold mirrored subtrees', () => {
  {
    const source = root();
    source.children[0].position.set(0, 0, 2);
    const original = (source.children[0] as THREE.Mesh).geometry;
    const batch = new InstanceBatch(new THREE.Group(), source, 'mesh-z-negate');
    batch.set('1:0/body', matrix(10), white);
    batch.flush();
    // The correction reflects the mesh in its own frame, then the pivot moves it.
    close(worldVertices(batch), vertices(original, p => new THREE.Vector3(p.x + 10, p.y, -p.z + 2)), 'corrected mesh');
    assertWinding(batch.meshes[0].geometry);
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
    const batch = new InstanceBatch(new THREE.Group(), group);
    batch.set('1:0/body', matrix(10), white);
    batch.flush();
    close(worldVertices(batch), vertices(mesh.geometry, p => new THREE.Vector3(-p.x + 10, p.y, p.z + 2)), 'mirrored subtree');
    assertWinding(batch.meshes[0].geometry);
    batch.dispose();
  }
});

test('one shared geometry can need a mirror and a correction', () => {
  const shared = new THREE.BoxGeometry(1, 2, 3);
  const pod = new THREE.Group();
  pod.scale.set(-1, 1, 1);
  pod.add(new THREE.Mesh(shared, new THREE.MeshStandardMaterial()));
  const group = new THREE.Group();
  group.add(new THREE.Mesh(shared, new THREE.MeshStandardMaterial()), pod);
  const batch = new InstanceBatch(new THREE.Group(), group, 'mesh-z-negate');
  batch.set('1:0/body', matrix(0), white);
  batch.flush();
  close(worldVertices(batch, 0), vertices(shared, p => p.setZ(-p.z)), 'corrected');
  close(worldVertices(batch, 1), vertices(shared, p => new THREE.Vector3(-p.x, p.y, -p.z)), 'mirrored and corrected');
  for (const mesh of batch.meshes) assertWinding(mesh.geometry);
  batch.dispose();
});

test('mirroring supports interleaved and unindexed vertex data', () => {
  const base = new THREE.BoxGeometry(1, 1, 1);
  const position = base.getAttribute('position');
  // Interleaved position (3 floats) + an extra float per vertex, stride 6.
  const data = new THREE.InterleavedBuffer(new Float32Array(position.count * 6), 6);
  for (let i = 0; i < position.count; i++) new THREE.Vector3().fromBufferAttribute(position, i).toArray(data.array as unknown as number[], i * 6);
  const interleaved = base.clone();
  interleaved.setAttribute('position', new THREE.InterleavedBufferAttribute(data, 3, 0));
  for (const geometry of [interleaved, base.toNonIndexed()]) {
    const source = new THREE.Group();
    source.add(new THREE.Mesh(geometry, new THREE.MeshStandardMaterial()));
    const mirrored = new InstanceBatch(new THREE.Group(), source, 'mesh-z-negate');
    assertWinding(mirrored.meshes[0].geometry);
    const total = (g: THREE.BufferGeometry): number => vertices(g, p => p).reduce((sum, p) => sum + p.z * p.x + p.y, 0);
    assert.equal(mirrored.meshes[0].geometry.getAttribute('position').count, geometry.getAttribute('position').count);
    assert.ok(Math.abs(total(mirrored.meshes[0].geometry) + vertices(geometry, p => p).reduce((sum, p) => sum + p.z * p.x - p.y, 0)) < 1e-5);
    mirrored.dispose();
  }
});

test('mirroring flips the tangent handedness w', () => {
  const geometry = new THREE.BoxGeometry(1, 1, 1);
  const count = geometry.getAttribute('position').count;
  const tangent = new THREE.Float32BufferAttribute(new Float32Array(count * 4), 4);
  for (let i = 0; i < count; i++) tangent.setXYZW(i, 1, 0, 0, 1);
  geometry.setAttribute('tangent', tangent);
  const batchFor = (material: THREE.Material): InstanceBatch => {
    const source = new THREE.Group();
    source.add(new THREE.Mesh(geometry, material));
    return new InstanceBatch(new THREE.Group(), source, 'mesh-z-negate');
  };
  const batch = batchFor(new THREE.MeshStandardMaterial({ normalMap: new THREE.Texture() }));
  const mirrored = batch.meshes[0].geometry.getAttribute('tangent');
  for (let i = 0; i < count; i++) {
    assert.equal(mirrored.getX(i), 1);
    assert.equal(mirrored.getW(i), -1, 'the reflected bitangent flips the tangent w sign');
  }
  batch.dispose();
  const plain = batchFor(new THREE.MeshStandardMaterial());
  assert.equal(plain.meshes[0].geometry.hasAttribute('tangent'), false, 'a material without a normal map needs no tangents');
  plain.dispose();
});

test('meshes that share a material merge into one draw', () => {
  const material = new THREE.MeshStandardMaterial();
  const other = new THREE.MeshStandardMaterial();
  const source = new THREE.Group();
  for (let i = 0; i < 3; i++) {
    const mesh = new THREE.Mesh(new THREE.BoxGeometry(), i === 2 ? other : material);
    mesh.position.x = i * 5;
    source.add(mesh);
  }
  const batch = new InstanceBatch(new THREE.Group(), source);
  assert.deepEqual(batch.meshes.map(mesh => mesh.geometry.getAttribute('position').count), [48, 24]);
  batch.set('1:0/body', matrix(0), white);
  batch.flush();
  const xs = worldVertices(batch).map(p => p.x);
  assert.equal(Math.min(...xs), -0.5);
  assert.equal(Math.max(...xs), 5.5);
  batch.dispose();
});

/** View from the origin along -Z. */
function lookingForward(): { view: CullView; camera: THREE.PerspectiveCamera } {
  const camera = new THREE.PerspectiveCamera(60, 1, 0.1, 1000);
  const view = new CullView();
  view.update(camera);
  return { view, camera };
}

test('culling draws only the instances inside the view and follows the camera', () => {
  const { view, camera } = lookingForward();
  const batch = new InstanceBatch(new THREE.Group(), root());
  for (let i = 0; i < 40; i++) batch.set(`front${i}`, matrix(0, 0, -10 - i), white);
  for (let i = 0; i < 30; i++) batch.set(`back${i}`, matrix(0, 0, 10 + i), white);
  assert.equal(batch.cull(view), true);
  assert.equal(batch.visibleCount, 40);
  assert.ok(batch.meshes.every(mesh => mesh.count === 40 && mesh.visible));
  assert.equal(batch.cull(view), false, 'an unchanged view does no work');

  camera.rotation.y = Math.PI;
  assert.equal(view.update(camera), true);
  batch.cull(view);
  assert.equal(batch.visibleCount, 30);
  for (let i = 0; i < 30; i++) assert.ok(worldVertices(batch, 0, i).every(p => p.z > 0), 'only instances behind the origin remain');

  camera.rotation.y = 0;
  camera.position.z = -500;
  view.update(camera);
  batch.cull(view);
  assert.equal(batch.visibleCount, 0);
  assert.ok(batch.meshes.every(mesh => !mesh.visible), 'an empty batch costs no draw call');
  batch.dispose();
});

test('a slot that changed owner never draws the old instance', () => {
  const { view, camera } = lookingForward();
  const batch = new InstanceBatch(new THREE.Group(), root());
  for (let i = 0; i < 6; i++) batch.set(`${i}`, matrix(i, 0, -20), white);
  batch.cull(view);
  // Look away so the buffer keeps stale entries, then replace the last slot.
  camera.rotation.y = Math.PI;
  view.update(camera);
  batch.remove('5');
  batch.cull(view);
  batch.set('6', matrix(-7, 0, -20), white);
  batch.cull(view);
  camera.rotation.y = 0;
  view.update(camera);
  batch.cull(view);
  const placed = new THREE.Matrix4();
  const xs = Array.from({ length: batch.visibleCount }, (_, i) => { batch.meshes[0].getMatrixAt(i, placed); return placed.elements[12]; });
  assert.deepEqual(xs, [0, 1, 2, 3, 4, -7]);
  batch.dispose();
});

test('instance colours follow their instance and return to white', () => {
  const { view } = lookingForward();
  const batch = new InstanceBatch(new THREE.Group(), root());
  batch.set('hidden', matrix(0, 0, 50), white);
  batch.set('red', matrix(0, 0, -10), new THREE.Color(1, 0, 0));
  batch.set('plain', matrix(3, 0, -10), white);
  batch.cull(view);
  const color = new THREE.Color();
  const read = (i: number): number => { batch.meshes[0].getColorAt(i, color); return color.getHex(); };
  assert.deepEqual([read(0), read(1)], [0xff0000, 0xffffff]);
  batch.set('red', matrix(0, 0, -10), white);
  batch.cull(view);
  assert.deepEqual([read(0), read(1)], [0xffffff, 0xffffff]);
  batch.dispose();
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
  batch.flush();
  const actual = new THREE.Matrix4();
  batch.meshes[0].getMatrixAt(1, actual);
  assert.ok(Math.abs(new THREE.Vector3().setFromMatrixPosition(actual).x - 19) < 1e-10);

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

/** A box model whose further levels draw fewer of its twelve triangles. */
function levelledRoot(triangles: readonly number[]): THREE.Group {
  const geometry = new THREE.BoxGeometry(1, 1, 1);
  const levels = triangles.map((count, k) => {
    const level = k === 0 ? geometry : new THREE.BufferGeometry().copy(geometry);
    level.setDrawRange(0, count * 3);
    return level;
  });
  return flatGroup([{ geometry, levels, material: new THREE.MeshStandardMaterial(), color: new THREE.Color(0xffffff) }]);
}

test('each instance draws at the coarsest level inside the pixel limit', () => {
  const camera = new THREE.PerspectiveCamera(90, 1, 0.1, 10_000);
  const view = new CullView();
  // 90 degrees and 1000 px: one metre at one metre covers 500 px.
  view.update(camera, 1000, 0.5);
  assert.ok(Math.abs(view.pixels - 500) < 1e-9);
  const levels = [{ error: 0, triangles: 100_000 }, { error: 0.01, triangles: 60_000 }, { error: 0.1, triangles: 2 }];
  const batch = new InstanceBatch(new THREE.Group(), levelledRoot([12, 6, 2]), 'none', levels);
  const radius = Math.sqrt(3) / 2;
  // Level 1 covers half a pixel at 10 m, level 2 at 100 m, measured from the sphere.
  for (const [key, z] of [['near', 9], ['middle', 13], ['far', 130]] as const) batch.set(key, matrix(0, 0, -z - radius), white);
  batch.set('large', matrix(0, 0, -60).scale(new THREE.Vector3(10, 10, 10)), white);
  batch.cull(view);
  assert.deepEqual(batch.visibleCounts, [2, 1, 1], 'a scaled instance needs its scaled distance');
  assert.deepEqual(batch.meshes.map(mesh => mesh.geometry.drawRange.count), [36, 18, 6]);

  view.update(camera, 1000, 0);
  batch.cull(view);
  assert.deepEqual(batch.visibleCounts, [4, 0, 0], 'no limit draws full detail');
  assert.ok(!batch.meshes[1].visible && !batch.meshes[2].visible);
  batch.dispose();
});

test('an instance at a level border keeps its level', () => {
  const range = new LevelRange();
  range.update([{ error: 0, triangles: 100 }, { error: 0.01, triangles: 10 }], 500, 0.5, 2);
  // Distance to the near side of the sphere, for an instance of the given scale.
  const pick = (current: number, near: number, scale = 1): number => range.pick(current, (near + 2 * scale) ** 2, (2 * scale) ** 2);
  assert.equal(pick(0, 10.5), 0);
  assert.equal(pick(1, 10.5), 1);
  assert.equal(pick(1, 9.9), 0);
  assert.equal(pick(0, 12), 1);
  assert.equal(pick(0, 34, 3), 0);
  assert.equal(pick(0, 36, 3), 1, 'three times the size needs three times the distance');
  assert.equal(pick(5, 12), 1, 'a stale level is clamped');
});

test('a rule makes the levels of a model stricter or drops them', () => {
  const levels = [{ error: 0, triangles: 100 }, { error: 0.01, triangles: 10 }];
  const rules = [{ path: 'deployable/fence', factor: Infinity }, { path: '/tree', factor: 4 }];
  assert.equal(trustedLevels({ url: 'a/wall.glb' }, levels, rules), levels);
  assert.deepEqual(trustedLevels({ url: 'a/Tree.glb' }, levels, rules).map(level => level.error), [0, 0.04]);
  assert.deepEqual(trustedLevels({ url: '', local: 'Deployable/fence' }, levels, rules), [levels[0]]);
});

test('with many levels every visible instance draws once', () => {
  const camera = new THREE.PerspectiveCamera(70, 1.6, 0.1, 10_000);
  const view = new CullView();
  const levels = [{ error: 0, triangles: 100_000 }, { error: 0.01, triangles: 50_000 }, { error: 0.05, triangles: 25_000 }];
  const full = new InstanceBatch(new THREE.Group(), levelledRoot([12]));
  const batch = new InstanceBatch(new THREE.Group(), levelledRoot([12, 6, 2]), 'none', levels);
  for (let i = 0; i < 3000; i++) {
    const at = matrix(Math.sin(i * 12.9) * 200, Math.sin(i * 4.1) * 40, Math.sin(i * 7.7) * 200);
    full.set(`${i}`, at, white);
    batch.set(`${i}`, at, white);
  }
  const drawn = (from: InstanceBatch): string[] => {
    const rows: string[] = [];
    const at = new THREE.Matrix4();
    for (const mesh of from.meshes) for (let i = 0; i < mesh.count; i++) { mesh.getMatrixAt(i, at); rows.push(at.elements.slice(12, 15).join()); }
    return rows.sort();
  };
  for (let step = 0; step < 6; step++) {
    camera.position.set(step * 9, 10, step * 5);
    camera.rotation.y = step;
    view.update(camera, 1080, 0.5);
    full.cull(view);
    batch.cull(view);
    assert.ok(batch.visibleCounts.filter(count => count > 0).length > 1, 'several levels are in use');
    assert.deepEqual(drawn(batch), drawn(full));
  }
  full.dispose();
  batch.dispose();
});

test('a level that saves few triangles joins the next finer one', () => {
  const levels = [{ error: 0, triangles: 1000 }, { error: 1, triangles: 500 }, { error: 2, triangles: 499 }];
  const drawn = new Uint8Array(3);
  const join = (...counts: number[]): number[] => {
    const next = Int32Array.from(counts);
    joinSmallLevels(next, drawn, levels, 3, 1);
    return [...next];
  };
  assert.deepEqual(join(1, 100, 50), [1, 150, 0]);
  assert.deepEqual([...drawn], [0, 1, 1]);
  assert.deepEqual(join(1, 2, 3), [6, 0, 0], 'a joined level can join again');
  assert.deepEqual([...drawn], [0, 0, 0]);
  assert.deepEqual(join(0, 0, 3), [0, 0, 3], 'a single group costs no further draw');
});

test('instances keep their matrices while they change levels', () => {
  const camera = new THREE.PerspectiveCamera(90, 1, 0.1, 10_000);
  const view = new CullView();
  const levels = [{ error: 0, triangles: 40_000 }, { error: 0.01, triangles: 2 }];
  const batch = new InstanceBatch(new THREE.Group(), levelledRoot([12, 2]), 'none', levels);
  for (let i = 0; i < 40; i++) batch.set(`${i}`, matrix(0, 0, -5 - i * 2), white);
  const placed = new THREE.Matrix4();
  for (const z of [0, -20, 30, 5]) {
    camera.position.z = z;
    view.update(camera, 1000, 0.5);
    batch.remove(`${Math.abs(z)}`);
    batch.cull(view);
    const seen = batch.meshes.flatMap(mesh => Array.from({ length: mesh.count }, (_, i) => { mesh.getMatrixAt(i, placed); return placed.elements[14]; }));
    const expected = batch.keys.map(key => -5 - Number(key) * 2).filter(at => at < z + 0.5);
    assert.deepEqual(seen.sort((a, b) => a - b), expected.sort((a, b) => a - b));
  }
  batch.dispose();
});
