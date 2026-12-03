import * as THREE from 'three';
import type { TerrainData } from '../replay/types.ts';

const GRAY_TERRAIN_HEX = 0x1b1c1e;
const WIRE_HEX = 0x2e3237;
const MAX_ANISOTROPY = 8;

export interface TerrainOptions { visible: boolean; material: 'surface' | 'gray'; wireframe: boolean }

interface Terrain {
  geometry: THREE.BufferGeometry;
  surface: THREE.Mesh;
  wire: THREE.Mesh;
  texture: THREE.Texture;
  bitmap: ImageBitmap;
  color: THREE.MeshStandardMaterial;
  gray: THREE.MeshStandardMaterial;
  line: THREE.MeshBasicMaterial;
}

// Full archive grid: one vertex per height sample.
export function terrainGeometry(data: Pick<TerrainData, 'metadata' | 'heights'>): THREE.BufferGeometry {
  const { metadata: m, heights } = data;
  if (heights.length !== m.width * m.height) throw new Error('Terrain height length mismatch');
  const positions = new Float32Array(m.width * m.height * 3);
  const uv = new Float32Array(m.width * m.height * 2);
  const indices = new Uint32Array((m.width - 1) * (m.height - 1) * 6);
  for (let row = 0; row < m.height; row++) {
    for (let column = 0; column < m.width; column++) {
      const k = row * m.width + column;
      positions[k * 3] = -(m.origin[0] + column * m.stepX[0] + row * m.stepZ[0]);
      positions[k * 3 + 1] = m.origin[1] + column * m.stepX[1] + row * m.stepZ[1] + heights[k];
      positions[k * 3 + 2] = m.origin[2] + column * m.stepX[2] + row * m.stepZ[2];
      uv[k * 2] = column / (m.width - 1);
      uv[k * 2 + 1] = row / (m.height - 1);
    }
  }
  // Write each cell's two triangles straight into the index array.
  let offset = 0;
  const winding = m.stepX[0] * m.stepZ[2] - m.stepX[2] * m.stepZ[0] > 0;
  for (let row = 0; row < m.height - 1; row++) {
    for (let column = 0; column < m.width - 1; column++) {
      const a = row * m.width + column;
      const b = a + 1;
      const c = a + m.width;
      const d = c + 1;
      if (winding) {
        indices[offset] = a;
        indices[offset + 1] = b;
        indices[offset + 2] = c;
        indices[offset + 3] = b;
        indices[offset + 4] = d;
        indices[offset + 5] = c;
      } else {
        indices[offset] = a;
        indices[offset + 1] = c;
        indices[offset + 2] = b;
        indices[offset + 3] = b;
        indices[offset + 4] = c;
        indices[offset + 5] = d;
      }
      offset += 6;
    }
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.BufferAttribute(positions, 3));
  geometry.setAttribute('uv', new THREE.BufferAttribute(uv, 2));
  geometry.setIndex(new THREE.BufferAttribute(indices, 1));
  geometry.computeVertexNormals();
  geometry.computeBoundingSphere();
  return geometry;
}

// Apply terrain visibility/material/wireframe gating.
export function applyTerrainOptions(
  terrain: { surface: THREE.Mesh; wire: THREE.Mesh; color: THREE.MeshStandardMaterial; gray: THREE.MeshStandardMaterial },
  options: TerrainOptions,
): void {
  terrain.surface.visible = options.visible;
  terrain.surface.material = options.material === 'surface' ? terrain.color : terrain.gray;
  terrain.wire.visible = options.visible && options.wireframe;
}

/** Terrain mesh, texture, and material lifecycle. */
export class TerrainLayer {
  private readonly scene: THREE.Scene;
  private readonly renderer: THREE.WebGLRenderer;
  private readonly frameCenter: (center: THREE.Vector3) => void;
  private terrain?: Terrain;
  private generation = 0;
  private disposed = false;
  private optionsValue: TerrainOptions = { visible: true, material: 'surface', wireframe: false };

  constructor(scene: THREE.Scene, renderer: THREE.WebGLRenderer, frameCenter: (center: THREE.Vector3) => void) {
    this.scene = scene;
    this.renderer = renderer;
    this.frameCenter = frameCenter;
  }

  get options(): TerrainOptions { return this.optionsValue; }

  async set(data: TerrainData | null): Promise<void> {
    const generation = ++this.generation;
    this.remove();
    if (!data || this.disposed) return;
    const bitmap = await createImageBitmap(new Blob([new Uint8Array(data.surface)], { type: 'image/png' }), { imageOrientation: 'none', premultiplyAlpha: 'none' });
    if (generation !== this.generation || this.disposed) { bitmap.close(); return; }
    if (bitmap.width !== data.metadata.surfaceWidth || bitmap.height !== data.metadata.surfaceHeight) {
      bitmap.close();
      throw new Error('Decoded terrain PNG dimensions mismatch');
    }
    let geometry: THREE.BufferGeometry;
    try {
      geometry = terrainGeometry(data);
    } catch (error) {
      bitmap.close();
      throw error;
    }
    const texture = new THREE.Texture(bitmap);
    texture.flipY = false;
    texture.colorSpace = THREE.SRGBColorSpace;
    texture.generateMipmaps = true;
    texture.minFilter = THREE.LinearMipmapLinearFilter;
    texture.magFilter = THREE.LinearFilter;
    texture.anisotropy = Math.min(MAX_ANISOTROPY, this.renderer.capabilities.getMaxAnisotropy());
    texture.wrapS = texture.wrapT = THREE.ClampToEdgeWrapping;
    texture.needsUpdate = true;
    const offset = { polygonOffset: true, polygonOffsetFactor: 1, polygonOffsetUnits: 1, roughness: 1, metalness: 0 };
    const color = new THREE.MeshStandardMaterial({ map: texture, ...offset });
    // sRGB gray to match the sRGB scene background above.
    const gray = new THREE.MeshStandardMaterial({ color: new THREE.Color().setHex(GRAY_TERRAIN_HEX, THREE.SRGBColorSpace), ...offset });
    // Declare the hex as linear so the wireframe stays light. An sRGB color
    // would be converted to linear and render darker.
    const line = new THREE.MeshBasicMaterial({ color: new THREE.Color().setHex(WIRE_HEX, THREE.LinearSRGBColorSpace), wireframe: true });
    const surface = new THREE.Mesh(geometry, color);
    const wire = new THREE.Mesh(geometry, line);
    this.terrain = { geometry, texture, bitmap, color, gray, line, surface, wire };
    this.scene.add(surface, wire);
    this.applyOptions();
    this.frameCenter(geometry.boundingSphere!.center);
  }

  setOptions(options: Partial<TerrainOptions>): void {
    this.optionsValue = { ...this.optionsValue, ...options };
    this.applyOptions();
  }

  /** Drop the current terrain and reject any terrain that is still decoding. */
  clear(): void {
    this.generation++;
    this.remove();
  }

  dispose(): void {
    this.disposed = true;
    this.clear();
  }

  private applyOptions(): void {
    if (this.terrain) applyTerrainOptions(this.terrain, this.optionsValue);
  }

  private remove(): void {
    const terrain = this.terrain;
    if (!terrain) return;
    this.scene.remove(terrain.surface, terrain.wire);
    terrain.geometry.dispose();
    terrain.texture.dispose();
    terrain.bitmap.close();
    terrain.color.dispose();
    terrain.gray.dispose();
    terrain.line.dispose();
    this.terrain = undefined;
  }
}
