import * as THREE from 'three';
import { setDrawOrder } from './drawOrder.ts';
import { boundingSphere } from './geometryMath.ts';
import { parseLocalModel, parseLocalTexture, type LocalModel, type LocalPart, type Look, type TextureUse } from './localFiles.ts';
import { disposeLocalMaterial, localMaterial, localTexture, type LocalMaterial } from './localMaterial.ts';
import { LOAD_PRIORITY, type LoadPriority } from './loadQueue.ts';
import { flatGroup, type ModelLevel, type ModelPart } from './modelParts.ts';
import { RefPool } from './sharedResources.ts';
import type { Vec3 } from '../replay/types.ts';

/** Largest model file that the page accepts. */
const MAX_MODEL_BYTES = 256 * 1024 * 1024;
/** A texture of 4096 pixels with 16 bytes per block and its mips. */
const MAX_TEXTURE_BYTES = 24 * 1024 * 1024;
/** Longer side of a loaded texture, in pixels. The downloaded models have
 * textures of the same size. */
export const LOCAL_TEXTURE_LIMIT = 512;

/** A model that is ready to draw. */
export interface LoadedModel {
  readonly root: THREE.Group;
  readonly min: Vec3;
  readonly max: Vec3;
  readonly levels: readonly ModelLevel[];
  /** Memory of geometry and textures, counting shared textures for every user. */
  readonly bytes: number;
  /** Give back the shared materials. The geometry belongs to the caller. */
  release(): void;
}

/** Fetches files below a given size, the most urgent one first. */
export interface FileSource {
  fetch(url: URL, maximum: number, priority: LoadPriority): Promise<Uint8Array<ArrayBuffer>>;
  /** Make a waiting file at least this urgent. */
  raise(url: URL, priority: LoadPriority): void;
}

/** A model that is loading. */
interface Request {
  priority: LoadPriority;
  /** Its files, which become more urgent together with it. */
  readonly files: URL[];
}

interface PooledMaterial extends LocalMaterial {
  /** Settles when the first picture can use the material. */
  readonly ready: Promise<void>;
  bytes: number;
  readonly held: string[];
  dropped: boolean;
}

function levelGeometries(part: LocalPart): THREE.BufferGeometry[] {
  const attributes: Record<string, THREE.BufferAttribute> = {
    position: new THREE.BufferAttribute(part.position, 3),
    normal: new THREE.BufferAttribute(part.normal, 4, true),
    uv: new THREE.BufferAttribute(part.uv, 2),
  };
  if (part.uv1) attributes.uv1 = new THREE.BufferAttribute(part.uv1, 2);
  if (part.color) attributes.color = new THREE.BufferAttribute(part.color, 4, true);
  if (part.paint) attributes.paint = new THREE.BufferAttribute(part.paint, 4, true);
  const index = new THREE.BufferAttribute(part.index, 1);
  const sphere = boundingSphere(part.position);
  return part.levels.map(([first, count]) => {
    const geometry = new THREE.BufferGeometry();
    for (const [name, attribute] of Object.entries(attributes)) geometry.setAttribute(name, attribute);
    geometry.setIndex(index);
    geometry.setDrawRange(first, count);
    geometry.boundingSphere = sphere;
    return geometry;
  });
}

/** Models that the launcher reads from an installed game. Materials and textures
 * are shared between models. */
export class LocalModels {
  private readonly baseUrl: URL;
  private readonly files: FileSource;
  private readonly requests = new Map<string, Request>();
  private readonly changed: () => void;
  private readonly textures = new RefPool<Promise<THREE.CompressedTexture>>(texture => {
    void texture.then(loaded => loaded.dispose(), () => {});
  });
  private readonly materials = new RefPool<PooledMaterial>(entry => {
    entry.dropped = true;
    disposeLocalMaterial(entry);
    for (const id of entry.held) this.textures.release(id);
  });

