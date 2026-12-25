import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { LOAD_PRIORITY } from '../../src/scene/loadQueue.ts';
import { tick } from './sceneFixtures.ts';
import { drawnBounds, ASSET_SOURCE_REVISION, AssetLibrary, loadAssetCatalog, normalizeStaticMeshSkins, resolveAsset } from '../../src/scene/assets.ts';
import type { AssetCatalog, GltfDocument, ModelAsset } from '../../src/scene/assets.ts';

function prim(attributes: Record<string, number>) {
  return { attributes };
}
function mesh(primitives: { attributes: Record<string, number> }[]) {
  return { primitives };
}

test('normalizeStaticMeshSkins keeps only bindable skinning', () => {
  const cases: Array<{ name: string; json: GltfDocument; skin: number | undefined }> = [
    { name: 'no skinning attributes', json: { nodes: [{ mesh: 0, skin: 0 }], meshes: [mesh([prim({ POSITION: 0, NORMAL: 1 })])] }, skin: undefined },
    { name: 'JOINTS_0 only', json: { nodes: [{ mesh: 0, skin: 2 }], meshes: [mesh([prim({ JOINTS_0: 3 })])] }, skin: undefined },
    { name: 'WEIGHTS_0 only', json: { nodes: [{ mesh: 0, skin: 0 }], meshes: [mesh([prim({ WEIGHTS_0: 3 })])] }, skin: undefined },
    { name: 'both attributes', json: { nodes: [{ mesh: 0, skin: 4 }], meshes: [mesh([prim({ JOINTS_0: 1, WEIGHTS_0: 2 })])] }, skin: 4 },
    { name: 'mixed primitives', json: { nodes: [{ mesh: 0, skin: 7 }], meshes: [mesh([prim({ JOINTS_0: 1, WEIGHTS_0: 2 }), prim({ POSITION: 3 })])] }, skin: 7 },
    { name: 'empty primitive list', json: { nodes: [{ mesh: 0, skin: 1 }], meshes: [mesh([])] }, skin: 1 },
    { name: 'node without a mesh', json: { nodes: [{ skin: 1 }], meshes: [] }, skin: 1 },
    { name: 'node without a skin', json: { nodes: [{ mesh: 0 }], meshes: [mesh([prim({ POSITION: 0 })])] }, skin: undefined },
  ];
  for (const { name, json, skin } of cases) {
    normalizeStaticMeshSkins(json);
    assert.equal(json.nodes?.[0]?.skin, skin, name);
  }
  assert.doesNotThrow(() => normalizeStaticMeshSkins({}));
  assert.doesNotThrow(() => normalizeStaticMeshSkins({ nodes: [{ mesh: 0, skin: 1 }] }));
});

const OFFICIAL_REVISION = ASSET_SOURCE_REVISION;
function asCatalog(prefabs: Record<string, unknown>): Response {
  const body = JSON.stringify({
    version: 1, revision: 'synthetic', prefabRevision: 'synthetic',
    source: { url: 'https://example.test', revision: OFFICIAL_REVISION },
    gradeTokens: {}, skinTokens: {}, models: {}, bindings: {}, prefabs,
  });
  return new Response(body, { status: 200, headers: { 'content-type': 'application/json' } });
}
const load = async (url: string, prefabs: Record<string, unknown>) => {
  const original = globalThis.fetch;
  globalThis.fetch = async (input: RequestInfo | URL) => String(input) === url ? asCatalog(prefabs) : new Response('Not Found', { status: 404 });
  try { return await loadAssetCatalog(new URL(url)); }
  finally { globalThis.fetch = original; }
};

