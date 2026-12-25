import * as THREE from 'three';
import type { AssetCatalog } from './assets.ts';
import type { VisibilityToggles } from './prefabs.ts';
import type { RenderCategory } from '../viewTypes.ts';
import { VisibilityController } from './visibility.ts';
import type { AdvanceDelta, EntityState, NullableVec3, Snapshot, Vec3 } from '../replay/types.ts';
import { isKnownVec3 } from '../utils.ts';
import { ModelBatches, PLAYER_HEAD_RADIUS, PLAYER_HEAD_Y, type AssetProvider, type Desired } from './modelBatches.ts';
import { ViewLineBuffer } from './connectionLines.ts';
import { LabelRows } from './labelRows.ts';
import { ConnectionLayer } from './connectionLayer.ts';
import { WorldDiff } from './worldDiff.ts';
import type { CullView } from './cullView.ts';
import type { Pose } from './poses.ts';
import type { ConnectionGeometry, ConnectionVisual } from './connections.ts';
import { buildEntityVisual, LOADING, REFERENCE, type EntityVisual, type VisualContext, type VisualResult } from './entityVisual.ts';
import { SceneWarnings, type SceneWarning } from './sceneWarnings.ts';

export type { EntityVisual } from './entityVisual.ts';
export type { SceneWarning } from './sceneWarnings.ts';

const VIEW_LINE_LENGTH = 0.5;    // view-direction line length measured from the head surface

const _scratchV = new THREE.Vector3();
const _scratchD = new THREE.Vector3();

function sameVec3(a: Vec3, b: Vec3): boolean {
  return a[0] === b[0] && a[1] === b[1] && a[2] === b[2];
}

// Renders the current snapshot by diffing it against the last applied state.
export class WorldObjects {
  private readonly parent: THREE.Group;
  private readonly catalog: AssetCatalog;
  private readonly assets: AssetProvider;
  private readonly batches: ModelBatches;
  /** Render keys currently placed in batches, with the model each one uses. */
  private readonly desired = new Map<string, Desired>();
  private readonly diff: WorldDiff;
  private readonly connections: ConnectionLayer;
  private readonly viewLines: ViewLineBuffer;
  private readonly viewLinesByEntity = new Map<string, { from: Vec3; to: Vec3 }>();
  private viewLinesDirty = false;

  private visualMap = new Map<string, EntityVisual>();
  /** The player visuals of `visualMap`, so labels do not scan every building. */
  private readonly playerVisuals = new Map<string, EntityVisual>();
  /** Renderer-space body matrix per placed visual; IO lines end here. */
  private readonly renderMatrices = new Map<string, THREE.Matrix4>();

  private entityCache: EntityVisual[] | null = null;
  private labels: LabelRows | null = null;
  /** Render keys each row wants, hidden or not, so a restore needs no recompute. */
  private desiredByEntity = new Map<string, Map<string, Desired>>();
  private readonly warningStore = new SceneWarnings();

  private selected: string | null = null;
  private readonly visibility: VisibilityController;
  private playerOverlay = false;
  private viewLinesOn = true;
  private clanColors = true;
  private disposed = false;
  private readonly visualContext: VisualContext;

  get entities(): EntityVisual[] { return this.entityCache ??= [...this.visualMap.values()]; }

  /** Every visual as a label candidate. Kept up to date until `dropLabelRows`. */
  get labelRows(): LabelRows {
    if (this.labels?.sparse) this.labels = null;
    return this.labels ??= new LabelRows().fill(this.visualMap.values()).track();
  }

  dropLabelRows(): void { this.labels = null; }

  /** Live player visuals. */
  get players(): Iterable<EntityVisual> { return this.playerVisuals.values(); }

  /** Select the instances that draw in this view. Returns true when any changed. */
  cull(view: CullView): boolean { return this.batches.cull(view); }

  /** Current row lookup. The map is owned by the world and changes on deltas. */
  row(entity: string): EntityState | undefined { return this.diff.row(entity); }

  /** True when the active hide toggles cover the row. Labels use the same state
   * as the batches, so the two cannot disagree. */
  isHidden(prefabId: number | null | undefined, category: RenderCategory): boolean {
    return this.visibility.isHidden(prefabId, category);
  }

