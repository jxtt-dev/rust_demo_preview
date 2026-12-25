import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { alphaRule, applyAlphaRule, applyModelAlpha } from '../../src/scene/materialAlpha.ts';
import { MATERIAL_ALPHA, MODEL_ALPHA } from '../../src/scene/materialAlphaData.ts';
import { InstanceBatch } from '../../src/scene/instanceBatch.ts';
import { CullView } from '../../src/scene/cullView.ts';
import { flattenModel } from '../../src/scene/modelParts.ts';
import { SharedResources, type ImageParser } from '../../src/scene/sharedResources.ts';

const named = (name: string): THREE.MeshStandardMaterial => {
  const material = new THREE.MeshStandardMaterial();
  material.name = name;
  return material;
};

test('alpha rules match the exported material name and prefer the model override', () => {
  assert.equal(alphaRule('chainlink_bldblock_export', 'x.glb')?.mode, 'mask');
  assert.equal(alphaRule('glass', 'x.glb')?.mode, 'blend');
  assert.equal(alphaRule('no such material', 'x.glb'), undefined);
  assert.equal(alphaRule('constructor', 'x.glb'), undefined, 'object members are not materials');
  const name = 'conc_metal_stains_quarry_export';
  assert.equal(alphaRule(name, 'x.glb')?.mode, 'mask');
  assert.equal(alphaRule(name, 'assets/prefabs/Deployable/windmill/electric.windmill.small.glb')?.mode, 'blend');
  assert.equal(alphaRule(name, 'assets/prefabs/Deployable/Water Catcher/water_catcher_large.glb')?.mode, undefined);
});

test('the generated table holds only usable, non-default rules', () => {
  const rules = [...Object.values(MATERIAL_ALPHA), ...Object.values(MODEL_ALPHA).flatMap(entry => Object.values(entry))];
  assert.ok(rules.length > 200);
  for (const rule of Object.values(MATERIAL_ALPHA)) assert.ok(Object.keys(rule).length > 0);
  for (const rule of rules) {
    assert.equal(rule.cutoff !== undefined, rule.mode === 'mask');
    if (rule.cutoff !== undefined) assert.ok(rule.cutoff > 0 && rule.cutoff <= 1);
    if (rule.opacity !== undefined) assert.ok(rule.mode === 'blend' && rule.opacity > 0 && rule.opacity <= 1);
    if (rule.coverage !== undefined) assert.ok(rule.mode === 'mask' && rule.coverage > 0);
  }
});

test('a mask stays in the opaque pass and a blend does not write depth', () => {
  const mask = named('fence');
  applyAlphaRule(mask, { mode: 'mask', cutoff: 1, doubleSided: true });
  assert.equal(mask.transparent, false);
  assert.equal(mask.alphaToCoverage, true);
  assert.equal(mask.side, THREE.DoubleSide);
  assert.ok(mask.alphaTest > 0.9 && mask.alphaTest < 1, 'solid texels pass a cutoff of 1');
  const shader = { uniforms: {} as Record<string, THREE.IUniform>, vertexShader: '', fragmentShader: THREE.ShaderLib.standard.fragmentShader };
  mask.onBeforeCompile(shader as THREE.WebGLProgramParametersWithUniforms, undefined as never);
  assert.ok(shader.fragmentShader.includes('maskEdge'), 'the shader still has the chunk that the mask replaces');
  assert.equal(shader.uniforms.alphaCoverage.value, 1);

  const decal = named('decal');
  applyAlphaRule(decal, { mode: 'blend', opacity: 0.5, decal: true });
  assert.deepEqual([decal.transparent, decal.depthWrite, decal.opacity, decal.polygonOffset, decal.side],
    [true, false, 0.5, true, THREE.FrontSide]);

  const declared = named('declared');
  declared.alphaTest = 0.3;
  applyAlphaRule(declared, { mode: 'blend' });
  assert.equal(declared.transparent, false, 'a model that declares its own alpha mode keeps it');
});

