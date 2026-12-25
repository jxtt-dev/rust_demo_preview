import * as THREE from 'three';
import { resolveAsset } from './assets.ts';
import type { AssetCatalog, Bounds } from './assets.ts';
import type { RenderCategory } from '../viewTypes.ts';
import { lockSocketPose, rendererMatrix, UNIT } from './poses.ts';
import type { Pose } from './poses.ts';
import type { Desired } from './modelBatches.ts';
import type { EntityState, Vec3 } from '../replay/types.ts';
import { clanColorHex } from '../utils.ts';

const WHITE = new THREE.Color(0xffffff);
const SELECTED = new THREE.Color(0xffdd44);
const PROJECTILE = new THREE.Color(0xff9a3c);
/** Proxy box centre height above the recorded position, in metres. */
const PROXY_Y_OFFSET = 0.5;
/** Foundation skirt edges as [x, z, yaw degrees] in host-local metres. */
const FOUNDATION_SKIRT: readonly (readonly [number, number, number])[] = [[1.5, 0, 0], [-1.5, 0, 180], [0, 1.5, -90], [0, -1.5, 90]];
const FOUNDATION_TRIANGLE_SKIRT: readonly (readonly [number, number, number])[] = [[0, 0, 90], [0.75, 1.3, -30], [-0.75, 1.3, -150]];
/** Skirt meshes hang this far below the placement, in metres. */
const SKIRT_DROP = -3;

/** Warning of a row whose model has not arrived. */
export const LOADING = { code: 'asset-loading', message: 'Model is loading.' } as const;
/** Warning of a building part that draws its verified base model. */
export const REFERENCE = {
  code: 'model-reference',
  message: 'BuildingBlock.model is uninterpreted. The verified prefab/grade/skin base asset is a labelled reference, not an exact recorded variant. Inspect the entity for its raw model value.',
} as const;

const _scratchM = new THREE.Matrix4();
const _skirtM = new THREE.Matrix4();
const _scratchV = new THREE.Vector3();
const _scratchQ = new THREE.Quaternion();
const _scratchE = new THREE.Euler();
const _scratchC = new THREE.Color();

export interface EntityVisual {
  entity: string;
  name: string;
  category: RenderCategory;
  /** Catalog prefab id of the row, or null when the network component has none. */
  prefabId: number | null;
  /** Renderer-space metres: native X is negated, Y and Z are unchanged. */
  position: Vec3 | null;
  clanId: string | null;
  selected: boolean;
  proxy: boolean;
  rendered: boolean;
  rawModel: string | null;
  renderKey: string;
  referenceProxy: boolean;
  /** `unverified-world` means the recorded coordinates are shown as a labelled
   * reference placement because the archive does not prove their coordinate
   * space. `derived-parent` means the placement is folded from the parent chain
   * (or a host socket for locks). Models, grade, and skin can still be exact. */
  placement: 'verified' | 'unverified-world' | 'derived-parent' | 'withheld';
}

/** Everything one entity's visual decision reads. The scene keeps one context
 * object and updates `rows`, `clanColors`, and `selected` in place. */
export interface VisualContext {
  readonly catalog: AssetCatalog;
  rows: ReadonlyMap<string, EntityState>;
  clanColors: boolean;
  selected: string | null;
  /** Text that follows the name of an entity. */
  note?: (key: string) => string;
  /** Pose of an entity, when the resolver produced one. */
  poseOf: (key: string) => Pose | undefined;
  /** True when the model batch exists and can draw. */
  modelReady: (model: string) => boolean;
  /** Load error of a model group, when its load failed. */
  modelError: (model: string) => string | undefined;
  /** Bounds of a loaded model, or undefined while it loads. */
  modelBounds: (model: string) => Bounds | undefined;
  warn: (code: string, entity: string, message: string) => void;
}

export interface VisualResult {
  view: EntityVisual;
  /** Render keys to place, or null when the row has no placement. */
  wanted: Map<string, Desired> | null;
  /** True when the primary model uses the recorded rotation. */
  rotations: boolean;
  /** Renderer-space pose of the body, when the row is placed. */
  matrix: THREE.Matrix4 | null;
}