  /** Test and diagnostics surface; production reads the warnings and visuals. */
  get diagnostics(): {
    readonly connections: readonly ConnectionVisual[];
    readonly connectionGeometry: ReadonlyMap<string, ConnectionGeometry>;
    readonly usage: { models: number; encodedBytes: number; decodedBytes: number; batches: number; instances: number; pendingModels: number };
  } {
    return { connections: this.connections.connections, connectionGeometry: this.connections.geometry, usage: this.usage };
  }

  getVisual(key: string): EntityVisual | undefined { return this.visualMap.get(key); }

  get warnings(): SceneWarning[] { return this.warningStore.build(this.connections.connections, this.connections.geometry); }

  /** `note` gives a text that follows the name of an entity. */
  constructor(parent: THREE.Group, catalog: AssetCatalog, assets: AssetProvider, note?: (entity: string) => string) {
    this.parent = parent;
    this.catalog = catalog;
    this.assets = assets;
    this.visibility = new VisibilityController(catalog);
    this.diff = new WorldDiff(
      (code, entity, message) => this.poseWarn(code, entity, message),
      row => this.isExcluded(row),
    );
    this.batches = new ModelBatches(parent, assets, (model, renderKeys) => this.modelSettled(model, renderKeys));
    this.connections = new ConnectionLayer(parent);
    this.connections.setEnabled(false);
    this.viewLines = new ViewLineBuffer(parent);
    this.visualContext = {
      catalog,
      rows: this.diff.rows,
      clanColors: this.clanColors,
      selected: this.selected,
      poseOf: key => this.diff.pose(key),
      modelReady: model => this.batches.isReady(model),
      modelError: model => this.batches.loadError(model),
      modelBounds: model => this.batches.bounds(model),
      warn: (code, entity, message) => this.poseWarn(code, entity, message),
      ...(note && { note }),
    };
  }

  setSelection(entity: string | null): void {
    const previous = this.selected;
    if (entity === previous || this.disposed) return;
    this.selected = entity;
    this.visualContext.selected = entity;
    const keys = new Set<string>();
    if (previous) keys.add(previous);
    if (entity) keys.add(entity);
    this.refreshEntities(keys);
  }

  setClanColors(enabled: boolean): void {
    if (this.clanColors === enabled || this.disposed) return;
    this.clanColors = enabled;
    this.visualContext.clanColors = enabled;
    const keys = new Set<string>();
    for (const [key, row] of this.diff.rows) {
      if (row.components.player) keys.add(key);
    }
    this.refreshEntities(keys);
  }

  setSnapshot(snapshot: Snapshot): void {
    if (this.disposed) return;
    // A seek keeps most rows, so apply only the differences when a world exists.
    const delta = this.diff.rows.size ? this.diff.deltaTo(snapshot) : null;
    if (delta) {
      // A seek does not continue the movements from before it.
      this.diff.dropMoves();
      this.applyDelta(delta);
      if (this.diff.reorder(snapshot.entities)) {
        this.visualContext.rows = this.diff.rows;
        this.reorderVisuals();
      }
      return;
    }
    this.entityCache = [];
    this.labels = null;
    this.visualMap.clear();
    this.playerVisuals.clear();
    this.renderMatrices.clear();
    this.desiredByEntity.clear();
    this.warningStore.clear();
    this.connections.clear();
    this.viewLinesByEntity.clear();
    this.viewLinesDirty = false;
    const rows = this.diff.reset(snapshot);
    this.visualContext.rows = this.diff.rows;
    this.batches.reset();
    this.desired.clear();
    for (const row of rows) {
      if (row.components.io) this.connections.add(row.entity, row);
      // One IO warning per row: the excluded and visual paths both emit here.
      this.emitIoReference(row);
      if (this.isExcluded(row)) continue;
      const result = this.computeEntity(row.entity, this.diff.pose(row.entity));
      if (!result) continue;
      this.commitVisual(row.entity, result);
      if (result.wanted) {
        this.desiredByEntity.set(row.entity, result.wanted);
        const hidden = this.visibility.isHidden(result.view.prefabId, result.view.category);
        for (const [renderKey, value] of result.wanted) {
          if (hidden) {
            // The group stays, so showing the row again needs no load.
            this.batches.claim(renderKey, value.model);
          } else {
            this.desired.set(renderKey, value);
            this.batches.set(renderKey, value);
          }
        }
      }
    }
    this.connections.rebuild();
    this.batches.flush();
    // Unused models go last. Their release can push others out of the idle cache,
    // and the rows above count on the ones that were in memory.
    this.batches.disposeEmpty();
    this.connections.lay(this.renderMatrices, this.diff.poses, key => this.visualMap.has(key));
    this.syncViewLines();
  }

