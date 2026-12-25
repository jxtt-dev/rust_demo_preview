import * as THREE from 'three';
import { setDrawOrder } from './drawOrder.ts';

/** Values handed out by content key and freed after the last user releases them. */
export class RefPool<T> {
  private readonly entries = new Map<string, { value: T; refs: number }>();
  private readonly free: (value: T) => void;

  constructor(free: (value: T) => void) { this.free = free; }

  get size(): number { return this.entries.size; }

  acquire(key: string, create: () => T): T {
    let entry = this.entries.get(key);
    if (!entry) this.entries.set(key, entry = { value: create(), refs: 0 });
    entry.refs++;
    return entry.value;
  }

  release(key: string): void {
    const entry = this.entries.get(key);
    if (!entry || --entry.refs > 0) return;
    this.entries.delete(key);
    this.free(entry.value);
  }
}

/** The part of the glTF parser that decodes one image. */
export interface ImageParser {
  readonly json: { readonly images?: readonly { readonly bufferView?: number; readonly mimeType?: string }[] };
  getDependency(type: 'bufferView', index: number): Promise<ArrayBuffer>;
  loadImageSource(index: number, loader: unknown): Promise<THREE.Texture>;
}

type MapTexture = THREE.Texture;

/** Text that is equal for materials that draw the same, or undefined when the
 * material holds a value that cannot be compared. */
function materialKey(material: THREE.Material): string | undefined {
  const fields: string[] = [material.type];
  for (const [name, value] of Object.entries(material) as [string, unknown][]) {
    if (name === 'uuid' || name === 'name' || name === 'version' || name === '_listeners' || typeof value === 'function') continue;
    if (value === null || typeof value !== 'object') { if (value !== undefined) fields.push(`${name}=${String(value)}`); continue; }
    if (value instanceof THREE.Texture) {
      const t: MapTexture = value;
      fields.push(`${name}=${[t.source.uuid, t.wrapS, t.wrapT, t.magFilter, t.minFilter, t.anisotropy, t.channel, t.colorSpace, t.flipY,
        t.offset.toArray(), t.repeat.toArray(), t.center.toArray(), t.rotation].join()}`);
    } else if (value instanceof THREE.Color || value instanceof THREE.Vector2 || value instanceof THREE.Euler) {
      fields.push(`${name}=${value.toArray().join()}`);
    } else if (name === 'userData' || name === 'defines') {
      fields.push(`${name}=${JSON.stringify(value)}`);
    } else return undefined;
  }
  return fields.join('|');
}

function textures(material: THREE.Material): THREE.Texture[] {
  return Object.values(material).filter((value): value is THREE.Texture => value instanceof THREE.Texture);
}

/** Images and materials that several models use. Most models of one kind embed the
 * same texture bytes, so one decoded image, one GPU texture, and one material
 * serve all of them. */
export class SharedResources {
  private readonly images = new RefPool<Promise<THREE.Texture['source']>>(source => {
    void source.then(({ data }) => { if (typeof ImageBitmap !== 'undefined' && data instanceof ImageBitmap) data.close(); }, () => {});
  });
  private readonly materials = new RefPool<THREE.Material>(material => {
    for (const texture of textures(material)) texture.dispose();
    material.dispose();
  });

  get usage(): Readonly<{ images: number; materials: number }> {
    return { images: this.images.size, materials: this.materials.size };
  }

  /** Start one model's use of the pool. */
  lease(): ResourceLease { return new ResourceLease(this.images, this.materials); }
}

/** Everything one model holds in the pool. `release` returns it once. */
export class ResourceLease {
  private readonly held: (() => void)[] = [];
  private released = false;
  private readonly images: RefPool<Promise<THREE.Texture['source']>>;
  private readonly materials: RefPool<THREE.Material>;

  constructor(images: RefPool<Promise<THREE.Texture['source']>>, materials: RefPool<THREE.Material>) {
    this.images = images;
    this.materials = materials;
  }

  private hold<T>(pool: RefPool<T>, key: string, create: () => T): T {
    const value = pool.acquire(key, create);
    if (this.released) pool.release(key);
    else this.held.push(() => pool.release(key));
    return value;
  }

  /** Make the parser take embedded images from the pool. */
  shareImages(parser: ImageParser): void {
    const decode = parser.loadImageSource.bind(parser);
    parser.loadImageSource = async (index, loader) => {
      const image = parser.json.images?.[index];
      if (image?.bufferView === undefined) return decode(index, loader);
      const bytes = await parser.getDependency('bufferView', image.bufferView);
      const content = `${image.mimeType}:${new Uint32Array(await crypto.subtle.digest('SHA-256', bytes)).join()}`;
      const source = this.hold(this.images, content, async () => {
        // The parser would fetch the bytes again through an object URL.
        const decoded = typeof createImageBitmap === 'undefined' ? (await decode(index, loader)).source
          : new THREE.TextureSource(await createImageBitmap(new Blob([bytes], image.mimeType ? { type: image.mimeType } : {}), { premultiplyAlpha: 'none', colorSpaceConversion: 'none' }));
        // Material keys name an image by this id, so equal content gives equal keys.
        decoded.uuid = content;
        return decoded;
      });
      const texture = new THREE.Texture();
      texture.source = await source;
      texture.needsUpdate = true;
      return texture;
    };
  }

  /** The pooled material equal to this one. */
  material<T extends THREE.Material>(material: T): THREE.Material {
    const key = materialKey(material);
    return this.hold(this.materials, key ?? material.uuid, () => {
      setDrawOrder(material, key ?? material.name);
      return material;
    });
  }

  release(): void {
    if (this.released) return;
    this.released = true;
    for (const free of this.held) free();
    this.held.length = 0;
  }
}