function visualName(row: EntityState, prefabName: string | undefined): string {
  if (row.components.player) return row.components.player.name ?? `Player ${row.components.player.steamId ?? row.entity}`;
  return prefabName ?? `Unknown prefab ${row.components.network.prefabId ?? 'null'}`;
}

/** Native-space pose of the primary body. A lock on a host reads the host socket
 * surface, not its own recorded transform. A lock without a host pose has no
 * placement. */
function bodyMatrix(row: EntityState, pose: Pose, ctx: VisualContext, hostPose: Pose | undefined): THREE.Matrix4 | null {
  if (!row.components.lock) return pose.matrix;
  if (!hostPose) return null;
  const parentKey = row.components.parent?.entity;
  const hostRow = parentKey ? ctx.rows.get(parentKey) : undefined;
  const hostId = hostRow?.components.network.prefabId;
  const hostBinding = hostRow && hostId !== null && hostId !== undefined
    ? resolveAsset(ctx.catalog, hostId, hostRow.components.building?.grade ?? null, hostRow.components.skin?.id ?? '0')
    : undefined;
  const bounds = hostBinding && ctx.modelBounds(hostBinding.model);
  return lockSocketPose(hostPose.matrix, bounds);
}

/** Placement grade of a row. A lock reads its host socket, so its placement is
 * derived, or withheld when that host pose is missing. */
function placementOf(row: EntityState, pose: Pose | undefined, hostPose: Pose | undefined): EntityVisual['placement'] {
  if (!pose) return 'withheld';
  if (row.components.lock) return row.components.parent?.entity && hostPose ? 'derived-parent' : 'withheld';
  if (pose.composed) return 'derived-parent';
  return pose.spaceUnverified ? 'unverified-world' : 'verified';
}

function bodyColor(view: EntityVisual, ctx: VisualContext): THREE.Color {
  if (view.selected) return SELECTED;
  if (view.category === 'player') return _scratchC.set(clanColorHex(ctx.clanColors ? view.clanId : null)).clone();
  return view.category === 'projectile' ? PROJECTILE : WHITE;
}

/** Why a bound model cannot draw exactly, or null when it can. */
function exactBlocker(category: RenderCategory, pose: Pose, binding: ReturnType<typeof resolveAsset>): string | null {
  if (category === 'unknown') return 'Unknown prefab metadata.';
  if (!binding) return 'Prefab/grade/skin combination is unresolved.';
  if (!pose.rotationKnown) return 'Model rotation is unknown.';
  return null;
}

/** Place a building's skirt meshes under the body, when the binding has one. */
function addSkirts(wanted: Map<string, Desired>, renderKey: string, binding: NonNullable<ReturnType<typeof resolveAsset>>, pose: Pose, prefabName: string | undefined, color: THREE.Color): void {
  if (!binding.skirt) return;
  const skirt: string = binding.skirt;
  const edges = prefabName === 'foundation.triangle' ? FOUNDATION_TRIANGLE_SKIRT : FOUNDATION_SKIRT;
  edges.forEach(([x, z, yaw], index) => {
    _skirtM.compose(_scratchV.set(x, SKIRT_DROP, z), _scratchQ.setFromEuler(_scratchE.set(0, THREE.MathUtils.degToRad(yaw), 0, 'YXZ')), UNIT);
    wanted.set(`${renderKey}/skirt${index}`, { model: skirt, matrix: rendererMatrix(_scratchM.copy(pose.matrix).multiply(_skirtM)), color });
  });
}

/** One entity's visual decision, shared by the full snapshot and delta paths.
 * Returns null for rows the catalog excludes. */