  /** Off shows every recorded position as soon as the state has it. */
  setSmoothMovement(enable: boolean): void {
    if (this.disposed || !this.diff.setSmooth(enable)) return;
    this.applyDelta({ ...this.diff.snapshot, changed: [], removed: [] });
  }

  /** Draw the moving entities at `poseMs` without a new state. Returns false when
   * nothing moves. */
  movePoses(poseMs: number): boolean {
    if (this.disposed || !this.diff.moving) return false;
    this.applyDelta({ ...this.diff.snapshot, changed: [], removed: [] }, poseMs);
    return true;
  }

  // Incremental playback: recompute changed rows + dependants.
  applyDelta(delta: AdvanceDelta, poseMs = delta.tMs): void {
    if (this.disposed) return;
    const priorConnectionEndpoints = this.connections.endpoints;
    let removedTopology = false;
    const state = this.diff.apply(delta, changed => {
      for (const key of changed.removed) {
        this.renderMatrices.delete(key);
        this.warningStore.clearEntity(key);
        this.warningStore.forgetRotation(key);
        if (this.connections.has(key)) removedTopology = true;
        this.connections.remove(key);
        this.removeEntityVisual(key);
        this.removeEntityDesired(key);
        if (this.viewLinesByEntity.delete(key)) this.viewLinesDirty = true;
      }
      for (const key of changed.recompute) {
        if (!this.diff.has(key)) continue;
        this.renderMatrices.delete(key);
        this.warningStore.clearEntity(key);
      }
    }, poseMs);
    this.recomputeRows(state.recompute);
    if (state.promoted) this.reorderVisuals();
    for (const row of state.ioChanged) {
      this.connections.remove(row.entity);
      this.connections.add(row.entity, row);
    }
    this.connections.relay(removedTopology || state.topology, state.recompute, priorConnectionEndpoints, this.renderMatrices, this.diff.poses, key => this.visualMap.has(key));
    this.batches.flush();
    this.batches.disposeEmpty();
    if (this.viewLinesDirty) this.syncViewLines();
  }

  /** Rows that keep their warnings do not report their IO slots again. */
  private recomputeRows(recompute: ReadonlySet<string>, keepWarnings: (key: string) => boolean = () => false): void {
    for (const key of recompute) {
      const row = this.diff.row(key);
      if (!row) continue;
      // Resolve the pose even when no visual exists: IO connection lines and
      // composed children read these poses, exactly like the full pass which
      // resolves every row. Failure warnings stay suppressed for excluded
      // prefabs via poseWarn.
      const resolved = this.diff.pose(key);
      if (!keepWarnings(key)) this.emitIoReference(row);
      if (this.isExcluded(row)) {
        this.removeEntityVisual(key);
        this.removeEntityDesired(key);
        continue;
      }
      const result = this.computeEntity(key, resolved);
      if (!result) continue;
      this.commitVisual(key, result);
      this.applyEntityDesired(key, result.wanted);
    }
  }

  /** A previously excluded row gained a visual this delta and was appended at the
   * end of visualMap, but its canonical row position is mid-list. Rebuild
   * visualMap in rowMap key order once so the public entities list stays
   * ordered; ordinary moves/spawns/removals keep the cached-array fast paths. */
  private reorderVisuals(): void {
    const ordered = new Map<string, EntityVisual>();
    for (const key of this.diff.rows.keys()) {
      const view = this.visualMap.get(key);
      if (view) ordered.set(key, view);
    }
    this.visualMap = ordered;
    this.entityCache = null;
    this.labels = null;
  }

