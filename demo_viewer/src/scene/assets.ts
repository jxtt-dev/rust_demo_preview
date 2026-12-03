import * as THREE from 'three';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { DRACOLoader, DRACO_GLTF_CONFIG } from 'three/addons/loaders/DRACOLoader.js';
import { MeshoptDecoder } from 'three/addons/libs/meshopt_decoder.module.js';
import type { Vec3 } from '../replay/types.ts';
import { RENDER_CATEGORIES, type RenderCategory } from '../viewTypes.ts';

const OFFICIAL_REVISION = '494242bdeae941e3389b34a819c514aae2cf39f8';
/** The pinned GitHub asset commit that produced the catalog (`source.revision`). */
export const ASSET_SOURCE_REVISION = OFFICIAL_REVISION;
const MAX_CATALOG_BYTES = 4 * 1024 * 1024;
/** The bundled three.js glTF decoder. The build ships only this decoder set. */
export const DRACO_DECODER_CONFIG = DRACO_GLTF_CONFIG;
/** Grade and skin token names: lowercase words and separators. */
const TOKEN = /^[a-z0-9_.-]{1,64}$/;
/** Binding keys are `<prefab id>:<token>`. */
const BINDING_KEY = /^(0|[1-9][0-9]*):[a-z0-9_.-]{1,64}$/;
/** A decimal prefab id that fits in u32. */
const PREFAB_ID = /^(0|[1-9][0-9]*)$/;

/** Fields used to correct unbindable skin references in imported glTF data. */
interface GltfPrimitive { readonly attributes?: Readonly<Record<string, unknown>> }
interface GltfMesh { readonly primitives?: readonly GltfPrimitive[] }
interface GltfNode { readonly mesh?: number; skin?: number }
export interface GltfDocument {
  readonly nodes?: readonly GltfNode[];
  readonly meshes?: readonly GltfMesh[];
}

/** Some exported meshes reference skins but lack the attributes required to
 * bind them. Load these as static meshes, as GLTFLoader already does, while
 * preserving any mesh that contains a bindable primitive. */
export function normalizeStaticMeshSkins(json: GltfDocument): void {
  const nodes = json.nodes ?? [];
  const meshes = json.meshes ?? [];
  for (const node of nodes) {
    if (node.mesh === undefined || node.skin === undefined) continue;
    const mesh = meshes[node.mesh];
    if (!mesh?.primitives || mesh.primitives.length === 0) continue;
    const hasBindablePrimitive = mesh.primitives.some(primitive => {
      const attributes = primitive.attributes ?? {};
      return attributes.JOINTS_0 !== undefined && attributes.WEIGHTS_0 !== undefined;
    });
    if (!hasBindablePrimitive) delete node.skin;
  }
}

export interface ModelAsset {
  readonly url: string;
  readonly bytes: number;
  readonly sha256: string;
  /** A scene hint only. Original GLB bytes and pivots are unchanged. */
  readonly correction: 'none' | 'mesh-z-negate';
}

/** Axis-aligned bounds in the GLB root frame, in metres. */
export interface Bounds {
  readonly min: Vec3;
  readonly max: Vec3;
}

/** How a prefab resolved to its model, as serialized into the catalog binding. */
const ASSET_MATCHES = ['alias', 'template-match', 'prefab-path', 'unique-name', 'decor-prefab-path'] as const;
type AssetMatch = (typeof ASSET_MATCHES)[number];

/** Special visual kinds the scene treats differently from the render category. */
export const PREFAB_KINDS = ['decor', 'door', 'lock', 'none'] as const;
export type PrefabKind = (typeof PREFAB_KINDS)[number];

/** One prefab/grade/skin binding. Exported because `resolveAsset` returns it. */
export interface AssetBinding {
  readonly model: string;
  readonly match: AssetMatch;
  readonly skirt?: string;
  /** Set when this is a base-model fallback for an unresolved recorded
   * skin/grade. The scene must label it as a reference, not exact. */
  readonly fallback?: string;
}

interface VisualPrefab { readonly name: string; readonly path: string; readonly category: RenderCategory; readonly kind: PrefabKind }

