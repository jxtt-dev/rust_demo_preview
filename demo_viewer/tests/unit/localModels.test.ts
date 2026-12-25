import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { AssetLibrary } from '../../src/scene/assets.ts';
import type { AssetCatalog, ModelAsset } from '../../src/scene/assets.ts';
import { checkLocalCatalog, mergeCatalogs, type LocalCatalog } from '../../src/scene/localCatalog.ts';
import { BLOCKS, parseLocalModel, parseLocalTexture, type Look, type LookLayer, type TextureUse } from '../../src/scene/localFiles.ts';
import { localMaterial } from '../../src/scene/localMaterial.ts';
import { LOAD_PRIORITY } from '../../src/scene/loadQueue.ts';
import { modelParts } from '../../src/scene/modelParts.ts';

const COLOR: TextureUse = { id: `${'a'.repeat(32)}s`, channels: 'rgba', format: BLOCKS.BC7 };
const NORMAL: TextureUse = { id: `${'b'.repeat(32)}l`, channels: 'rg11', format: BLOCKS.BC5 };
const LOOK: Look = {
  name: 'wood', mode: 'opaque', cutoff: 0.5, doubleSided: false, decal: false, color: [0.5, 0.25, 1, 1], uv: [2, 1, 0, 0.5],
  map: COLOR, normalMap: NORMAL, normalScale: 1, occlusionMap: null, occlusionStrength: 1, surfaceMap: null,
  specularWorkflow: false, smoothness: 0.5, metalness: 0, specular: [0, 0, 0], emission: [0, 0, 0], emissionMap: null,
  vertexColors: false, layers: [],
};
const LAYER: LookLayer = { map: COLOR, uv: [1, 1, 0, 0], mapSecond: false, color: [1, 1, 1, 1], mask: null, maskUv: [1, 1, 0, 0], maskSecond: true, invert: false, vertex: 2, factor: 1, falloff: 1 };

/** A model file of one square with a second level of one triangle. */
function modelFile(look: Look = LOOK, change: (record: Record<string, unknown>, part: Record<string, unknown>) => void = () => {}): Uint8Array<ArrayBuffer> {
  const position = new Float32Array([0, 0, 0, 1, 0, 0, 1, 1, 0, 0, 1, 0]);
  const normal = new Int16Array(16).fill(32767);
  const uv = new Float32Array(8);
  const index = new Uint16Array([0, 1, 2, 0, 2, 3, 0, 1, 2, 0]);
  const blocks = [position, normal, uv, index];
  const offsets = blocks.map((_, at) => blocks.slice(0, at).reduce((sum, block) => sum + block.byteLength, 0));
  const part = { material: 0, vertices: 4, position: offsets[0], normal: offsets[1], uv: offsets[2], uv1: null, color: null, paint: null, index: offsets[3], wide: false, levels: [[0, 6], [6, 3]] };
  const record = { min: [0, 0, 0], max: [1, 1, 0], levels: [{ error: 0, triangles: 2 }, { error: 0.25, triangles: 1 }], materials: [look], parts: [part] };
  change(record, part);
  let text = JSON.stringify(record);
  text = text.padEnd(Math.ceil(text.length / 4) * 4);
  const file = new Uint8Array(16 + text.length + blocks.reduce((sum, block) => sum + block.byteLength, 0));
  file.set(new TextEncoder().encode('RDPM'));
  new DataView(file.buffer).setUint32(4, 1, true);
  new DataView(file.buffer).setUint32(8, text.length, true);
  file.set(new TextEncoder().encode(text), 16);
  blocks.forEach((block, at) => file.set(new Uint8Array(block.buffer), 16 + text.length + offsets[at]));
  return file;
}

function textureFile(format: number = BLOCKS.BC7): Uint8Array<ArrayBuffer> {
  const head = new Uint32Array(8 + 4 * 2);
  head.set([0x54504452, 1, format, 1, 2]);
  head.set([8, 8, 64, 64, 4, 4, 128, 16], 8);
  const file = new Uint8Array(144);
  file.set(new Uint8Array(head.buffer));
  return file;
}

test('a model file gives views into itself and its levels', () => {
  const file = modelFile();
  const model = parseLocalModel(file.buffer);
  assert.deepEqual(model.levels.map(level => level.error), [0, 0.25]);
  const [part] = model.parts;
  assert.equal(part.position.buffer, file.buffer);
  assert.deepEqual([...part.position.subarray(3, 6)], [1, 0, 0]);
  assert.deepEqual([...part.index], [0, 1, 2, 0, 2, 3, 0, 1, 2]);
  assert.equal(part.uv1, undefined);
  assert.equal(part.paint, undefined);
});