  private isExcluded(row: EntityState): boolean {
    const id = row.components.network.prefabId;
    return id !== null && id !== undefined && this.catalog.prefabs[id]?.category === 'excluded';
  }

  private poseWarn(code: string, entity: string, message: string): void {
    const row = this.diff.row(entity);
    const id = row?.components.network.prefabId;
    if (id === null || id === undefined || this.catalog.prefabs[id]?.category !== 'excluded') this.warningStore.push(entity, code, message);
  }

  private emitIoReference(row: EntityState): void {
    for (const slot of [...(row.components.io?.inputs ?? []), ...(row.components.io?.outputs ?? [])]) {
      if (slot.connectedId && slot.connectedId !== '0' && (!slot.connectedEntity || slot.connectedToSlot === null || slot.connectedToSlot < 0)) {
        this.warningStore.push(row.entity, 'io-reference', 'An IO slot lacks a verified visible lifetime/slot endpoint.');
      }
    }
  }

  // One entity's visual decision shared by setSnapshot/applyDelta.
  private computeEntity(key: string, pose: Pose | undefined): VisualResult | null {
    const result = buildEntityVisual(key, pose, this.visualContext);
    if (result?.view.category === 'player') {
      if (result.matrix) this.updateViewLine(key, result.matrix, this.diff.row(key)?.components.modelState?.lookDir ?? null);
      else if (this.viewLinesByEntity.delete(key)) this.viewLinesDirty = true;
    }
    return result;
  }

  // Record/clear one player's view-direction segment.
  private updateViewLine(key: string, matrix: THREE.Matrix4, lookDir: NullableVec3 | null): void {
    if (!isKnownVec3(lookDir) || (lookDir[0] === 0 && lookDir[1] === 0 && lookDir[2] === 0)) {
      if (this.viewLinesByEntity.delete(key)) this.viewLinesDirty = true;
      return;
    }
    const head = _scratchV.set(0, PLAYER_HEAD_Y, 0).applyMatrix4(matrix);
    const direction = _scratchD.set(-lookDir[0], lookDir[1], lookDir[2]).normalize();
    const from: Vec3 = [head.x + direction.x * PLAYER_HEAD_RADIUS, head.y + direction.y * PLAYER_HEAD_RADIUS, head.z + direction.z * PLAYER_HEAD_RADIUS];
    const to: Vec3 = [head.x + direction.x * (PLAYER_HEAD_RADIUS + VIEW_LINE_LENGTH), head.y + direction.y * (PLAYER_HEAD_RADIUS + VIEW_LINE_LENGTH), head.z + direction.z * (PLAYER_HEAD_RADIUS + VIEW_LINE_LENGTH)];
    const previous = this.viewLinesByEntity.get(key);
    if (previous && sameVec3(previous.from, from) && sameVec3(previous.to, to)) return;
    this.viewLinesByEntity.set(key, { from, to });
    this.viewLinesDirty = true;
  }

  private syncViewLines(): void {
    this.viewLines.set(this.viewLinesByEntity);
    this.viewLinesDirty = false;
  }

  setViewLines(show: boolean): void { this.viewLinesOn = show; this.applyViewLineState(); }

  setConnectionsVisible(show: boolean): void { this.connections.setEnabled(show); }

  private applyViewLineState(): void { this.viewLines.setEnabled(this.viewLinesOn && this.visibility.playersVisible); }

  // Players are the only category whose view lines also depend on a toggle.
  setPlayersVisible(show: boolean): void {
    if (this.applyVisibility('players', show)) this.applyViewLineState();
  }
  setBuildingsVisible(show: boolean): void { this.applyVisibility('buildings', show); }
  setDoorsVisible(show: boolean): void { this.applyVisibility('doors', show); }
  setDeployablesVisible(show: boolean): void { this.applyVisibility('deployables', show); }
  /** Show or hide rows whose prefab the catalog does not know. They draw as proxies. */
  setPrefabsVisible(show: boolean): void { this.applyVisibility('prefabs', show); }