export interface AssetCatalog {
  readonly version: 1;
  readonly revision: string;
  readonly prefabRevision: string;
  readonly source: { readonly url: string; readonly revision: string };
  readonly gradeTokens: Readonly<Record<string, string>>;
  readonly skinTokens: Readonly<Record<string, string>>;
  readonly models: Readonly<Record<string, ModelAsset>>;
  readonly bindings: Readonly<Record<string, AssetBinding>>;
  readonly prefabs: Readonly<Record<string, VisualPrefab>>;
}

/** The returned scene owns no resources. Clone its hierarchy for instances, but
 * do not dispose shared geometry/materials/textures. Release once after all such
 * instances are removed. The library keeps the last release in a bounded idle
 * cache, so re-acquiring the model avoids another fetch, hash, and decode.
 */
export interface AssetHandle {
  readonly scene: THREE.Group;
  readonly model: ModelAsset;
  /** Effective bounds in the GLB root frame (node transforms applied). */
  readonly bounds: Bounds;
  release(): void;
}

async function readBounded(url: URL, maximum: number, signal?: AbortSignal): Promise<Uint8Array<ArrayBuffer>> {
  const response = await fetch(url, { signal });
  if (!response.ok || !response.body) throw new Error(`asset request failed: ${response.status}`);
  const reader = response.body.getReader();
  const parts: Uint8Array[] = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > maximum) throw new Error('asset response exceeds byte limit');
      parts.push(value);
    }
  } finally {
    await reader.cancel();
    reader.releaseLock();
  }
  const result = new Uint8Array(total);
  let offset = 0;
  for (const part of parts) { result.set(part, offset); offset += part.byteLength; }
  return result;
}

// Prefab paths are lowercase assets|scenes paths ending in .prefab (e.g. assets/prefabs/building/wall.prefab).
const PREFAB_PATH = /^(?:assets|scenes)\/[a-z0-9_ .\-/()&]+\.prefab$/;

