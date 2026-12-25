import * as THREE from 'three';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { DRACOLoader, DRACO_GLTF_CONFIG } from 'three/addons/loaders/DRACOLoader.js';
import { MeshoptDecoder } from 'three/addons/libs/meshopt_decoder.module.js';
import { applyModelAlpha } from './materialAlpha.ts';
import { applyModelFixes } from './modelFixes.ts';
import { checkLocalCatalog, mergeCatalogs } from './localCatalog.ts';
import { LocalModels } from './localModels.ts';
import { setDrawOrder } from './drawOrder.ts';
import { LOAD_PRIORITY, LoadQueue, type LoadPriority } from './loadQueue.ts';
import { drawnTriangles, flattenModel, modelParts, type ModelLevel } from './modelParts.ts';
import { SharedResources, type ImageParser, type ResourceLease } from './sharedResources.ts';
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

/** Model files requested at once. More than the browser's six connections, so the
 * next files are on their way while the page is busy. */
const MAX_REQUESTS = 24;

const _box = new THREE.Box3();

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
  /** The downloaded file. Empty when only the installed game has the model. */
  readonly url: string;
  readonly bytes: number;
  readonly sha256: string;
  /** A scene hint only. Original GLB bytes and pivots are unchanged. */
  readonly correction: 'none' | 'mesh-z-negate';
  /** Name of the model in the installed game, which is tried before the file. */
  readonly local?: string;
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

/** The returned scene holds the model's merged parts with its correction applied.
 * It owns no resources: do not dispose its geometry, materials, or textures. Release once after all such
 * instances are removed. The library keeps the last release in a bounded idle
 * cache, so re-acquiring the model avoids another fetch, hash, and decode.
 */
export interface AssetHandle {
  readonly scene: THREE.Group;
  readonly model: ModelAsset;
  /** Effective bounds in the GLB root frame (node transforms applied). */
  readonly bounds: Bounds;
  /** Detail levels, finest first. Every part has a geometry for each of them. A
   * model without reduced meshes has one level with an error of zero. */
  readonly levels: readonly ModelLevel[];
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
    if (model.url === '' && model.local) continue;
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

async function readCatalog(url: URL, signal?: AbortSignal): Promise<unknown> {
  const raw = await readBounded(url, MAX_CATALOG_BYTES, signal);
  return JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(raw));
}

// Load the prepared static catalog.
export async function loadAssetCatalog(
  url = new URL('assets/catalog.json', document.baseURI), signal?: AbortSignal,
): Promise<AssetCatalog> {
  return validateAssetCatalog(await readCatalog(url, signal));
}

/** Load the catalogs of the downloaded set and of the installed game. One of them
 * is enough. Without the game's textures (`local` false) only the set counts. */
export async function loadCatalogs(local: boolean, signal?: AbortSignal): Promise<AssetCatalog> {
  const [downloaded, installed] = await Promise.allSettled([
    loadAssetCatalog(undefined, signal),
    local ? readCatalog(new URL('local/catalog.json', document.baseURI), signal).then(checkLocalCatalog) : Promise.reject(new Error('off')),
  ]);
  if (installed.status === 'fulfilled') {
    return validateAssetCatalog(mergeCatalogs(downloaded.status === 'fulfilled' ? downloaded.value : undefined, installed.value, OFFICIAL_REVISION));
  }
  if (downloaded.status === 'rejected') throw downloaded.reason;
  return downloaded.value;
}

// Resolve skin > grade > default. A prefab with no binding returns undefined; a missing
// exact binding falls back to the nearest token with `fallback` set. An entity with no
// skin component has skin '0': the packet leaves out the zero default.
export function resolveAsset(catalog: AssetCatalog, prefabId: number, grade: number | null, skinId: string): AssetBinding | undefined {
  // A base asks the same few questions tens of thousands of times.
  let answers = resolved.get(catalog);
  if (!answers) resolved.set(catalog, answers = new Map());
  let bySkin = answers.get(prefabId);
  if (!bySkin) answers.set(prefabId, bySkin = new Map());
  let byGrade = bySkin.get(skinId);
  if (!byGrade) bySkin.set(skinId, byGrade = new Map());
  if (byGrade.has(grade)) return byGrade.get(grade);
  const binding = findAsset(catalog, prefabId, grade, skinId);
  byGrade.set(grade, binding);
  return binding;
}