  /** Show or hide the rows of one toggle. Hidden rows keep their desired state,
   * so showing them again needs no recomputation. */
  private applyVisibility(toggle: keyof VisibilityToggles, show: boolean): boolean {
    if (this.disposed || !this.visibility.set(toggle, show)) return false;
    const belongs = this.visibility.belongs(toggle);
    for (const [key, view] of this.visualMap) {
      if (!belongs(view)) continue;
      if (show && !this.visibility.isHidden(view.prefabId, view.category)) this.applyEntityDesired(key, this.desiredByEntity.get(key) ?? null);
      else if (!show) this.hideEntityDesired(key);
    }
    this.batches.flush();
    this.batches.disposeEmpty();
    return true;
  }

  // X-ray overlay: players draw on top (depth off).
  setPlayerOverlay(enable: boolean): void {
    if (this.playerOverlay === enable || this.disposed) return;
    this.playerOverlay = enable;
    this.batches.setPlayerOverlay(enable);
    this.viewLines.setOverlay(enable);
  }

  // Commit one visual; updates reuse the live view object.
  private commitVisual(key: string, result: VisualResult): void {
    const { view, rotations } = result;
    if (result.matrix) this.renderMatrices.set(key, result.matrix);
    else this.renderMatrices.delete(key);
    const previous = this.visualMap.get(key);
    this.warningStore.trackPlacement(previous ?? null, view);
    this.warningStore.trackRotation(key, rotations);
    if (view.category === 'player') this.playerVisuals.set(key, previous ?? view);
    else this.playerVisuals.delete(key);
    if (previous) {
      previous.name = view.name;
      previous.category = view.category;
      previous.prefabId = view.prefabId;
      previous.position = view.position;
      previous.clanId = view.clanId;
      previous.selected = view.selected;
      previous.proxy = view.proxy;
      previous.rendered = view.rendered;
      previous.rawModel = view.rawModel;
      previous.renderKey = view.renderKey;
      previous.referenceProxy = view.referenceProxy;
      previous.placement = view.placement;
      this.labels?.put(previous);
      return;
    }
    this.visualMap.set(key, view);
    this.entityCache?.push(view);
    this.labels?.put(view);
  }

  private removeEntityVisual(key: string): void {
    const previous = this.visualMap.get(key);
    if (!previous) return;
    this.renderMatrices.delete(key);
    this.warningStore.trackPlacement(previous, null);
    this.warningStore.forgetRotation(key);
    this.visualMap.delete(key);
    this.playerVisuals.delete(key);
    this.entityCache = null;
    this.labels?.drop(key);
    if (this.viewLinesByEntity.delete(key)) this.viewLinesDirty = true;
  }

  // Diff desired entries; hidden categories track state for restore.
  private applyEntityDesired(key: string, next: Map<string, Desired> | null): void {
    const prefabId = this.diff.row(key)?.components.network.prefabId;
    const category = prefabId === null || prefabId === undefined ? 'unknown' : this.catalog.prefabs[prefabId]?.category ?? 'unknown';
    const hidden = this.visibility.isHidden(prefabId, category);
    const previous = this.desiredByEntity.get(key);
    if (previous) {
      for (const [renderKey, old] of previous) {
        const fresh = next?.get(renderKey);
        if (fresh && fresh.model === old.model) continue;
        // A dropped renderKey leaves every active map, hidden or not, so a
        // later removal cannot strand the group key and leak the batch.
        this.batches.remove(renderKey, old.model);
        this.desired.delete(renderKey);
      }
    }
    if (!next) {
      if (previous) this.desiredByEntity.delete(key);
      return;
    }
    for (const [renderKey, value] of next) {
      const existing = this.desired.get(renderKey);
      if (existing && existing.model === value.model) {
        this.desired.set(renderKey, value);
        if (!hidden) this.batches.update(renderKey, value);
        continue;
      }
      // Hidden categories skip the active map so restore re-acquires groups.
      if (hidden) continue;
      this.desired.set(renderKey, value);
      this.batches.set(renderKey, value);
    }
    this.desiredByEntity.set(key, next);
  }

  /** Re-evaluate how rows look after a selection, colour, or model change. No row
   * moved, so poses stay; only a lock sits on the bounds of its host's model. */
  private refreshEntities(keys: Iterable<string>): void {
    const rows = new Set<string>();
    const locks = new Set<string>();
    for (const key of keys) {
      rows.add(key);
      this.addLocks(key, locks);
    }
    this.refreshRows(rows, locks);
  }

