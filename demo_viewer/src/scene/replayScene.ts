import * as THREE from 'three';
import { AssetLibrary, loadAssetCatalog } from './assets.ts';
import type { AssetCatalog } from './assets.ts';
import { DEFAULT_DECOR_DISTANCE, MAX_DECOR_DISTANCE, MIN_DECOR_DISTANCE, DecorObjects } from './decorObjects.ts';
import { FlyCamera } from './camera.ts';
import { WorldObjects } from './worldObjects.ts';
import type { EntityVisual, SceneWarning } from './worldObjects.ts';
import { EMPTY } from './worldDiff.ts';
import { MAX_SCENE_LABELS } from './labels.ts';
import { LabelRenderer } from './labelRenderer.ts';
import { TerrainLayer } from './terrainLayer.ts';
import type { TerrainOptions } from './terrainLayer.ts';
import { ViewState } from './viewState.ts';
import type { PlayerLabelToggles, ViewToggles } from '../viewTypes.ts';
import type { AdvanceDelta, DecorPlacement, Snapshot } from '../replay/types.ts';
import type { TerrainData } from '../replay/types.ts';

/** Coordinate scene systems and expose derived render information. The UI and
 * replay worker keep ownership of their state. */
export const WARN_CATALOG_LOADING = 'The asset catalog is loading. World models appear when it finishes.';
export const WARN_CATALOG_FAILED_PREFIX = 'The asset catalog could not load: ';
export const WARN_CATALOG_FAILED_SUFFIX = '. Run "rdp-cli assets fetch" (or click Fetch Assets in the launcher) to prepare it. Buildings, deployables, and players cannot render without it.';
export const WARN_LABELS_OVERFLOW = `Only the nearest ${MAX_SCENE_LABELS} visible scene labels are drawn. Current names and proxy information remain available through entities and players.`;

/** Scene background, in sRGB. */
const BACKGROUND_HEX = 0x17191b;
const HEMI_SKY_HEX = 0xddeeff;
const HEMI_GROUND_HEX = 0x55605a;
const HEMI_INTENSITY = 3.1;
const SUN_INTENSITY = 3.5;
const SUN_POSITION: readonly [number, number, number] = [1200, 2000, 900];
/** First camera pose before any replay positions it: scene origin + 8/6/8 m. */
const START_CAMERA_OFFSET: readonly [number, number, number] = [8, 6, 8];
/** Camera offset from the terrain centre when no player positioned the camera. */
const TERRAIN_CAMERA_OFFSET: readonly [number, number, number] = [35, 25, 35];
const MAX_PIXEL_RATIO = 2;

export class ReplayScene {
  readonly controls: FlyCamera;
  private readonly renderer: THREE.WebGLRenderer;
  private readonly scene = new THREE.Scene();
  private readonly objects = new THREE.Group();
  private readonly decorRoot = new THREE.Group();
  private readonly observer: ResizeObserver;
  private readonly catalogRequest = new AbortController();
  private catalog?: AssetCatalog;
  /** Settles when the one catalog request ends: null on success (or after
   * dispose), or the user-facing failure message. Never rejects. */
  readonly catalogLoad: Promise<string | null>;
  private world?: WorldObjects;
  private decor?: DecorObjects;
  private decorPlacements: readonly DecorPlacement[] = [];
  private decorDistance = DEFAULT_DECOR_DISTANCE;
  private snapshot: Snapshot = EMPTY;
  /** Deltas received before the catalog created the world; replayed on creation. */
  private pendingDeltas: AdvanceDelta[] = [];
  private assetError?: string;
  private disposed = false;
  private positioned = false;
  private selected: string | null = null;
  private readonly terrain: TerrainLayer;
  private readonly views = new ViewState();
  private readonly labels: LabelRenderer;