test('loadAssetCatalog accepts prefabs carrying a valid carbon path', async () => {
  const catalog = await load('https://example.test/assets/catalog.json', {
    '1': { name: 'wall', path: 'assets/prefabs/building core/wall/wall.prefab', category: 'building', kind: 'none' },
    '2': { name: 'hitchtrough.deployed', path: 'assets/prefabs/deployable/hitch & trough/hitchtrough.deployed.prefab', category: 'deployable', kind: 'none' },
    '3': { name: 'woodframe.small.item', path: 'assets/prefabs/misc/artist_dlc/wood frame (unused)/woodframe.small.item.prefab', category: 'excluded', kind: 'none' },
    '4': { name: 'rhib', path: 'scenes/prefabs/rhib/rhib.prefab', category: 'vehicle', kind: 'none' },
  });
  assert.equal(catalog.prefabs['1']!.path, 'assets/prefabs/building core/wall/wall.prefab');
  assert.equal(catalog.prefabs['4']!.category, 'vehicle');
});

test('loadAssetCatalog rejects prefabs without the required path field', async () => {
  await assert.rejects(load('https://example.test/assets/catalog.json', {
    '1': { name: 'wall', category: 'building' },
  }), /invalid visual prefab metadata/);
});

test('loadAssetCatalog rejects non-prefab, uppercased, or over-long paths', async () => {
  await assert.rejects(load('https://example.test/assets/catalog.json', {
    '1': { name: 'wall', path: 'assets/prefabs/building core/wall/wall', category: 'building' },
  }), /invalid visual prefab metadata/);
  await assert.rejects(load('https://example.test/assets/catalog.json', {
    '1': { name: 'wall', path: 'assets/prefabs/building core/wall/Wall.prefab', category: 'building' },
  }), /invalid visual prefab metadata/);
  await assert.rejects(load('https://example.test/assets/catalog.json', {
    '1': { name: 'wall', path: 'assets/prefabs/building core/wall/wall.prefab?x=1', category: 'building' },
  }), /invalid visual prefab metadata/);
  await assert.rejects(load('https://example.test/assets/catalog.json', {
    '1': { name: 'wall', path: `assets/${'x/'.repeat(1024)}wall.prefab`, category: 'building' },
  }), /invalid visual prefab metadata/);
});

// Minimal GLB with one triangle: the loaded geometry accounts for 36 decoded bytes.
function buildGlb(translation: [number, number, number] = [0, 0, 0]): Uint8Array<ArrayBuffer> {
  const positions = new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0]);
  const json = new TextEncoder().encode(JSON.stringify({
    asset: { version: '2.0' },
    scene: 0,
    scenes: [{ nodes: [0] }],
    nodes: [{ mesh: 0, translation }],
    meshes: [{ primitives: [{ attributes: { POSITION: 0 } }] }],
    buffers: [{ byteLength: positions.byteLength }],
    bufferViews: [{ buffer: 0, byteOffset: 0, byteLength: positions.byteLength }],
    accessors: [{ bufferView: 0, componentType: 5126, count: 3, type: 'VEC3', min: [0, 0, 0], max: [1, 1, 0] }],
  }));
  const jsonLength = (json.byteLength + 3) & ~3;
  const binLength = positions.byteLength;
  const glb = new Uint8Array(12 + 8 + jsonLength + 8 + binLength);
  const view = new DataView(glb.buffer);
  view.setUint32(0, 0x46546c67, true); // glTF
  view.setUint32(4, 2, true);
  view.setUint32(8, glb.byteLength, true);
  view.setUint32(12, jsonLength, true);
  view.setUint32(16, 0x4e4f534a, true); // JSON
  glb.set(json, 20);
  glb.fill(0x20, 20 + json.byteLength, 20 + jsonLength);
  const binOffset = 20 + jsonLength;
  view.setUint32(binOffset, binLength, true);
  view.setUint32(binOffset + 4, 0x004e4942, true); // BIN
  glb.set(new Uint8Array(positions.buffer), binOffset + 8);
  return glb;
}

async function sha256(bytes: Uint8Array<ArrayBuffer>): Promise<string> {
  const digest = await crypto.subtle.digest('SHA-256', bytes);
  return [...new Uint8Array(digest)].map(byte => byte.toString(16).padStart(2, '0')).join('');
}