test('damaged model files are refused', () => {
  const good = modelFile();
  assert.throws(() => parseLocalModel(new ArrayBuffer(8)), /invalid local model/);
  for (const at of [0, 4, 9]) {
    const file = good.slice();
    file[at] ^= 0x7f;
    assert.throws(() => parseLocalModel(file.buffer), `byte ${at}`);
  }
  assert.throws(() => parseLocalModel(good.slice(0, good.length - 8).buffer), 'cut off');
  const broken: Parameters<typeof modelFile>[1][] = [
    (_, part) => { part.material = 3; },
    (_, part) => { part.levels = [[0, 6]]; },
    (_, part) => { part.vertices = 4000; },
    (_, part) => { part.levels = [[0, 6], [600, 3]]; },
    record => { record.parts = []; },
    record => { record.levels = []; },
  ];
  for (const change of broken) assert.throws(() => parseLocalModel(modelFile(LOOK, change).buffer));
  // A layer without the painted data would cover everything.
  assert.throws(() => parseLocalModel(modelFile({ ...LOOK, layers: [LAYER] }).buffer), /model part/);
});

test('a texture file gives its mips, and a damaged one is refused', () => {
  const texture = parseLocalTexture(textureFile().buffer);
  assert.equal(texture.srgb, true);
  assert.deepEqual(texture.mips.map(({ width, data }) => [width, data.byteLength]), [[8, 64], [4, 16]]);
  assert.throws(() => parseLocalTexture(textureFile(3).buffer), /texture header/);
  assert.throws(() => parseLocalTexture(textureFile().slice(0, 100).buffer));
  assert.throws(() => parseLocalTexture(new ArrayBuffer(4)));
});

test('a material asks for its base first and keeps one program for most looks', () => {
  const plain = localMaterial(LOOK);
  assert.deepEqual(plain.base, [COLOR]);
  assert.deepEqual(plain.details, [NORMAL]);
  assert.deepEqual(plain.material.map!.repeat.toArray(), [2, 1]);
  assert.deepEqual(plain.material.map!.offset.toArray(), [0, 0.5]);
  assert.equal(plain.material.color.g, 0.25);
  const program = (look: Look): string => localMaterial(look).material.customProgramCacheKey();
  assert.equal(program({ ...LOOK, map: null, emission: [1, 0, 0], metalness: 1, specularWorkflow: true }), program(LOOK));
  assert.notEqual(program({ ...LOOK, layers: [LAYER] }), program(LOOK));
  const glass = localMaterial({ ...LOOK, mode: 'blend', color: [1, 1, 1, 0.25] }).material;
  assert.equal(glass.transparent, true);
  assert.equal(glass.opacity, 0.25);
  assert.equal(localMaterial({ ...LOOK, doubleSided: true }).material.side, THREE.DoubleSide);
});

const asset = (url: string, extra: Partial<ModelAsset> = {}): ModelAsset => ({ url, bytes: 1, sha256: '0'.repeat(64), correction: 'mesh-z-negate', ...extra });
const downloaded: AssetCatalog = {
  version: 1, revision: 'set', prefabRevision: 'set', source: { url: 'https://example.test', revision: 'set' },
  gradeTokens: { '1': 'wood' }, skinTokens: {},
  models: { 'assets/Wall/Wood.glb': asset('models/wood.glb'), 'assets/old.glb': asset('models/old.glb') },
  bindings: { '1:wood': { model: 'assets/Wall/Wood.glb', match: 'alias' }, '2:default': { model: 'assets/old.glb', match: 'alias' }, '3:default': { model: 'assets/old.glb', match: 'alias' } },
  prefabs: {},
};
const local: LocalCatalog = {
  version: 1, stamp: '7-1', gradeTokens: {}, skinTokens: {},
  models: ['assets/new.glb', 'assets/wall/wood.glb'],
  bindings: { '1:wood': { model: 'assets/wall/wood.glb', match: 'alias' }, '2:default': { model: 'assets/new.glb', match: 'alias' }, '4:default': { model: 'assets/unlisted.glb', match: 'alias' } },
  prefabs: {},
};

test('both catalogs join, and the downloaded file stays as the reserve', () => {
  const { models, bindings } = mergeCatalogs(downloaded, local, 'rev');
  assert.deepEqual(models['assets/Wall/Wood.glb'], asset('models/wood.glb', { local: 'assets/wall/wood' }));
  assert.equal(bindings['1:wood'].model, 'assets/Wall/Wood.glb');
  assert.equal(bindings['2:default'].model, 'assets/new.glb', 'the choice of the game counts');
  assert.equal(models['assets/new.glb'].url, 'models/old.glb', 'with what the set shows as its reserve');
  assert.equal(models['assets/new.glb'].local, 'assets/new');
  assert.equal(models['assets/old.glb'].local, undefined);
  assert.equal(bindings['3:default'].model, 'assets/old.glb', 'only the set has it');
  assert.equal(bindings['4:default'], undefined);
});