test('hidden layers leave the model, but never empty it', () => {
  const model = (...names: string[]): THREE.Group => {
    const group = new THREE.Group();
    for (const name of names) group.add(new THREE.Mesh(new THREE.BoxGeometry(), named(name)));
    applyModelAlpha(group, 'x.glb');
    return flattenModel(group, 'none', material => material);
  };
  assert.equal(model('faberge_egg_c_normals_export', 'shell').children.length, 1);
  const only = model('faberge_egg_c_normals_export').children;
  assert.equal(only.length, 1);
  assert.equal(((only[0] as THREE.Mesh).material as THREE.Material).visible, true);
});

test('blended instances draw from back to front', () => {
  const glass = named('pane');
  applyAlphaRule(glass, { mode: 'blend' });
  const source = new THREE.Group();
  source.add(new THREE.Mesh(new THREE.PlaneGeometry(), glass));
  const batch = new InstanceBatch(new THREE.Group(), source);
  for (const z of [-5, -30, -10, -20]) batch.set(`${z}`, new THREE.Matrix4().makeTranslation(0, 0, z), new THREE.Color(1, 1, 1));
  const camera = new THREE.PerspectiveCamera(60, 1, 0.1, 100);
  const view = new CullView();
  const order = (): number[] => {
    view.update(camera);
    batch.cull(view);
    const matrix = new THREE.Matrix4();
    return Array.from({ length: batch.visibleCount }, (_, i) => { batch.meshes[0].getMatrixAt(i, matrix); return matrix.elements[14]; });
  };
  assert.deepEqual(order(), [-30, -20, -10, -5]);
  camera.position.z = -40;
  camera.rotation.y = Math.PI;
  assert.deepEqual(order(), [-5, -10, -20, -30], 'the order follows the camera');
  batch.dispose();
});

test('equal materials are shared and freed after the last model', () => {
  const shared = new SharedResources();
  const image = new THREE.Texture().source;
  const make = (alpha: Parameters<typeof applyAlphaRule>[1]): THREE.MeshStandardMaterial => {
    const material = named('metal');
    material.map = new THREE.Texture();
    material.map.source = image;
    applyAlphaRule(material, alpha);
    return material;
  };
  const [a, b, c] = [shared.lease(), shared.lease(), shared.lease()];
  const first = a.material(make({ doubleSided: true }));
  let disposed = 0;
  first.addEventListener('dispose', () => disposed++);
  assert.equal(b.material(make({ doubleSided: true })), first);
  assert.notEqual(c.material(make({ mode: 'mask', cutoff: 0.5 })), first, 'other settings need another material');
  assert.notEqual(c.material(make({ mode: 'mask', cutoff: 0.6 })), c.material(make({ mode: 'mask', cutoff: 0.5 })));
  a.release();
  a.release();
  assert.equal(disposed, 0, 'the second model still uses the material');
  b.release();
  assert.equal(disposed, 1);
  c.release();
  assert.equal(shared.usage.materials, 0);
});

test('models with the same image bytes decode it once', async () => {
  const shared = new SharedResources();
  let decodes = 0;
  const parser = (byte: number): ImageParser => ({
    json: { images: [{ bufferView: 0, mimeType: 'image/webp' }] },
    getDependency: async () => new Uint8Array([byte, 2, 3]).buffer,
    loadImageSource: async () => { decodes++; return new THREE.Texture(); },
  });
  const load = async (byte: number) => {
    const lease = shared.lease();
    const own = parser(byte);
    lease.shareImages(own);
    return { lease, texture: await own.loadImageSource(0, null) };
  };
  const [a, b, other] = await Promise.all([load(1), load(1), load(9)]);
  assert.equal(decodes, 2);
  assert.equal(a.texture.source, b.texture.source);
  assert.notEqual(a.texture, b.texture, 'each model configures its own texture');
  assert.notEqual(a.texture.source, other.texture.source);
  a.lease.release();
  assert.equal(shared.usage.images, 2);
  b.lease.release();
  other.lease.release();
  assert.equal(shared.usage.images, 0);
});