async function testLibrary(maxIdleBytes?: number) {
  const glb = buildGlb();
  const digest = await sha256(glb);
  const model = (name: string): ModelAsset => ({
    url: `models/${name}.glb`, bytes: glb.byteLength, sha256: digest,
    correction: 'none',
  });
  const catalog: AssetCatalog = {
    version: 1, revision: 'synthetic', prefabRevision: 'synthetic',
    source: { url: 'https://example.test', revision: 'synthetic' },
    gradeTokens: {}, skinTokens: {}, models: { wood: model('wood'), stone: model('stone') },
    bindings: {}, prefabs: {},
  };
  const fetches: string[] = [];
  const original = globalThis.fetch;
  globalThis.fetch = async (input: RequestInfo | URL) => {
    const url = String(input);
    if (!url.endsWith('.glb')) return new Response('Not Found', { status: 404 });
    fetches.push(url);
    return new Response(glb, { status: 200 });
  };
  const library = new AssetLibrary(catalog, new URL('https://example.test/assets/'), maxIdleBytes);
  return { library, fetches, restore: () => { globalThis.fetch = original; } };
}

function firstMesh(root: THREE.Object3D): THREE.Mesh {
  let found: THREE.Mesh | undefined;
  root.traverse(object => { if (!found && object instanceof THREE.Mesh) found = object; });
  assert.ok(found, 'expected a mesh in the loaded model');
  return found;
}

test('AssetLibrary reuses a released model without another fetch', async () => {
  const { library, fetches, restore } = await testLibrary();
  try {
    const handle = await library.acquire('wood');
    const scene = handle.scene;
    handle.release();
    assert.equal(library.usage.models, 1);
    const cached = await library.acquire('wood');
    assert.equal(cached.scene, scene, 'expected the cached scene, not a decode');
    assert.equal(fetches.length, 1, 'expected no second fetch');
    assert.equal(library.usage.models, 1);
    cached.release();
  } finally {
    library.dispose();
    restore();
  }
});

test('AssetLibrary evicts the least-recently-used idle model over maxIdleBytes', async () => {
  const { library, fetches, restore } = await testLibrary(40); // Fits one 36-byte model.
  try {
    (await library.acquire('wood')).release();
    (await library.acquire('stone')).release();
    assert.equal(library.usage.models, 1, 'expected wood to be evicted');
    assert.equal(library.usage.decodedBytes, 36);
    const wood = await library.acquire('wood');
    assert.equal(fetches.filter(url => url.endsWith('/wood.glb')).length, 2, 'expected wood to be fetched again');
    assert.equal(library.usage.models, 2);
    wood.release();
    assert.equal(library.usage.models, 1, 'expected the older stone entry to be evicted');
  } finally {
    library.dispose();
    restore();
  }
});

test('AssetLibrary dispose frees idle models and resets usage', async () => {
  const { library, restore } = await testLibrary();
  try {
    const handle = await library.acquire('wood');
    const geometry = firstMesh(handle.scene).geometry;
    let geometryDisposals = 0;
    geometry.addEventListener('dispose', () => geometryDisposals++);
    handle.release();
    assert.equal(library.usage.models, 1);
    library.dispose();
    assert.equal(geometryDisposals, 1, 'expected idle geometry to be disposed');
    assert.deepEqual(library.usage, { models: 0, encodedBytes: 0, decodedBytes: 0 });
    await assert.rejects(library.acquire('wood'), /disposed/);
  } finally {
    restore();
  }
});

