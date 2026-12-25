import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { GpuWarmup } from '../../src/scene/gpuWarmup.ts';

function setup() {
  const compiled: THREE.InstancedMesh[] = [];
  const uploaded: THREE.Texture[] = [];
  const programs: { ready: boolean; reads: number; isReady(): boolean; getUniforms(): void }[] = [];
  const renderer = {
    compile: (group: THREE.Object3D) => { compiled.push(...group.children as THREE.InstancedMesh[]); return new Set<THREE.Material>(); },
    initTexture: (texture: THREE.Texture) => { uploaded.push(texture); },
    info: { programs },
  } as unknown as ConstructorParameters<typeof GpuWarmup>[0];
  return { compiled, uploaded, programs, warmup: new GpuWarmup(renderer, new THREE.Scene(), new THREE.Camera()) };
}

function model(...materials: THREE.Material[]): THREE.Group {
  const root = new THREE.Group();
  for (const material of materials) root.add(new THREE.Mesh(new THREE.BoxGeometry(), material));
  return root;
}

test('each kind of material is compiled once, as an instanced mesh with colours', () => {
  const { compiled, uploaded, warmup } = setup();
  const plain = new THREE.MeshStandardMaterial();
  warmup.add(model(plain, new THREE.MeshStandardMaterial({ color: 0xff0000 })));
  assert.deepEqual(compiled.map(mesh => mesh.material), [plain]);
  assert.ok(compiled[0].isInstancedMesh && compiled[0].instanceColor);
  const mapped = new THREE.MeshStandardMaterial({ map: new THREE.Texture() });
  const cut = new THREE.MeshStandardMaterial({ map: new THREE.Texture(), alphaTest: 0.5 });
  warmup.add(model(mapped, plain, cut));
  assert.deepEqual(compiled.slice(1).map(mesh => mesh.material), [mapped, cut]);
  assert.deepEqual(uploaded, []);
  warmup.step();
  assert.deepEqual(uploaded, [mapped.map, cut.map]);
});

test('a frame uploads about one large texture, and none of an unloaded model', () => {
  const { uploaded, warmup } = setup();
  const sized = (size: number): THREE.Texture => Object.assign(new THREE.Texture(), { image: { width: size, height: size } });
  const [large, gone, small, tiny, last] = [sized(2048), sized(256), sized(512), sized(512), sized(1024)];
  warmup.add(model(...[large, gone, small, tiny, last, large].map(map => new THREE.MeshStandardMaterial({ map }))));
  gone.dispose();
  warmup.step();
  assert.deepEqual(uploaded, [large]);
  warmup.step();
  assert.deepEqual(uploaded, [large, small, tiny]);
  warmup.step();
  warmup.step();
  assert.deepEqual(uploaded, [large, small, tiny, last]);
});

test('a step reads one finished shader once', () => {
  const { programs, warmup } = setup();
  const program = (ready: boolean) => ({ ready, reads: 0, isReady() { return this.ready; }, getUniforms() { this.reads++; } });
  programs.push(program(false), program(true), program(true));
  const reads = (): number[] => programs.map(entry => entry.reads);
  warmup.step();
  assert.deepEqual(reads(), [0, 1, 0]);
  warmup.step();
  warmup.step();
  assert.deepEqual(reads(), [0, 1, 1]);
  programs[0].ready = true;
  warmup.step();
  warmup.step();
  assert.deepEqual(reads(), [1, 1, 1]);
});
