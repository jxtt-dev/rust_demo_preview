import * as THREE from 'three';

type Renderer = Pick<THREE.WebGLRenderer, 'compile' | 'initTexture' | 'info'>;
/** The declarations leave out the question whether the driver has finished. */
type Program = THREE.WebGLProgram & { isReady(): boolean };

/** Pixels of textures that one frame uploads. A larger texture goes alone. */
const UPLOAD_PIXELS = 1024 * 1024;

/** Hands loaded models to the GPU before the first frame that shows them: their
 * textures, and the shader of each new kind of material. A base whose models
 * loaded ahead then appears without waiting for either. */
export class GpuWarmup {
  private readonly renderer: Renderer;
  private readonly scene: THREE.Scene;
  private readonly camera: THREE.Camera;
  private readonly kinds = new Set<string>();
  private readonly started = new WeakSet<Program>();
  /** Textures to upload, in the order in which their models loaded. */
  private readonly textures = new Set<THREE.Texture>();

  constructor(renderer: Renderer, scene: THREE.Scene, camera: THREE.Camera) {
    this.renderer = renderer;
    this.scene = scene;
    this.camera = camera;
  }

  /** Prepare a loaded model for instanced drawing. */
  add(root: THREE.Object3D): void {
    const group = new THREE.Group();
    for (const child of root.children) {
      if (!(child instanceof THREE.Mesh) || Array.isArray(child.material)) continue;
      const { geometry, material } = child as THREE.Mesh<THREE.BufferGeometry, THREE.Material>;
      for (const value of Object.values(material)) if (value instanceof THREE.Texture) this.queueUpload(value);
      const kind = shaderKind(material, geometry);
      if (this.kinds.has(kind)) continue;
      this.kinds.add(kind);
      const mesh = new THREE.InstancedMesh(geometry, material, 1);
      mesh.setColorAt(0, new THREE.Color());
      group.add(mesh);
    }
    if (group.children.length) this.renderer.compile(group, this.camera, this.scene);
  }

  /** The work of one frame. Uploading the textures of all new models at once
   * would hold up the picture. */
  step(): void {
    this.uploadTextures();
    this.readShader();
  }

  private queueUpload(texture: THREE.Texture): void {
    if (this.textures.has(texture)) return;
    this.textures.add(texture);
    texture.addEventListener('dispose', this.forget);
  }

  /** A model can unload before its turn. */
  private readonly forget = (event: { target: THREE.Texture }): void => { this.drop(event.target); };

  private drop(texture: THREE.Texture): void {
    this.textures.delete(texture);
    texture.removeEventListener('dispose', this.forget);
  }

  private uploadTextures(): void {
    let pixels = 0;
    for (const texture of this.textures) {
      const image = texture.image as { width?: number; height?: number } | null;
      const size = (image?.width ?? 0) * (image?.height ?? 0);
      if (pixels && pixels + size > UPLOAD_PIXELS) return;
      this.drop(texture);
      this.renderer.initTexture(texture);
      pixels += size;
      if (pixels >= UPLOAD_PIXELS) return;
    }
  }

  /** Read back at most one shader that the driver has finished. The renderer does
   * this at the first use, where the reads of all new shaders add up. */
  private readShader(): void {
    for (const program of (this.renderer.info.programs ?? []) as Program[]) {
      if (this.started.has(program) || !program.isReady()) continue;
      this.started.add(program);
      program.getUniforms();
      return;
    }
  }
}

/** Text that is equal for materials that use the same shader. A difference that it
 * misses costs a late compile, never a wrong picture. */
function shaderKind(material: THREE.Material, geometry: THREE.BufferGeometry): string {
  const maps = Object.entries(material).filter(([, value]) => value instanceof THREE.Texture).map(([name]) => name);
  const { side, alphaTest, alphaToCoverage, transparent, vertexColors, defines } = material as THREE.Material & { defines?: unknown };
  return JSON.stringify([
    material.type, maps, side, alphaTest > 0, alphaToCoverage, transparent, vertexColors, defines, material.customProgramCacheKey(),
    Object.keys(geometry.attributes).sort(),
  ]);
}