function localPath(value: string): boolean {
  return typeof value === 'string' && value.length < 2048 &&
    value.split('/').every(part => part.length > 0 && part !== '.' && part !== '..') &&
    // eslint-disable-next-line no-control-regex -- control characters are rejected on purpose
    !/[\\:%?#\u0000-\u001f]/.test(value);
}


/** Reject a catalog whose untrusted scalar fields have the wrong shape. */
function validateCatalogShape(value: unknown): asserts value is AssetCatalog {
  const data = value as AssetCatalog;
  if (typeof value !== 'object' || value === null || Array.isArray(value) ||
      data.version !== 1 || data.source?.revision !== OFFICIAL_REVISION) throw new Error('invalid asset catalog');
  const text = (value: unknown, maximum: number): boolean => typeof value === 'string' && value.length <= maximum;
  if (!text(data.revision, 128) || !text(data.prefabRevision, 128)) {
    throw new Error('invalid asset catalog metadata');
  }
  const source = data.source;
  if (typeof source !== 'object' || source === null || !text(source.url, 512) || !text(source.revision, 128)) {
    throw new Error('invalid asset catalog source');
  }
  for (const tokens of [data.gradeTokens, data.skinTokens]) {
    if (typeof tokens !== 'object' || tokens === null || Object.keys(tokens).length > 20_000 ||
        !Object.entries(tokens).every(([key, value]) => PREFAB_ID.test(key) && typeof value === 'string' && TOKEN.test(value))) {
      throw new Error('invalid asset token table');
    }
  }
}

/** Reject a catalog whose prefabs, models, or bindings are malformed. */
function validateCatalogEntries(data: AssetCatalog): void {
  if (!data.models || !data.bindings || !data.prefabs) throw new Error('invalid asset catalog');
  if (Object.keys(data.prefabs).length > 20_000) throw new Error('visual prefab catalog exceeds count limit');
  for (const [id, prefab] of Object.entries(data.prefabs)) {
    if (!PREFAB_ID.test(id) || Number(id) > 0xffff_ffff ||
        typeof prefab.name !== 'string' || prefab.name.length > 256 ||
        typeof prefab.path !== 'string' || prefab.path.length > 512 || !PREFAB_PATH.test(prefab.path) ||
        !RENDER_CATEGORIES.includes(prefab.category) || !PREFAB_KINDS.includes(prefab.kind)) {
      throw new Error('invalid visual prefab metadata');
    }
  }
  if (Object.keys(data.models).length > 10_000 || Object.keys(data.bindings).length > 50_000) throw new Error('asset catalog exceeds count limit');
  for (const model of Object.values(data.models)) {
    if (!localPath(model.url) || !Number.isSafeInteger(model.bytes) || model.bytes <= 0 ||
        model.bytes > 64 * 1024 * 1024 || !/^[a-f0-9]{64}$/.test(model.sha256) ||
        !['none', 'mesh-z-negate'].includes(model.correction)) throw new Error('invalid asset model');
  }
  for (const [key, binding] of Object.entries(data.bindings)) {
    if (!BINDING_KEY.test(key) || !Object.hasOwn(data.models, binding.model) ||
        (binding.skirt !== undefined && !Object.hasOwn(data.models, binding.skirt)) ||
        !ASSET_MATCHES.includes(binding.match)) throw new Error('invalid asset binding');
  }
}

/** Freeze the validated catalog to its full depth. */
function freezeCatalog(data: AssetCatalog): AssetCatalog {
  for (const prefab of Object.values(data.prefabs)) Object.freeze(prefab);
  for (const model of Object.values(data.models)) Object.freeze(model);
  for (const binding of Object.values(data.bindings)) Object.freeze(binding);
  Object.freeze(data.models);
  Object.freeze(data.bindings);
  Object.freeze(data.gradeTokens);
  Object.freeze(data.skinTokens);
  Object.freeze(data.prefabs);
  Object.freeze(data.source);
  return Object.freeze(data);
}

/** Validate a catalog with the startup rules and freeze it. */
export function validateAssetCatalog(value: unknown): AssetCatalog {
  validateCatalogShape(value);
  validateCatalogEntries(value);
  return freezeCatalog(value);
}

// Load the prepared static catalog.
export async function loadAssetCatalog(
  url = new URL('assets/catalog.json', document.baseURI), signal?: AbortSignal,
): Promise<AssetCatalog> {
  const raw = await readBounded(url, MAX_CATALOG_BYTES, signal);
  const data: unknown = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(raw));
  return validateAssetCatalog(data);
}

// Resolve skin > grade > default. A prefab with no binding returns undefined; a missing
// exact binding falls back to the nearest token with `fallback` set. An entity with no
// skin component has skin '0': the packet leaves out the zero default.
export function resolveAsset(catalog: AssetCatalog, prefabId: number, grade: number | null, skinId: string): AssetBinding | undefined {
  if (!Number.isInteger(prefabId) || prefabId < 0 || prefabId > 0xffff_ffff) return undefined;
  const skinToken = skinId !== '0' ? catalog.skinTokens[skinId] : undefined;
  const gradeToken = grade !== null && Object.hasOwn(catalog.gradeTokens, String(grade)) ? catalog.gradeTokens[String(grade)] : undefined;
  const exact = skinId !== '0' ? skinToken : gradeToken ?? 'default';
  const building = catalog.prefabs[prefabId]?.category === 'building';
  for (const token of [skinToken, gradeToken, building ? 'twig' : undefined, 'default']) {
    if (!token) continue;
    const binding = catalog.bindings[`${prefabId}:${token}`];
    if (binding) return token === exact ? binding : { ...binding, fallback: token };
  }
  return undefined;
}

// Collect shared GLB resources (geometry/material/texture) under a root.
function resources(root: THREE.Object3D) {
  const geometries = new Set<THREE.BufferGeometry>();
  const materials = new Set<THREE.Material>();
  const textures = new Set<THREE.Texture>();
  root.traverse(object => {
    if (!(object instanceof THREE.Mesh)) return;
    const mesh = object;
    geometries.add(mesh.geometry);
    if (mesh.material) for (const material of Array.isArray(mesh.material) ? mesh.material : [mesh.material]) {
      materials.add(material);
      for (const value of Object.values(material)) if (value instanceof THREE.Texture) textures.add(value);
    }
  });
  return { geometries, materials, textures };
}

