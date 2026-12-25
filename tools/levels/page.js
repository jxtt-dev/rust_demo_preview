// Draws the detail levels of local models next to the full model and finds the
// error from which on each level passes for it. measure.mjs calls `fitLevels`.

import * as THREE from '../../demo_viewer/node_modules/three/build/three.module.js';
import { AssetLibrary, loadCatalogs } from '../../demo_viewer/src/scene/assets.ts';
import { modelParts } from '../../demo_viewer/src/scene/modelParts.ts';

/** Azimuth and elevation of the pictures, in degrees. */
const VIEWS = [[35, 20], [215, 40], [125, 8]];
/** Error in pixels at which the viewer changes to a coarser level. */
const LIMIT = 0.5;
const MAX_SIDE = 512;
/** Below this size of the whole model, in pixels, a level that still differs is given up. */
const TINY = 10;

const renderer = new THREE.WebGLRenderer({ antialias: true, preserveDrawingBuffer: true });
renderer.toneMapping = THREE.NoToneMapping;
// Without the downloaded files, a local model that fails is an error.
const catalog = structuredClone(await loadCatalogs(true));
for (const model of Object.values(catalog.models)) if (model.local) model.url = '';
const library = new AssetLibrary(catalog, new URL('assets/', document.baseURI), 0);
const names = new Map(Object.keys(catalog.models).map(name => [name.toLowerCase(), name]));

/** The same light as in the viewer. */
function newScene() {
  const scene = new THREE.Scene();
  scene.background = new THREE.Color(0x60656c);
  scene.add(new THREE.HemisphereLight(0xddeeff, 0x55605a, 3.1));
  const sun = new THREE.DirectionalLight(0xffffff, 3.5);
  sun.position.set(1200, 2000, 900);
  scene.add(sun);
  return scene;
}

/** Everything that tells two pictures of a model apart, over all views. */
class Difference {
  covered = [0, 0];
  sums = [[0, 0, 0], [0, 0, 0]];
  over8 = 0;
  over32 = 0;
  hue = 0;

  add(full, coarse, side) {
    const block = Math.min(16, Math.max(4, side >> 3));
    const grid = Math.ceil(side / block);
    const blocks = new Float64Array(grid * grid * 8);
    const pictures = [full, coarse];
    for (let i = 0; i < full.length; i += 4) {
      const x = i / 4 % side, y = Math.floor(i / 4 / side);
      const at = 8 * (Math.floor(y / block) * grid + Math.floor(x / block));
      let largest = 0;
      for (let c = 0; c < 3; c++) largest = Math.max(largest, Math.abs(full[i + c] - coarse[i + c]));
      if (largest > 8) this.over8++;
      if (largest > 32) this.over32++;
      pictures.forEach((picture, p) => {
        // The first pixel is a corner, which no model covers.
        let distance = 0;
        for (let c = 0; c < 3; c++) distance += Math.abs(picture[i + c] - full[c]);
        if (distance <= 6) return;
        this.covered[p]++;
        blocks[at + p * 4 + 3]++;
        for (let c = 0; c < 3; c++) {
          this.sums[p][c] += picture[i + c];
          blocks[at + p * 4 + c] += picture[i + c];
        }
      });
    }
    // A part with another tint is lost in the mean of the whole picture.
    for (let i = 0; i < blocks.length; i += 8) {
      if (Math.min(blocks[i + 3], blocks[i + 7]) < block * block * 0.4) continue;
      const shift = [0, 1, 2].map(c => blocks[i + 4 + c] / blocks[i + 7] - blocks[i + c] / blocks[i + 3]);
      const mean = (shift[0] + shift[1] + shift[2]) / 3;
      this.hue = Math.max(this.hue, ...shift.map(value => Math.abs(value - mean)));
    }
  }

  passes(side) {
    const percent = count => 100 * count / Math.max(1, this.covered[0]);
    const mean = p => this.sums[p].map(sum => sum / Math.max(1, this.covered[p]));
    const full = mean(0);
    const shift = Math.max(...mean(1).map((value, c) => Math.abs(value - full[c])));
    const tiny = side <= TINY;
    return percent(this.over8) <= 20 + 200 / side
      && percent(this.over32) <= 3 + 40 / side
      && Math.abs(percent(this.covered[1]) - 100) <= 5 + 60 / side
      && shift <= (tiny ? 10 : 4)
      && (tiny || this.hue <= 6);
  }
}

/** Compare one level with the full model at the size where `error` metres are LIMIT pixels. */
function compare(handle, meshes, parts, level, error) {
  const { min, max } = handle.bounds;
  const box = new THREE.Box3(new THREE.Vector3(...min), new THREE.Vector3(...max));
  const center = box.getCenter(new THREE.Vector3());
  const radius = box.getSize(new THREE.Vector3()).length() / 2;
  const scale = LIMIT / Math.max(error, 1e-6);
  const whole = Math.ceil(2 * radius * scale) + 4;
  const side = Math.max(8, Math.min(MAX_SIDE, whole));
  renderer.setSize(side, side, false);
  const gl = renderer.getContext();
  const half = side / scale / 2;
  const draw = (scene, camera, number) => {
    meshes.forEach((mesh, i) => {
      mesh.geometry = parts[i].levels[number];
      mesh.visible = mesh.geometry.drawRange.count > 0;
    });
    renderer.render(scene, camera);
    const pixels = new Uint8Array(side * side * 4);
    gl.readPixels(0, 0, side, side, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
    return pixels;
  };
  const difference = new Difference();
  for (const [azimuth, elevation] of VIEWS) {
    const [a, e] = [azimuth, elevation].map(THREE.MathUtils.degToRad);
    const camera = new THREE.OrthographicCamera(-half, half, half, -half, 0, radius * 6);
    camera.position.set(Math.sin(a) * Math.cos(e), Math.sin(e), Math.cos(a) * Math.cos(e)).multiplyScalar(radius * 3).add(center);
    camera.lookAt(center);
    const scene = meshes[0].parent;
    difference.add(draw(scene, camera, 0), draw(scene, camera, level), side);
  }
  return { whole, passes: difference.passes(side) };
}

const pause = ms => new Promise(done => setTimeout(done, ms));

/** For each level of a model after the first one: the smallest error, from
 * `share` of the noted one upwards, at which the level passes for the full
 * model, or null when it never does. */
window.fitLevels = async (name, share) => {
  const handle = await library.acquire(names.get(name));
  try {
    // The textures arrive after the model.
    await pause(300);
    const { parts } = modelParts(handle.scene, 'none');
    const scene = newScene();
    const meshes = parts.map(part => {
      const mesh = new THREE.Mesh(part.levels[0], part.material);
      mesh.frustumCulled = false;
      mesh.renderOrder = part.material.userData.renderOrder ?? 0;
      scene.add(mesh);
      return mesh;
    });
    return handle.levels.slice(1).map((level, i) => {
      for (let error = level.error * share; ; error *= Math.SQRT2) {
        const { whole, passes } = compare(handle, meshes, parts, i + 1, error);
        if (passes) return error;
        if (whole <= TINY) return null;
      }
    });
  } finally {
    handle.release();
  }
};
window.ready = true;