test('the game alone is enough', () => {
  const { models, source, revision } = mergeCatalogs(undefined, local, 'rev');
  assert.deepEqual(models['assets/new.glb'], { url: '', bytes: 0, sha256: '', correction: 'none', local: 'assets/new' });
  assert.equal(source.revision, 'rev');
  assert.equal(revision, '7-1');
});

test('a local catalog with odd names is refused', () => {
  assert.equal(checkLocalCatalog(local), local);
  for (const change of [{ version: 2 }, { models: ['../secret.glb'] }, { models: ['assets/Upper.glb'] }, { stamp: 7 }, { bindings: undefined }]) {
    assert.throws(() => checkLocalCatalog({ ...local, ...change }), /invalid local catalog/);
  }
  assert.throws(() => checkLocalCatalog(null), /invalid local catalog/);
});

/** Run with a server that answers these paths and nothing else. */
async function serving(files: Record<string, Uint8Array<ArrayBuffer>>, run: (library: AssetLibrary, asked: string[]) => Promise<void>, models: Record<string, ModelAsset>): Promise<void> {
  const original = globalThis.fetch;
  const asked: string[] = [];
  globalThis.fetch = async (input: RequestInfo | URL) => {
    const { pathname } = new URL(String(input));
    asked.push(pathname);
    const file = files[pathname];
    return file ? new Response(file, { status: 200 }) : new Response('no', { status: 404 });
  };
  const library = new AssetLibrary({ ...downloaded, models, bindings: {} }, new URL('https://example.test/assets/'));
  try { await run(library, asked); } finally {
    library.dispose();
    globalThis.fetch = original;
  }
}

const LOCAL_ONLY: ModelAsset = { url: '', bytes: 0, sha256: '', correction: 'none', local: 'assets/a b' };
const MODEL_PATH = '/local/model/assets/a%20b';
const TEXTURE_PATH = `/local/texture/${COLOR.id}`;

test('a local model draws with its levels, and models share their textures', () => serving(
  { [MODEL_PATH]: modelFile(), '/local/model/assets/c': modelFile({ ...LOOK, name: 'other' }), [TEXTURE_PATH]: textureFile() },
  async (library, asked) => {
    const [handle, other] = await Promise.all([library.acquire('one'), library.acquire('two')]);
    assert.deepEqual(handle.levels.map(level => level.triangles), [2, 1]);
    assert.deepEqual(handle.bounds, { min: [0, 0, 0], max: [1, 1, 0] });
    const { parts: [part] } = modelParts(handle.scene, handle.model.correction);
    assert.deepEqual(part.levels.map(level => [level.drawRange.start, level.drawRange.count]), [[0, 6], [6, 3]]);
    assert.equal(part.levels[0].index, part.levels[1].index);
    assert.ok((part.material as THREE.MeshStandardMaterial).map instanceof THREE.CompressedTexture);
    assert.equal(asked.filter(path => path === TEXTURE_PATH).length, 1);
    handle.release();
    other.release();
  },
  { one: LOCAL_ONLY, two: { ...LOCAL_ONLY, local: 'assets/c' } },
));

test('a local model that loads ahead is ready at its first use', () => serving(
  { [MODEL_PATH]: modelFile(), [TEXTURE_PATH]: textureFile() },
  async (library, asked) => {
    const ready = new Promise<THREE.Group>(resolve => { library.onLoaded = resolve; });
    library.prepare('one', LOAD_PRIORITY.common);
    const root = await ready;
    const { parts: [part] } = modelParts(root, 'none');
    // The place in the draw order follows the model, not the time of loading.
    assert.equal(typeof part.material.userData.drawOrder, 'number');
    assert.equal(part.levels[0].userData.drawOrder, part.levels[1].userData.drawOrder);
    assert.deepEqual(library.loadedBounds('one'), { min: [0, 0, 0], max: [1, 1, 0] });
    const requests = asked.length;
    const handle = await library.acquire('one');
    assert.equal(handle.scene, root);
    assert.equal(asked.length, requests);
    handle.release();
  },
  { one: LOCAL_ONLY },
));

test('a missing or damaged local model falls back to the downloaded file', () => serving(
  { [MODEL_PATH]: modelFile().slice(0, 40), [TEXTURE_PATH]: textureFile() },
  async (library, asked) => {
    await assert.rejects(library.acquire('one'), 'nothing else to show');
    // The set's file is missing too, but it was asked for.
    await assert.rejects(library.acquire('two'), /404/);
    assert.ok(asked.includes('/assets/models/wood.glb'));
  },
  { one: LOCAL_ONLY, two: asset('models/wood.glb', { local: 'assets/a b' }) },
));

test('a model whose texture is missing counts as failed', () => serving(
  { [MODEL_PATH]: modelFile() },
  library => assert.rejects(library.acquire('one')),
  { one: LOCAL_ONLY },
));