  /** Collect the locks that sit on an entity. */
  private addLocks(host: string, locks: Set<string>): void {
    for (const child of this.diff.children(host)) if (this.diff.row(child)?.components.lock) locks.add(child);
  }

  private refreshRows(rows: Set<string>, locks: ReadonlySet<string>): void {
    for (const key of locks) rows.add(key);
    // A row without a pose keeps the warning that says why it has none.
    const keep = (key: string): boolean => !this.diff.pose(key);
    for (const key of rows) if (!keep(key)) this.warningStore.clearEntity(key);
    this.recomputeRows(rows, keep);
    if (locks.size) this.connections.relay(false, locks, this.connections.endpoints, this.renderMatrices, this.diff.poses, key => this.visualMap.has(key));
    this.batches.flush();
    this.batches.disposeEmpty();
    if (this.viewLinesDirty) this.syncViewLines();
  }

  /** Show the instances of a model that has loaded. Each row was evaluated while
   * its model was missing, so only the result of the load changes: the proxy box
   * goes, the model comes. A failed load evaluates its rows again. */
  private modelSettled(model: string, renderKeys: readonly string[]): void {
    const entityOf = (renderKey: string): string => renderKey.slice(0, renderKey.indexOf('/'));
    if (!this.batches.isReady(model)) { this.refreshEntities(renderKeys.map(entityOf)); return; }
    const locks = new Set<string>();
    for (const renderKey of renderKeys) {
      const value = this.desired.get(renderKey);
      if (value) this.batches.update(renderKey, value);
      const key = entityOf(renderKey);
      const view = this.visualMap.get(key);
      // A skirt hangs below a body that has its own model.
      if (!view || renderKey !== `${view.renderKey}/body`) continue;
      this.dropProxy(key, view);
      this.addLocks(key, locks);
    }
    this.refreshRows(new Set(), locks);
  }

  private dropProxy(key: string, view: EntityVisual): void {
    const proxy = `${view.renderKey}/proxy`;
    if (!this.desiredByEntity.get(key)?.delete(proxy)) return;
    this.batches.remove(proxy, '$proxy');
    this.desired.delete(proxy);
    this.warningStore.remove(key, LOADING.code, LOADING.message);
    // A building part always draws a labelled reference; see buildEntityVisual.
    view.proxy = view.referenceProxy = view.category === 'building';
    if (view.referenceProxy) this.poseWarn(REFERENCE.code, key, REFERENCE.message);
  }

  /** Remove one entity's render entries from the GPU batches and the active
   * desired map without dropping the recorded desiredByEntity state (kept for
   * the restore path of the hide toggles). Group keys stay intact so
   * a batch whose instances are all hidden is not disposed while hidden: a
   * disposed group would read as "Model is loading" on the next delta and
   * pollute the desired state with a proxy fallback. */
  private hideEntityDesired(key: string): void {
    const previous = this.desiredByEntity.get(key);
    if (!previous) return;
    for (const [renderKey, old] of previous) {
      this.batches.hide(renderKey, old.model);
      this.desired.delete(renderKey);
    }
  }

  private removeEntityDesired(key: string): void {
    const previous = this.desiredByEntity.get(key);
    if (!previous) return;
    for (const [renderKey, old] of previous) {
      this.batches.remove(renderKey, old.model);
      this.desired.delete(renderKey);
    }
    this.desiredByEntity.delete(key);
  }

  /** Asset, batch, instance, and pending-model counts. */
  private get usage() {
    return { ...this.assets.usage, ...this.batches.usage };
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.batches.dispose();
    this.connections.dispose(this.parent);
    this.viewLines.dispose(this.parent);
    this.desired.clear();
    this.desiredByEntity.clear();
    this.diff.clear();
    this.visualMap.clear();
    this.playerVisuals.clear();
    this.renderMatrices.clear();
    this.warningStore.clear();
    this.connections.clear();
    this.entityCache = null;
    this.labels = null;
    this.viewLinesByEntity.clear();
    this.viewLinesDirty = false;
  }
}
