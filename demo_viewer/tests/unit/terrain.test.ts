import assert from 'node:assert/strict';
import { test } from 'node:test';
import { applyTerrainOptions, terrainGeometry, terrainTiles } from '../../src/scene/terrainLayer.ts';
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

test('terrain tiles cover the grid once with matching borders', () => {
  const width = 11, height = 8;
  const heights = Float32Array.from({ length: width * height }, (_, i) => Math.sin(i * 1.7) * 3);
  const grid = terrainGeometry({ metadata: { ...metadata, width, height, stepX: [1, 0, 0], stepZ: [0, 0, 1] }, heights });
  const tiles = terrainTiles(grid, width, height, 4);
  assert.equal(tiles.length, 6);
  // A triangle is its three corners, started at the smallest one so winding counts.
  const triangles = (geometry: import('three').BufferGeometry): string[] => {
    const corner = (i: number): string => ['position', 'normal', 'uv'].map(name => {
      const attribute = geometry.getAttribute(name);
      return Array.from({ length: attribute.itemSize }, (_, k) => attribute.getComponent(geometry.index!.getX(i), k)).join();
    }).join('|');
    return Array.from({ length: geometry.index!.count / 3 }, (_, t) => {
      const corners = [corner(t * 3), corner(t * 3 + 1), corner(t * 3 + 2)];
      const first = corners.indexOf([...corners].sort()[0]);
      return [...corners.slice(first), ...corners.slice(0, first)].join(' ');
    });
  };
  assert.deepEqual(tiles.flatMap(triangles).sort(), triangles(grid).sort());
  assert.equal(tiles[0].index, tiles[1].index, 'equal tiles share their index buffer');
});

test('terrain options gate visibility and material', () => {
  const surface = { visible: true, material: 'none' } as unknown as import('three').Mesh;
  const wire = { visible: true } as unknown as import('three').Mesh;
  const terrain = { surface: [surface], wire: [wire], color: 'color', gray: 'gray' } as unknown as Parameters<typeof applyTerrainOptions>[0];
  applyTerrainOptions(terrain, { visible: false, material: 'gray', wireframe: true });
  assert.equal(surface.visible, false);
  assert.equal(surface.material, 'gray');
  assert.equal(wire.visible, false);
  applyTerrainOptions(terrain, { visible: true, material: 'surface', wireframe: true });
  assert.equal(surface.material, 'color');
  assert.equal(wire.visible, true);
});