test('resolveAsset prefers the exact skin or grade binding and labels fallbacks', () => {
  const model = (): ModelAsset => ({ url: 'models/x.glb', bytes: 1, sha256: '0'.repeat(64), correction: 'none' });
  const catalog: AssetCatalog = {
    version: 1, revision: 'synthetic', prefabRevision: 'synthetic',
    source: { url: 'https://example.test', revision: 'synthetic' },
    gradeTokens: { '1': 'wood', '2': 'stone' }, skinTokens: { '10225': 'brutalist' },
    models: { wood: model(), stone: model(), twig: model(), base: model(), brutalist: model() },
    prefabs: {
      '100': { name: 'wall', path: 'assets/prefabs/building/wall/wall.prefab', category: 'building', kind: 'none' },
      '200': { name: 'box', path: 'assets/prefabs/deployable/box/box.prefab', category: 'deployable', kind: 'none' },
      '300': { name: 'mystery', path: 'assets/prefabs/misc/mystery.prefab', category: 'unknown', kind: 'none' },
    },
    bindings: {
      '100:wood': { model: 'wood', match: 'alias' },
      '100:stone': { model: 'stone', match: 'alias' },
      '100:brutalist': { model: 'brutalist', match: 'alias' },
      '100:twig': { model: 'twig', match: 'template-match' },
      '100:default': { model: 'base', match: 'template-match' },
      '200:default': { model: 'base', match: 'template-match' },
    },
  };

  assert.equal(resolveAsset(catalog, 100, 1, '0')?.model, 'wood');
  assert.equal(resolveAsset(catalog, 100, 1, '0')?.fallback, undefined);
  assert.equal(resolveAsset(catalog, 100, 2, '0')?.model, 'stone');
  assert.equal(resolveAsset(catalog, 100, 1, '10225')?.model, 'brutalist', 'the exact skin wins over the grade');
  assert.equal(resolveAsset(catalog, 100, 1, '10225')?.fallback, undefined);

  const twig = resolveAsset(catalog, 100, null, '0');
  assert.equal(twig?.model, 'twig', 'a building with no recorded grade falls back to twig');
  assert.equal(twig?.fallback, 'twig');
  assert.equal(resolveAsset(catalog, 100, 9, '0')?.fallback, 'twig', 'an unknown grade falls back');

  assert.equal(resolveAsset(catalog, 200, null, '0')?.model, 'base');
  assert.equal(resolveAsset(catalog, 200, null, '0')?.fallback, undefined);
  assert.equal(resolveAsset(catalog, 300, null, '0'), undefined, 'no binding resolves');
  assert.equal(resolveAsset(catalog, -1, 1, '0'), undefined);
  assert.equal(resolveAsset(catalog, 1.5, 1, '0'), undefined);
  assert.equal(resolveAsset(catalog, 0x1_0000_0000, 1, '0'), undefined);
});

test('AssetLibrary disposes models that cannot stay cached', async () => {
  for (const maxIdleBytes of [0, 1]) {
    const { library, fetches, restore } = await testLibrary(maxIdleBytes);
    try {
      (await library.acquire('wood')).release();
      assert.equal(library.usage.models, 0);
      (await library.acquire('wood')).release();
      assert.equal(fetches.length, 2, 'expected a fetch per acquire');
    } finally {
      library.dispose();
      restore();
    }
  }
});

test('loadAssetCatalog rejects a catalog over the byte limit', async () => {
  const original = globalThis.fetch;
  globalThis.fetch = async () => new Response(`{"version":1,"pad":"${'x'.repeat(4 * 1024 * 1024)}"}`, { status: 200 });
  try {
    await assert.rejects(loadAssetCatalog(new URL('https://example.test/assets/catalog.json')), /byte limit/);
  } finally {
    globalThis.fetch = original;
  }
});

test('loadAssetCatalog rejects a body that is not a plain object', async () => {
  const original = globalThis.fetch;
  try {
    for (const body of ['null', '[]']) {
      globalThis.fetch = async () => new Response(body, { status: 200, headers: { 'content-type': 'application/json' } });
      await assert.rejects(loadAssetCatalog(new URL('https://example.test/assets/catalog.json')), /invalid asset catalog/);
    }
  } finally {
    globalThis.fetch = original;
  }
});