export function buildEntityVisual(key: string, pose: Pose | undefined, ctx: VisualContext): VisualResult | null {
  const row = ctx.rows.get(key);
  if (!row) return null;
  const components = row.components;
  const prefabId = components.network.prefabId;
  const prefab = prefabId === null ? undefined : ctx.catalog.prefabs[prefabId];
  const category = prefab?.category ?? 'unknown';
  if (category === 'excluded') return null;
  const rawModel = components.building?.modelId ?? null;
  const hostKey = components.parent?.entity;
  const hostPose = hostKey ? ctx.poseOf(hostKey) : undefined;
  const placement = placementOf(row, pose, hostPose);
  // Rekey on raw model/grade/skin change; variations share the base-GLB batch.
  const grade = components.building?.grade ?? 'null';
  const skin = components.skin?.id ?? 'null';
  const renderKey = `${key}/visual:${prefabId ?? 'null'}|${grade}|${skin}|${rawModel ?? 'null'}`;
  const native = pose ? bodyMatrix(row, pose, ctx, hostPose) : null;
  const matrix = native ? rendererMatrix(native) : null;
  const position = matrix ? _scratchV.setFromMatrixPosition(matrix).toArray() as Vec3 : null;
  const view: EntityVisual = {
    entity: row.entity, name: visualName(row, prefab?.name) + (ctx.note?.(key) ?? ''), category, prefabId, position,
    clanId: components.affiliation?.clanId ?? null,
    selected: row.entity === ctx.selected, proxy: false, rendered: false, rawModel, renderKey,
    referenceProxy: false, placement,
  };
  if (!pose || !matrix) {
    if (pose && components.lock) ctx.warn('placement', key, 'Lock host socket is unavailable; placement withheld.');
    return { view, wanted: null, rotations: false, matrix: null };
  }
  // The guard above proves both are set.
  const bodyPosition = position!;
  const color = bodyColor(view, ctx);
  const wanted = new Map<string, Desired>();
  if (category === 'player' && components.player) {
    wanted.set(`${renderKey}/body`, { model: '$player', matrix, color });
    view.rendered = true;
    if (!pose.rotationKnown) ctx.warn('rotation-unknown', key, 'Rotation is unknown; the player body uses identity orientation.');
    return { view, wanted, rotations: false, matrix };
  }
  const binding = prefabId === null ? undefined : resolveAsset(ctx.catalog, prefabId, components.building?.grade ?? null, components.skin?.id ?? '0');
  // A sub-entity with no model of its own (a furnace IO part, a boat engine fuel tank) is
  // part of its parent's model, so it draws nothing instead of a proxy box.
  if (!binding && hostKey && category !== 'unknown') return { view, wanted: null, rotations: false, matrix };
  let reason = exactBlocker(category, pose, binding);
  if (prefab?.kind === 'door') {
    ctx.warn('door-hinge', key, 'Door hinge/state geometry is unverified; the GLB is a static reference only.');
  }
  if (category === 'building' && binding && !reason) {
    if (binding.match === 'template-match' || binding.fallback) {
      view.referenceProxy = view.proxy = true;
    } else reason = 'Building base asset is not verified for reference-proxy use.';
  }
  let rotations = false;
  if (binding && !reason) {
    rotations = true;
    wanted.set(`${renderKey}/body`, { model: binding.model, matrix, color });
    if (binding.match === 'unique-name') ctx.warn('asset-match', key, 'Model name matched one file only; visual identity is unverified.');
    if (binding.fallback) ctx.warn('asset-fallback', key, `Recorded skin/grade has no verified model; drawing the ${binding.fallback} base model as a labelled reference.`);
    addSkirts(wanted, renderKey, binding, pose, prefab?.name, color);
    if (!ctx.modelReady(binding.model)) reason = ctx.modelError(binding.model) ?? LOADING.message;
  }
  if (view.referenceProxy && !reason) {
    ctx.warn(REFERENCE.code, key, REFERENCE.message);
  }
  if (reason) {
    wanted.set(`${renderKey}/proxy`, { model: '$proxy', matrix: new THREE.Matrix4().makeTranslation(bodyPosition[0], bodyPosition[1] + PROXY_Y_OFFSET, bodyPosition[2]), color });
    view.proxy = true;
    view.referenceProxy = false;
    ctx.warn(reason === LOADING.message ? LOADING.code : 'proxy', key, reason);
  }
  view.rendered = true;
  return { view, wanted, rotations, matrix };
}