  /** `changed` runs when a texture arrives after its model was shown. */
  constructor(baseUrl: URL, files: FileSource, changed: () => void = () => {}) {
    this.baseUrl = baseUrl;
    this.files = files;
    this.changed = changed;
  }

  get usage(): Readonly<{ textures: number; materials: number }> {
    return { textures: this.textures.size, materials: this.materials.size };
  }

  /** Make a loading model at least this urgent. */
  raise(name: string, priority: LoadPriority): void {
    const request = this.requests.get(name);
    if (!request || request.priority <= priority) return;
    request.priority = priority;
    for (const url of request.files) this.files.raise(url, priority);
  }

  /** Load a model with the textures that its first picture needs. */
  async load(name: string, priority: LoadPriority): Promise<LoadedModel> {
    const url = new URL(`model/${name.split('/').map(encodeURIComponent).join('/')}`, this.baseUrl);
    const request: Request = { priority, files: [url] };
    this.requests.set(name, request);
    try {
      const file = await this.files.fetch(url, MAX_MODEL_BYTES, priority);
      return await this.build(parseLocalModel(file.buffer), request);
    } finally {
      this.requests.delete(name);
    }
  }

  private async build(model: LocalModel, request: Request): Promise<LoadedModel> {
    const keys: string[] = [];
    let released = false;
    const release = (): void => {
      if (released) return;
      released = true;
      for (const key of keys) this.materials.release(key);
    };
    try {
      const materials = model.materials.map(look => {
        const key = JSON.stringify(look);
        keys.push(key);
        const material = this.materials.acquire(key, () => this.createMaterial(look, key, request.priority));
        // Another model may have asked for these textures less urgently.
        for (const { id } of material.base) {
          const url = this.textureUrl(id);
          request.files.push(url);
          this.files.raise(url, request.priority);
        }
        return material;
      });
      await Promise.all(materials.map(material => material.ready));
      const white = new THREE.Color(0xffffff);
      const parts = model.parts.map((part): ModelPart => {
        const levels = levelGeometries(part);
        return { geometry: levels[0], levels, material: materials[part.material].material, color: white };
      });
      const bytes = materials.reduce((sum, material) => sum + material.bytes, model.bytes);
      return { root: flatGroup(parts), min: model.min, max: model.max, levels: model.levels, bytes, release };
    } catch (error) {
      release();
      throw error;
    }
  }

  private createMaterial(look: Look, key: string, priority: LoadPriority): PooledMaterial {
    const built = localMaterial(look);
    setDrawOrder(built.material, key);
    const entry: PooledMaterial = { ...built, ready: Promise.resolve(), bytes: 0, held: [], dropped: false };
    const load = async (use: TextureUse, urgency: LoadPriority): Promise<void> => {
      // A material that nothing uses any more must not take new textures.
      if (entry.dropped) return;
      entry.held.push(use.id);
      const texture = await this.textures.acquire(use.id, () => this.loadTexture(use.id, urgency));
      if (entry.dropped) return;
      entry.bytes += texture.mipmaps.reduce((sum, mip) => sum + mip.data.byteLength, 0);
      built.set(use, texture);
    };
    const ready = Promise.all(built.base.map(use => load(use, priority))).then(() => {});
    // The detail textures wait for the base, and a model draws without them.
    const later = Math.max(priority, LOAD_PRIORITY.decor) as LoadPriority;
    void ready.then(() => Promise.allSettled(built.details.map(use => load(use, later)))).then(this.changed, () => {});
    return Object.assign(entry, { ready });
  }

  private textureUrl(id: string): URL {
    return new URL(`texture/${id}?limit=${LOCAL_TEXTURE_LIMIT}`, this.baseUrl);
  }

  private async loadTexture(id: string, priority: LoadPriority): Promise<THREE.CompressedTexture> {
    const file = await this.files.fetch(this.textureUrl(id), MAX_TEXTURE_BYTES, priority);
    return localTexture(parseLocalTexture(file.buffer));
  }
}