/** Answers of `resolveAsset` by prefab, skin and grade. A catalog never changes. */
const resolved = new WeakMap<AssetCatalog, Map<number, Map<string, Map<number | null, AssetBinding | undefined>>>>();

function findAsset(catalog: AssetCatalog, prefabId: number, grade: number | null, skinId: string): AssetBinding | undefined {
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
    for (const level of (mesh.userData.levels as readonly THREE.BufferGeometry[] | undefined) ?? []) geometries.add(level);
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

/** Bounds of a model as it is drawn. A rigged mesh draws like a static one, so
 * its bones are ignored: some exported rigs name bones that do not exist. */
export function drawnBounds(root: THREE.Object3D): THREE.Box3 {
  const bounds = new THREE.Box3();
  root.updateMatrixWorld(true);
  root.traverse(object => {
    if (!(object instanceof THREE.Mesh)) return;
    const geometry: THREE.BufferGeometry = object.geometry;
    let box: THREE.Box3 | null;
    if (object instanceof THREE.InstancedMesh) {
      object.computeBoundingBox();
      box = object.boundingBox;
    } else {
      if (!geometry.boundingBox) geometry.computeBoundingBox();
      box = geometry.boundingBox;
    }
    if (box) bounds.union(_box.copy(box).applyMatrix4(object.matrixWorld));
  });
  return bounds;
}

/** Free a model's own geometry and its share of the pooled materials and images. */
function disposeModel(root: THREE.Object3D | undefined, lease: { release(): void } | undefined): void {
  if (root) for (const geometry of resources(root).geometries) geometry.dispose();
  lease?.release();
}

/** What a finished load adds to an entry. */
type LoadedEntry = Required<Pick<Entry, 'root' | 'lease' | 'bounds' | 'levels' | 'decodedBytes'>>;

interface Entry {
  readonly model: ModelAsset;
  refs: number;
  /** One of `refs` belongs to `prepare`: until the first use, or for good. */
  reserved?: 'first-use' | 'first-use-old' | 'always' | undefined;
  promise?: Promise<THREE.Group>;
  root?: THREE.Group;
  /** Its share of the pooled materials. */
  lease?: { release(): void };
  bounds?: Bounds;
  levels: readonly ModelLevel[];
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
  /** Called with every model that has loaded, before anything shows it. */
  onLoaded?: (root: THREE.Group) => void;
  private readonly draco = new DRACOLoader();
  private readonly manager = new THREE.LoadingManager();
  private readonly shared = new SharedResources();
  private readonly local: LocalModels;
  private readonly requests = new AbortController();
  private readonly entries = new Map<string, Entry>();
  private readonly idle = new Set<string>();
  private readonly queue = new LoadQueue(MAX_REQUESTS);
  private encodedBytes = 0;
  private decodedBytes = 0;
  private idleDecodedBytes = 0;
  private pending = 0;
  private disposed = false;

  constructor(catalog: AssetCatalog, baseUrl = new URL('assets/', document.baseURI), maxIdleBytes = 128 * 1024 * 1024, changed: () => void = () => {}) {
    this.catalog = catalog;
    this.local = new LocalModels(new URL('../local/', baseUrl), {
      fetch: (url, maximum, priority) => this.queue.run(url.href, priority, () => readBounded(url, maximum, this.requests.signal)),
      raise: (url, priority) => { this.queue.raise(url.href, priority); },
    }, changed);
    this.baseUrl = baseUrl;
    this.maxIdleBytes = maxIdleBytes;
    this.manager.setURLModifier(value => {
      if (value.startsWith('blob:') || value.startsWith('data:')) return value;
      const url = new URL(value, baseUrl);
      if (url.origin !== baseUrl.origin || !url.pathname.startsWith(baseUrl.pathname)) throw new Error('external asset resource denied');
      return url.href;
    });
    this.draco.setDecoderPath(DRACO_DECODER_CONFIG);
    this.draco.setWorkerLimit(2);
  }

  /** A loader for one model, so the model's pooled images belong to its lease. */
  private loaderFor(lease: ResourceLease): GLTFLoader {
    return new GLTFLoader(this.manager).setDRACOLoader(this.draco).setMeshoptDecoder(MeshoptDecoder)
      .register(parser => {
        // Runs before parser.parse(): parser.json is already populated, so the
        // stray-skin normalization happens before _markDefs marks isSkinnedMesh.
        normalizeStaticMeshSkins(parser.json);
        lease.shareImages(parser as unknown as ImageParser);
        // A no-op plugin factory; the two calls above are the whole "extension".
        return { name: 'modelNormalizer' };
      });
  }

  /** Load a model before anything shows it. It stays loaded until its first use,
   * or with `keep` for the life of the library. A failure is not reported: the
   * first use tries again. */
  prepare(key: string, priority: LoadPriority, keep = false): void {
    if (this.disposed || !Object.hasOwn(this.catalog.models, key)) return;
    const reserved = keep ? 'always' : 'first-use';
    let entry = this.entries.get(key);
    if (entry?.reserved) {
      if (entry.reserved !== 'always') entry.reserved = reserved;
    } else {
      // A model in use needs no reservation, unless it has to stay.
      if (entry && entry.refs > 0 && !keep) return;
      entry = this.use(key, priority);
      entry.reserved = reserved;
      entry.promise?.catch(() => {});
    }
  }

  /** Give up the models that `prepare` holds for a first use. */
  releasePrepared(): void {
    this.agePrepared();
    this.agePrepared();
  }

  /** Give up the models that have waited for a first use since the last call. */
  agePrepared(): void {
    for (const [key, entry] of [...this.entries]) {
      if (entry.reserved === 'first-use-old') this.endReservation(key, entry);
      else if (entry.reserved === 'first-use') entry.reserved = 'first-use-old';
    }
  }

  private used(key: string, entry: Entry): void {
    if (entry.reserved && entry.reserved !== 'always') this.endReservation(key, entry);
  }

  private endReservation(key: string, entry: Entry): void {
    entry.reserved = undefined;
    this.drop(key, entry);
  }

  /** Bounds of a model that can be shown without waiting, or undefined. */
  loadedBounds(key: string): Bounds | undefined {
    const entry = this.entries.get(key);
    // A model without a mesh takes the slow path, which reports it.
    return entry?.root?.children.length ? entry.bounds : undefined;
  }

  /** The handle of a model that `loadedBounds` knows. */
  acquireLoaded(key: string): AssetHandle | undefined {
    if (this.disposed || !this.loadedBounds(key)) return undefined;
    const entry = this.use(key, LOAD_PRIORITY.shown);
    this.used(key, entry);
    return this.hold(key, entry, entry.root!);
  }

  async acquire(key: string, priority: LoadPriority = LOAD_PRIORITY.shown): Promise<AssetHandle> {
    if (this.disposed) throw new Error('asset library is disposed');
    if (!Object.hasOwn(this.catalog.models, key)) throw new Error(`unknown model: ${key}`);
    const entry = this.use(key, priority);
    this.used(key, entry);
    if (entry.root) return this.hold(key, entry, entry.root);
    this.queue.raise(key, priority);
    if (entry.model.local) this.local.raise(entry.model.local, priority);
    const promise = entry.promise;
    if (!promise) throw new Error('asset load canceled');
    const root = await promise;
    if (this.disposed || this.entries.get(key) !== entry) throw new Error('asset load canceled');
    return this.hold(key, entry, root);
  }

  /** Count one more user of a model. The first one starts its load. */
  private use(key: string, priority: LoadPriority): Entry {
    let entry = this.entries.get(key);
    if (!entry) {
      const model = this.catalog.models[key];
      entry = { model, refs: 0, levels: [], decodedBytes: 0 };
      this.entries.set(key, entry);
      this.encodedBytes += model.bytes;
      entry.promise = this.load(key, model, entry, priority);
    } else if (this.idle.delete(key)) this.idleDecodedBytes -= entry.decodedBytes;
    entry.refs++;
    return entry;
  }

  private hold(key: string, entry: Entry, root: THREE.Group): AssetHandle {
    const bounds = entry.bounds;
    if (!bounds) throw new Error('asset bounds are missing');
    let released = false;
    return { scene: root, model: entry.model, bounds, levels: entry.levels, release: () => {
      if (released) return;
      released = true;
      this.drop(key, entry);
    } };
  }

  /** Count one user less. The last one leaves the model in the idle cache. */
  private drop(key: string, entry: Entry): void {
    // A model that is still loading becomes idle once its load has ended.
    if (--entry.refs !== 0 || this.entries.get(key) !== entry || !entry.root) return;
    if (this.maxIdleBytes === 0 || entry.decodedBytes > this.maxIdleBytes) {
      this.discard(key, entry);
      return;
    }
    this.idle.add(key); // Most-recently-used end of the insertion-ordered LRU.
    this.idleDecodedBytes += entry.decodedBytes;
    this.evictIdle();
  }

  private discard(key: string, entry: Entry): void {
    if (this.entries.get(key) === entry) this.entries.delete(key);
    if (this.idle.delete(key)) this.idleDecodedBytes -= entry.decodedBytes;
    this.encodedBytes -= entry.model.bytes;
    this.decodedBytes -= entry.decodedBytes;
    disposeModel(entry.root, entry.lease);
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

  private async load(key: string, model: ModelAsset, entry: Entry, priority: LoadPriority): Promise<THREE.Group> {
    this.pending++;
    try {
      const loaded = await this.loadLocal(model, priority) ?? await this.loadDownloaded(key, model, priority);
      if (this.disposed) {
        disposeModel(loaded.root, loaded.lease);
        throw new Error('asset load canceled');
      }
      modelParts(loaded.root, 'none').parts.forEach((part, index) => {
        for (const geometry of part.levels) setDrawOrder(geometry, `${key}#${index}`);
      });
      Object.assign(entry, loaded);
      this.decodedBytes += loaded.decodedBytes;
      this.onLoaded?.(loaded.root);
      // Everyone who asked for the model has given up meanwhile.
      if (entry.refs === 0) { entry.refs = 1; this.drop(key, entry); }
      return loaded.root;
    } catch (error) {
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

  /** The model from the installed game. Undefined when the game lacks it and a
   * downloaded file can take its place. */
  private async loadLocal(model: ModelAsset, priority: LoadPriority): Promise<LoadedEntry | undefined> {
    if (!model.local) return undefined;
    try {
      const { root, min, max, levels, bytes, release } = await this.local.load(model.local, priority);
      return { root, lease: { release }, bounds: { min, max }, levels, decodedBytes: bytes };
    } catch (error) {
      if (model.url === '' || this.disposed) throw error;
      return undefined;
    }
  }

  private async loadDownloaded(key: string, model: ModelAsset, priority: LoadPriority): Promise<LoadedEntry> {
    let root: THREE.Group | undefined;
    const lease = this.shared.lease();
    try {
      const url = new URL(model.url, this.baseUrl);
      const raw = await this.queue.run(key, priority, () => readBounded(url, model.bytes, this.requests.signal));
      if (raw.byteLength !== model.bytes) throw new Error('asset byte length does not match catalog');
      const digest = [...new Uint8Array(await crypto.subtle.digest('SHA-256', raw))].map(byte => byte.toString(16).padStart(2, '0')).join('');
      if (digest !== model.sha256) throw new Error('asset SHA-256 does not match catalog');
      const gltf = await this.loaderFor(lease).parseAsync(raw.buffer, new URL('.', url).href);
      if (this.disposed) throw new Error('asset load canceled');
      applyModelFixes(gltf.scene, model.url);
      const box = drawnBounds(gltf.scene);
      applyModelAlpha(gltf.scene, model.url);
      root = flattenModel(gltf.scene, model.correction, material => lease.material(material));
      const triangles = modelParts(root, 'none').parts.reduce((sum, part) => sum + drawnTriangles(part.geometry), 0);
      return {
        root, lease, levels: [{ error: 0, triangles }],
        bounds: { min: [box.min.x, box.min.y, box.min.z], max: [box.max.x, box.max.y, box.max.z] },
        decodedBytes: resourceBytes(resources(root)),
      };
    } catch (error) {
      disposeModel(root, lease);
      throw error;
    }
  }

  /** Models whose load has not ended. */
  get loading(): number { return this.pending; }

  get usage(): Readonly<{ models: number; encodedBytes: number; decodedBytes: number }> {
    return { models: this.entries.size, encodedBytes: this.encodedBytes, decodedBytes: this.decodedBytes };
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.requests.abort();
    for (const entry of this.entries.values()) disposeModel(entry.root, entry.lease);
    this.entries.clear();
    this.idle.clear();
    this.encodedBytes = this.decodedBytes = this.idleDecodedBytes = 0;
    if (this.pending === 0) this.draco.dispose();
  }
}