function resourceBytes(collected: ReturnType<typeof resources>): number {
  const { geometries, textures } = collected;
  const buffers = new Set<ArrayBufferLike>();
  for (const geometry of geometries) {
    if (geometry.index) buffers.add(geometry.index.array.buffer);
    for (const attribute of Object.values(geometry.attributes)) {
      buffers.add(attribute instanceof THREE.InterleavedBufferAttribute ? attribute.data.array.buffer : attribute.array.buffer);
    }
  }
  let bytes = [...buffers].reduce((sum, buffer) => sum + buffer.byteLength, 0);
  for (const texture of textures) {
    const image: { width?: number; height?: number } | undefined =
      typeof texture.image === 'object' && texture.image !== null ? texture.image : undefined;
    bytes += (image?.width ?? 1) * (image?.height ?? 1) * 12; // mipmaps + CPU/GPU copy.
  }
  return bytes;
}

function disposeScene(root: THREE.Object3D): void {
  const { geometries, materials, textures } = resources(root);
  const images = new Set<ImageBitmap>();
  for (const texture of textures) {
    if (typeof ImageBitmap !== 'undefined' && texture.image instanceof ImageBitmap) images.add(texture.image);
    texture.dispose();
  }
  for (const image of images) image.close();
  for (const material of materials) material.dispose();
  for (const geometry of geometries) geometry.dispose();
}

interface Entry {
  readonly model: ModelAsset;
  refs: number;
  promise?: Promise<THREE.Group>;
  root?: THREE.Group;
  bounds?: Bounds;
  decodedBytes: number;
}

/** One shared library per scene owner. All active handles share each loaded
 * model. Released models stay in a bounded LRU idle cache (maxIdleBytes) so
 * replay scrubbing reuses the same GPU resources without another fetch, hash,
 * or decode; the least-recently-used idle model is disposed when the cache is
 * over budget. dispose invalidates pending work and releases all active and
 * idle resources. The scene must still reject stale callbacks when switching
 * replays. Scene content is never dropped for memory accounting: every model a
 * scene references loads.
 */
export class AssetLibrary {
  private readonly catalog: AssetCatalog;
  private readonly baseUrl: URL;
  private readonly maxIdleBytes: number;
  private readonly draco = new DRACOLoader();
  private readonly loader: GLTFLoader;
  private readonly requests = new AbortController();
  private readonly entries = new Map<string, Entry>();
  private readonly idle = new Set<string>();
  private encodedBytes = 0;
  private decodedBytes = 0;
  private idleDecodedBytes = 0;
  private pending = 0;
  private disposed = false;

  constructor(catalog: AssetCatalog, baseUrl = new URL('assets/', document.baseURI), maxIdleBytes = 128 * 1024 * 1024) {
    this.catalog = catalog;
    this.baseUrl = baseUrl;
    this.maxIdleBytes = maxIdleBytes;
    const manager = new THREE.LoadingManager();
    manager.setURLModifier(value => {
      if (value.startsWith('blob:') || value.startsWith('data:')) return value;
      const url = new URL(value, baseUrl);
      if (url.origin !== baseUrl.origin || !url.pathname.startsWith(baseUrl.pathname)) throw new Error('external asset resource denied');
      return url.href;
    });
    this.draco.setDecoderPath(DRACO_DECODER_CONFIG);
    this.draco.setWorkerLimit(2);
    this.loader = new GLTFLoader(manager).setDRACOLoader(this.draco).setMeshoptDecoder(MeshoptDecoder)
      .register(parser => {
        // Runs before parser.parse(): parser.json is already populated, so the
        // stray-skin normalization happens before _markDefs marks isSkinnedMesh.
        normalizeStaticMeshSkins(parser.json);
        // A no-op plugin factory; the normalization is the whole "extension".
        return { name: 'staticMeshSkinNormalizer' };
      });
  }