test('loadAssetCatalog rejects malformed token tables and source metadata', async () => {
  const body = (overrides: Record<string, unknown>): string => JSON.stringify({
    version: 1, revision: 'synthetic', prefabRevision: 'synthetic',
    source: { url: 'https://example.test', revision: OFFICIAL_REVISION },
    gradeTokens: {}, skinTokens: {}, models: {}, bindings: {}, prefabs: {}, ...overrides,
  });
  const cases: Record<string, unknown>[] = [
    { gradeTokens: { '1': 'Wood' } },
    { skinTokens: { '10225': 7 } },
    { source: { url: 'https://example.test', revision: 'wrong' } },
    { source: { url: 'https://example.test' } },
    { bindings: { 'not-a-prefab-key': { model: 'wood', match: 'alias' } } },
  ];
  const original = globalThis.fetch;
  try {
    for (const overrides of cases) {
      globalThis.fetch = async () => new Response(body(overrides), { status: 200 });
      await assert.rejects(loadAssetCatalog(new URL('https://example.test/assets/catalog.json')), /invalid/);
    }
  } finally {
    globalThis.fetch = original;
  }
});

async function libraryFor(glbBytes: Uint8Array<ArrayBuffer>, modelOverrides: Partial<ModelAsset>): Promise<{ library: AssetLibrary; fetches: string[]; restore: () => void }> {
  const digest = await sha256(glbBytes);
  const model: ModelAsset = {
    url: 'models/wood.glb', bytes: glbBytes.byteLength, sha256: digest,
    correction: 'none', ...modelOverrides,
  };
  const catalog: AssetCatalog = {
    version: 1, revision: 'synthetic', prefabRevision: 'synthetic',
    source: { url: 'https://example.test', revision: 'synthetic' },
    gradeTokens: {}, skinTokens: {}, models: { wood: model }, bindings: {}, prefabs: {},
  };
  const fetches: string[] = [];
  const original = globalThis.fetch;
  globalThis.fetch = async (input: RequestInfo | URL) => {
    const url = String(input);
    if (!url.endsWith('.glb')) return new Response('Not Found', { status: 404 });
    fetches.push(url);
    return new Response(glbBytes, { status: 200 });
  };
  return { library: new AssetLibrary(catalog, new URL('https://example.test/assets/')), fetches, restore: () => { globalThis.fetch = original; } };
}

test('AssetLibrary computes bounds in the GLB root frame', async () => {
  const { library, restore } = await libraryFor(buildGlb([5, 1, 0]), {});
  try {
    const handle = await library.acquire('wood');
    assert.deepEqual(handle.bounds.min, [5, 1, 0]);
    assert.deepEqual(handle.bounds.max, [6, 2, 0]);
    handle.release();
  } finally {
    library.dispose();
    restore();
  }
});

test('bounds of a rigged mesh ignore a broken rig', () => {
  const geometry = new THREE.BoxGeometry();
  const count = geometry.getAttribute('position').count;
  // Every vertex names bone 7, but the skeleton has one bone.
  geometry.setAttribute('skinIndex', new THREE.Uint16BufferAttribute(new Uint16Array(count * 4).fill(7), 4));
  geometry.setAttribute('skinWeight', new THREE.Float32BufferAttribute(new Float32Array(count * 4).fill(0.25), 4));
  const mesh = new THREE.SkinnedMesh(geometry, new THREE.MeshStandardMaterial());
  mesh.bind(new THREE.Skeleton([new THREE.Bone()]));
  mesh.position.x = 3;
  const root = new THREE.Group();
  root.add(mesh);
  const box = drawnBounds(root);
  assert.deepEqual([box.min.toArray(), box.max.toArray()], [[2.5, -0.5, -0.5], [3.5, 0.5, 0.5]]);
});

test('AssetLibrary rejects a response over the catalog byte count', async () => {
  const glb = buildGlb();
  const { library, restore } = await libraryFor(glb, { bytes: glb.byteLength - 8 });
  try {
    await assert.rejects(library.acquire('wood'), /asset response exceeds byte limit/);
  } finally {
    library.dispose();
    restore();
  }
});

test('AssetLibrary rejects a model whose SHA-256 does not match', async () => {
  const glb = buildGlb();
  const { library, restore } = await libraryFor(glb, { sha256: '0'.repeat(64) });
  try {
    await assert.rejects(library.acquire('wood'), /SHA-256/);
  } finally {
    library.dispose();
    restore();
  }
});

