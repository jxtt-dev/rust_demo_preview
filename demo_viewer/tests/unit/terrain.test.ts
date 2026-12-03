import assert from 'node:assert/strict';
import { test } from 'node:test';
import { applyTerrainOptions, terrainGeometry } from '../../src/scene/terrainLayer.ts';
import type { TerrainData } from '../../src/replay/types.ts';

const metadata: TerrainData['metadata'] = {
  version: 1,
  width: 513,
  height: 513,
  origin: [-500, 0, -500],
  stepX: [1000 / 512, 0, 0],
  stepZ: [0, 0, 1000 / 512],
  heightEncoding: 'float32-le-metres',
  heightOrder: 'row-z-column-x',
  surfaceWidth: 2,
  surfaceHeight: 2,
  surfaceOrder: 'row-z-column-x',
};

test('terrain grid keeps all 513 rows', () => {
  const n = 513;
  const geometry = terrainGeometry({ metadata, heights: new Float32Array(n * n) });
  assert.equal(geometry.getAttribute('position').count, n * n);
  assert.equal(geometry.index!.count, (n - 1) ** 2 * 6);
  const p = geometry.getAttribute('position');
  const uv = geometry.getAttribute('uv');
  const normal = geometry.getAttribute('normal');
  assert.deepEqual([p.getX(0), p.getY(0), p.getZ(0)], [500, 0, -500]);
  assert.equal(p.getX(n * n - 1), -500);
  assert.equal(uv.getY(n * n - 1), 1);
  assert.ok(normal.getY(0) > 0.99);
  geometry.dispose();
});

test('terrain indices follow the recorded step winding', () => {
  const small = { ...metadata, width: 2, height: 2, stepX: [1, 0, 0] as [number, number, number], stepZ: [0, 0, 1] as [number, number, number] };
  const geometry = terrainGeometry({ metadata: small, heights: new Float32Array(4) });
  const index = geometry.index!.array;
  // stepX is +X and stepZ is +Z, so the winding flag is positive.
  assert.deepEqual([...index], [0, 1, 2, 1, 3, 2]);
  geometry.dispose();
});

test('terrain options gate visibility and material', () => {
  const surface = { visible: true, material: 'none' } as unknown as import('three').Mesh;
  const wire = { visible: true } as unknown as import('three').Mesh;
  const terrain = { surface, wire, color: 'color', gray: 'gray' } as unknown as Parameters<typeof applyTerrainOptions>[0];
  applyTerrainOptions(terrain, { visible: false, material: 'gray', wireframe: true });
  assert.equal(surface.visible, false);
  assert.equal(surface.material, 'gray');
  assert.equal(wire.visible, false);
  applyTerrainOptions(terrain, { visible: true, material: 'surface', wireframe: true });
  assert.equal(surface.material, 'color');
  assert.equal(wire.visible, true);
});