  async acquire(key: string): Promise<AssetHandle> {
    if (this.disposed) throw new Error('asset library is disposed');
    const model = Object.hasOwn(this.catalog.models, key) ? this.catalog.models[key] : undefined;
    if (!model) throw new Error(`unknown model: ${key}`);
    let entry = this.entries.get(key);
    if (entry?.refs === 0) {
      const root = entry.root;
      if (!root) throw new Error('asset load canceled');
      this.idle.delete(key);
      this.idleDecodedBytes -= entry.decodedBytes;
      entry.refs++;
      return this.hold(key, entry, root);
    }
    if (!entry) {
      entry = { model, refs: 0, decodedBytes: 0 };
      const created = entry;
      this.entries.set(key, entry);
      this.encodedBytes += model.bytes;
      entry.promise = this.load(key, model, created);
    }
    entry.refs++;
    const promise = entry.promise;
    if (!promise) throw new Error('asset load canceled');
    const root = await promise;
    if (this.disposed || this.entries.get(key) !== entry) throw new Error('asset load canceled');
    return this.hold(key, entry, root);
  }

  private hold(key: string, entry: Entry, root: THREE.Group): AssetHandle {
    const bounds = entry.bounds;
    if (!bounds) throw new Error('asset bounds are missing');
    let released = false;
    return { scene: root, model: entry.model, bounds, release: () => {
      if (released) return;
      released = true;
      if (--entry.refs !== 0 || this.entries.get(key) !== entry) return;
      if (this.maxIdleBytes === 0 || entry.decodedBytes > this.maxIdleBytes) {
        this.discard(key, entry);
        return;
      }
      this.idle.add(key); // Most-recently-used end of the insertion-ordered LRU.
      this.idleDecodedBytes += entry.decodedBytes;
      this.evictIdle();
    } };
  }

  private discard(key: string, entry: Entry): void {
    if (this.entries.get(key) === entry) this.entries.delete(key);
    if (this.idle.delete(key)) this.idleDecodedBytes -= entry.decodedBytes;
    this.encodedBytes -= entry.model.bytes;
    this.decodedBytes -= entry.decodedBytes;
    if (entry.root) disposeScene(entry.root);
  }

  private evictIdle(): void {
    while (this.idleDecodedBytes > this.maxIdleBytes) {
      const key = this.idle.values().next().value;
      if (key === undefined) return;
      const entry = this.entries.get(key);
      if (entry) this.discard(key, entry);
      else this.idle.delete(key);
    }
  }

  private async load(key: string, model: ModelAsset, entry: Entry): Promise<THREE.Group> {
    this.pending++;
    let root: THREE.Group | undefined;
    try {
      const url = new URL(model.url, this.baseUrl);
      const raw = await readBounded(url, model.bytes, this.requests.signal);
      if (raw.byteLength !== model.bytes) throw new Error('asset byte length does not match catalog');
      const digest = [...new Uint8Array(await crypto.subtle.digest('SHA-256', raw))].map(byte => byte.toString(16).padStart(2, '0')).join('');
      if (digest !== model.sha256) throw new Error('asset SHA-256 does not match catalog');
      const gltf = await this.loader.parseAsync(raw.buffer, new URL('.', url).href);
      root = gltf.scene;
      if (this.disposed) throw new Error('asset load canceled');
      const box = new THREE.Box3().setFromObject(root);
      entry.root = root;
      entry.bounds = { min: [box.min.x, box.min.y, box.min.z], max: [box.max.x, box.max.y, box.max.z] };
      entry.decodedBytes = resourceBytes(resources(root));
      this.decodedBytes += entry.decodedBytes;
      return root;
    } catch (error) {
      if (root) disposeScene(root);
      if (this.entries.get(key) === entry) {
        this.entries.delete(key);
        this.encodedBytes -= model.bytes;
      }
      throw error;
    } finally {
      this.pending--;
      if (this.disposed && this.pending === 0) this.draco.dispose();
    }
  }

  get usage(): Readonly<{ models: number; encodedBytes: number; decodedBytes: number }> {
    return { models: this.entries.size, encodedBytes: this.encodedBytes, decodedBytes: this.decodedBytes };
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.requests.abort();
    for (const entry of this.entries.values()) if (entry.root) disposeScene(entry.root);
    this.entries.clear();
    this.idle.clear();
    this.encodedBytes = this.decodedBytes = this.idleDecodedBytes = 0;
    if (this.pending === 0) this.draco.dispose();
  }
}