  constructor(canvas: HTMLCanvasElement, isEditing: (target: unknown) => boolean, renderer?: THREE.WebGLRenderer) {
    this.renderer = renderer ?? new THREE.WebGLRenderer({ canvas, antialias: true });
    // Data viewer: show source colors as-is, no cinematic tone mapping wash.
    this.renderer.toneMapping = THREE.NoToneMapping;
    this.renderer.outputColorSpace = THREE.SRGBColorSpace;
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, MAX_PIXEL_RATIO));
    this.scene.background = new THREE.Color().setHex(BACKGROUND_HEX, THREE.SRGBColorSpace);
    // Light intensities use physical Three.js lighting units.
    this.scene.add(new THREE.HemisphereLight(HEMI_SKY_HEX, HEMI_GROUND_HEX, HEMI_INTENSITY));
    const sun = new THREE.DirectionalLight(0xffffff, SUN_INTENSITY);
    sun.position.fromArray(SUN_POSITION);
    this.scene.add(sun, this.objects, this.decorRoot);
    this.controls = new FlyCamera(canvas, isEditing);
    this.controls.setPosition([...START_CAMERA_OFFSET] as [number, number, number]);
    this.controls.camera.lookAt(0, 0, 0);
    this.terrain = new TerrainLayer(this.scene, this.renderer, center => {
      if (this.positioned) return;
      this.controls.setPosition([center.x + TERRAIN_CAMERA_OFFSET[0], center.y + TERRAIN_CAMERA_OFFSET[1], center.z + TERRAIN_CAMERA_OFFSET[2]]);
      this.controls.camera.lookAt(center);
    });
    const resize = (): void => {
      const width = Math.max(1, canvas.clientWidth);
      const height = Math.max(1, canvas.clientHeight);
      this.renderer.setSize(width, height, false);
      this.controls.camera.aspect = width / height;
      this.controls.camera.updateProjectionMatrix();
    };
    this.observer = new ResizeObserver(resize);
    this.observer.observe(canvas);
    resize();
    this.catalogLoad = loadAssetCatalog(undefined, this.catalogRequest.signal).then(catalog => {
      if (this.disposed) return null;
      this.catalog = catalog;
      this.newWorld();
      return null;
    }, (error: unknown) => {
      if (this.disposed) return null;
      this.assetError = String(error);
      return `${WARN_CATALOG_FAILED_PREFIX}${this.assetError}${WARN_CATALOG_FAILED_SUFFIX}`;
    });
    this.labels = new LabelRenderer({
      scene: this.scene,
      canvas,
      camera: this.controls.camera,
      entities: () => this.entities,
      hidden: row => this.rowHidden(row),
      snapshotRow: entity => this.world?.row(entity),
    });
  }

  /** Dispose the current world and decor. The decor goes first: it releases its
   * handles back into the library that the world owns. */
  private clearWorld(): void {
    this.decor?.dispose();
    this.world?.dispose();
    this.decor = undefined;
    this.world = undefined;
  }

  private newWorld(): void {
    this.clearWorld();
    if (!this.catalog) return;
    // One library per scene: world and decor share the loaded GLB resources.
    // WorldObjects.dispose releases the shared library.
    const assets = new AssetLibrary(this.catalog);
    this.world = new WorldObjects(this.objects, this.catalog, assets);
    this.decor = new DecorObjects(this.decorRoot, this.catalog, assets);
    this.decor.setMaxDistance(this.decorDistance);
    this.decor.setPlacements(this.decorPlacements);
    this.world.setSelection(this.selected);
    this.applyViewToggles(this.viewToggleState(), this.playerLabelToggleState());
    const pending = this.pendingDeltas;
    this.pendingDeltas = [];
    this.setSnapshot(this.snapshot);
    for (const delta of pending) this.world.applyDelta(delta);
  }

  /** Apply UI view/label toggles to the scene systems. */
  applyViewToggles(view: ViewToggles, playerLabels: PlayerLabelToggles): void {
    this.setClanColors(view.clan);
    this.setLabelAnnotations(view.labels);
    this.setViewLines(view.viewLines);
    this.setWiresVisible(view.showWiresPipes);
    this.setPlayersVisible(view.showPlayers);
    this.setBuildingsVisible(view.showBuildings);
    this.setDoorsVisible(view.showDoors);
    this.setDeployablesVisible(view.showDeployables);
    this.setPrefabsVisible(view.showPrefabs);
    this.setPlayerOverlay(view.overlayPlayers);
    this.setTerrainOptions({ visible: view.terrainMesh, wireframe: view.terrainWireframe, material: view.terrainTexture ? 'surface' : 'gray' });
    this.setPlayerLabelsVisible(playerLabels.showPlayerLabels);
    this.setPlayerGearVisible(playerLabels.playerGear);
    this.setPlayerBeltVisible(playerLabels.playerBelt);
  }

  private viewToggleState(): ViewToggles {
    return this.views.viewToggles(this.terrain.options);
  }

  private playerLabelToggleState(): PlayerLabelToggles {
    return this.views.playerLabelToggles();
  }

  setSnapshot(snapshot: Snapshot): void {
    if (this.disposed) return;
    this.snapshot = snapshot;
    this.pendingDeltas = [];
    this.world?.setSnapshot(snapshot);
    if (!this.positioned) {
      const player = this.world?.entities.find(row => row.category === 'player' && row.position);
      if (player?.position) {
        const [x, y, z] = player.position;
        this.controls.setPosition([x + START_CAMERA_OFFSET[0], y + START_CAMERA_OFFSET[1], z + START_CAMERA_OFFSET[2]]);
        this.controls.camera.lookAt(x, y, z);
        this.positioned = true;
      }
    }
  }

  // Incremental playback: recompute only changed entities + pose dependants.
  applyDelta(delta: AdvanceDelta): void {
    if (this.disposed) return;
    if (!this.world) {
      // A failed catalog never creates a world; do not queue without bound.
      if (!this.assetError) this.pendingDeltas.push(delta);
      return;
    }
    this.world.applyDelta(delta);
  }

  async setTerrain(data: TerrainData | null): Promise<void> {
    return this.terrain.set(data);
  }

  setTerrainOptions(options: Partial<TerrainOptions>): void {
    this.terrain.setOptions(options);
  }

  setDecor(placements: readonly DecorPlacement[] | null): void {
    this.decorPlacements = placements ?? [];
    this.decor?.setPlacements(this.decorPlacements);
  }

  /** Camera distance in metres inside which decor renders, clamped to 0..2000.
   * A non-finite value is ignored, like DecorObjects.setMaxDistance. */
  setDecorDistance(value: number): void {
    if (!Number.isFinite(value)) return;
    this.decorDistance = Math.max(MIN_DECOR_DISTANCE, Math.min(value, MAX_DECOR_DISTANCE));
    this.decor?.setMaxDistance(this.decorDistance);
  }

  get decorRenderDistance(): number {
    return this.decorDistance;
  }

  setSelection(entity: string | null): void {
    this.selected = entity;
    this.world?.setSelection(entity);
  }

  setClanColors(enabled: boolean): void {
    this.views.setClanColors(enabled);
    this.world?.setClanColors(enabled);
  }

  setLabelAnnotations(show: boolean): void { this.views.setLabelAnnotations(show); }

  setPlayerLabelsVisible(show: boolean): void { this.views.setPlayerLabelsVisible(show); }

  setPlayerLabelDistances(full: number, max: number): void {
    this.views.setPlayerLabelDistances(full, max);
  }

  setPlayerGearVisible(show: boolean): void { this.views.setPlayerGearVisible(show); }

  setPlayerBeltVisible(show: boolean): void { this.views.setPlayerBeltVisible(show); }

  get labelDistances(): { full: number; max: number } {
    return this.views.labelDistances;
  }

  setViewLines(show: boolean): void {
    this.views.setViewLines(show);
    this.world?.setViewLines(show);
  }

  setWiresVisible(show: boolean): void {
    this.views.setWiresVisible(show);
    this.world?.setConnectionsVisible(show);
  }

  setPlayersVisible(show: boolean): void {
    this.views.setPlayersVisible(show);
    this.world?.setPlayersVisible(show);
  }

  setBuildingsVisible(show: boolean): void {
    this.views.setBuildingsVisible(show);
    this.world?.setBuildingsVisible(show);
  }

  setDoorsVisible(show: boolean): void {
    this.views.setDoorsVisible(show);
    this.world?.setDoorsVisible(show);
  }

  setDeployablesVisible(show: boolean): void {
    this.views.setDeployablesVisible(show);
    this.world?.setDeployablesVisible(show);
  }

  setPrefabsVisible(show: boolean): void {
    this.views.setPrefabsVisible(show);
    this.world?.setPrefabsVisible(show);
  }

  setPlayerOverlay(enable: boolean): void {
    this.views.setPlayerOverlay(enable);
    this.world?.setPlayerOverlay(enable);
  }

  get entities(): readonly EntityVisual[] { return this.world?.entities ?? []; }

  getEntityVisual(entity: string): EntityVisual | undefined { return this.world?.getVisual(entity); }

  /** A hidden category is also excluded from scene labels and picking. The
   * world owns the toggle state for both labels and batches. */
  private rowHidden(row: EntityVisual): boolean {
    return this.world?.isHidden(row.prefabId, row.category) ?? false;
  }

  // Public prefab short name for an entity prefab id, or null.
  prefabName(prefabId: number): string | null {
    return this.catalog?.prefabs[prefabId]?.name ?? null;
  }

  get warnings(): readonly SceneWarning[] {
    const decorErrors = this.decor?.loadErrors ?? [];
    return [
      ...(this.world?.warnings ?? []),
      ...decorErrors.map(message => ({ code: 'decor', entity: null, message })),
      ...(!this.catalog ? [{ code: 'catalog', entity: null, message: this.assetError
        ? `${WARN_CATALOG_FAILED_PREFIX}${this.assetError}${WARN_CATALOG_FAILED_SUFFIX}`
        : WARN_CATALOG_LOADING }] : []),
      ...(this.labels.overflow ? [{ code: 'labels', entity: null, message: WARN_LABELS_OVERFLOW }] : []),
    ];
  }

  pickLabel(clientX: number, clientY: number): string | null {
    return this.labels.pick(clientX, clientY);
  }

  reset(): void {
    if (this.disposed) return;
    this.snapshot = EMPTY;
    this.pendingDeltas = [];
    this.selected = null;
    this.positioned = false;
    this.terrain.clear();
    this.labels.remove();
    this.views.reset();
    this.decorPlacements = [];
    this.decorDistance = DEFAULT_DECOR_DISTANCE;
    this.newWorld();
  }

  update(dtSeconds: number): void {
    if (this.disposed) return;
    this.controls.update(dtSeconds);
    this.labels.draw(this.views.labelSettings());
    this.decor?.update(this.controls.camera.position);
    this.renderer.render(this.scene, this.controls.camera);
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.catalogRequest.abort();
    this.terrain.dispose();
    this.labels.remove();
    this.clearWorld();
    this.pendingDeltas = [];
    this.observer.disconnect();
    this.controls.dispose();
    this.renderer.dispose();
  }
}