test('AssetLibrary denies a resource URL outside the asset base', async () => {
  const { library, restore } = await libraryFor(buildExternalBufferGlb(), {});
  try {
    await assert.rejects(library.acquire('wood'), /external asset resource denied/);
  } finally {
    library.dispose();
    restore();
  }
});

// One triangle whose vertex buffer lives at an external URL.
function buildExternalBufferGlb(): Uint8Array<ArrayBuffer> {
  const json = new TextEncoder().encode(JSON.stringify({
    asset: { version: '2.0' },
    scene: 0,
    scenes: [{ nodes: [0] }],
    nodes: [{ mesh: 0 }],
    meshes: [{ primitives: [{ attributes: { POSITION: 0 } }] }],
    buffers: [{ uri: 'https://evil.test/data.bin', byteLength: 36 }],
    bufferViews: [{ buffer: 0, byteOffset: 0, byteLength: 36 }],
    accessors: [{ bufferView: 0, componentType: 5126, count: 3, type: 'VEC3', min: [0, 0, 0], max: [1, 1, 0] }],
  }));
  const jsonLength = (json.byteLength + 3) & ~3;
  const glb = new Uint8Array(12 + 8 + jsonLength);
  const view = new DataView(glb.buffer);
  view.setUint32(0, 0x46546c67, true); // glTF
  view.setUint32(4, 2, true);
  view.setUint32(8, glb.byteLength, true);
  view.setUint32(12, jsonLength, true);
  view.setUint32(16, 0x4e4f534a, true); // JSON
  glb.set(json, 20);
  glb.fill(0x20, 20 + json.byteLength, 20 + jsonLength);
  return glb;
}

test('a prepared model waits in memory for its first use', async () => {
  const { library, fetches, restore } = await testLibrary(40); // The idle cache fits one 36-byte model.
  try {
    library.prepare('wood', LOAD_PRIORITY.ahead);
    library.prepare('stone', LOAD_PRIORITY.common, true);
    library.prepare('no such model', LOAD_PRIORITY.ahead);
    assert.equal(library.loadedBounds('wood'), undefined, 'the model is on its way');
    assert.equal(library.acquireLoaded('wood'), undefined);
    (await library.acquire('stone')).release();
    while (!library.loadedBounds('wood')) await tick();
    const handle = library.acquireLoaded('wood');
    assert.ok(handle);
    assert.deepEqual(handle.bounds, library.loadedBounds('wood'));
    assert.equal(fetches.length, 2);
    handle.release();
    assert.equal(library.usage.models, 2, 'wood is idle, stone stays');
    library.releasePrepared();
    assert.ok(library.loadedBounds('stone'), 'a kept model outlives releasePrepared');
  } finally {
    library.dispose();
    restore();
  }
});

test('a prepared model that nobody uses becomes idle', async () => {
  const { library, restore } = await testLibrary(0); // No idle cache.
  try {
    library.prepare('wood', LOAD_PRIORITY.ahead);
    library.agePrepared();
    library.prepare('stone', LOAD_PRIORITY.ahead);
    library.agePrepared(); // Gives up wood only.
    while (!library.loadedBounds('stone') || library.usage.models > 1) await tick();
    assert.equal(library.loadedBounds('wood'), undefined, 'given up while it loaded');
    library.releasePrepared();
    assert.deepEqual(library.usage, { models: 0, encodedBytes: 0, decodedBytes: 0 });
  } finally {
    library.dispose();
    restore();
  }
});

test('a failed preparation is tried again by the first use', async () => {
  const { library, restore } = await testLibrary();
  const working = globalThis.fetch;
  try {
    globalThis.fetch = async () => new Response('gone', { status: 500 });
    library.prepare('wood', LOAD_PRIORITY.ahead);
    while (library.usage.models > 0) await tick();
    globalThis.fetch = working;
    (await library.acquire('wood')).release();
  } finally {
    library.dispose();
    restore();
  }
});
