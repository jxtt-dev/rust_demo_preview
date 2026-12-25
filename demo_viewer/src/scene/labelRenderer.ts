import * as THREE from 'three';
import {
  LabelSlotPool, labelShown, playerLabelMode, visibleLabels,
  PLAYER_FULL_LABEL_DISTANCE, PLAYER_LABEL_DISTANCE,
} from './labels.ts';
import type { LabelIcon, LabelSettings } from './labels.ts';
import type { EntityVisual } from './entityVisual.ts';
import { labelHeight, type LabelRows } from './labelRows.ts';
import { buildContent, fillLabelInputs, labelContentInputs, labelSignature, sameLabelInputs } from './labelContent.ts';
import type { ContentMemory, LabelContent } from './labelContent.ts';
import { clanColorCss, itemImageUrl } from '../utils.ts';
import type { EntityState } from '../replay/types.ts';

const _labelPoint = new THREE.Vector3();
const _pickRay = new THREE.Raycaster();
const _pickNdc = new THREE.Vector2();
const _pickTargets: THREE.Object3D[] = [];
const _labelDepthView = new THREE.Vector3();

// Canvas uses a fixed ratio so text/icons do not stretch.
const LABEL_BASE_H = 48;
const LABEL_ICON_SIZE = 48;
const LABEL_ICON_GAP = 4;
const LABEL_ROW_H = LABEL_ICON_SIZE + LABEL_ICON_GAP;
const LABEL_DISTANT_SIZE = 8;      // distant clan square, 8 screen px
const LABEL_BASE_WIDTH = 512;

const LABEL_SCREEN_RATIO = 220 / 512;
const LABEL_LEFT = 8;      // left padding before swatch/name/icon rows
const LABEL_SWATCH = 14;   // clan swatch width
const LABEL_SWATCH_TOP = 10;
const LABEL_SWATCH_HEIGHT = 28;
const LABEL_TEXT_GAP = 6;  // gap between swatch and name text
const LABEL_RIGHT = 12;    // right padding behind name/icon rows
const LABEL_NAME_MIN_CHARS = 3;
const LABEL_TEXT_FONT = '28px sans-serif';
const LABEL_TEXT_BASELINE_Y = 34;
const LABEL_TEXT_COLOR = '#ffffff';
const LABEL_BACKGROUND = '#17191bdd';
const LABEL_ICON_FONT = '24px monospace';
const LABEL_ICON_LETTER_COLOR = '#a09b91';
const LABEL_ICON_BACKING = '#090b0e';
const LABEL_ICON_PADDING = 4;
const LABEL_ICON_EMPTY_FILL = 'rgba(255, 255, 255, 0.04)';
const LABEL_ICON_HELD_FILL = 'rgba(239, 236, 227, 0.09)';
const LABEL_ICON_EMPTY_BORDER = 'rgba(255, 255, 255, 0.08)';
const LABEL_ICON_BORDER = '#5a5e66';
const LABEL_ICON_BORDER_HELD = '#efece3';

const LABEL_NAME_MIN_MEASURE = 'M'.repeat(LABEL_NAME_MIN_CHARS);
const LABEL_SELECTED = '#ffdd44';

// Fit name width or widest icon row.
function labelCanvasWidth(content: { swatch: boolean; rows: readonly (readonly LabelIcon[])[] }, nameTextWidth: number, minNameTextWidth: number): number {
  const textWidth = (content.swatch ? LABEL_LEFT + LABEL_SWATCH + LABEL_TEXT_GAP : LABEL_LEFT) + Math.max(nameTextWidth, minNameTextWidth) + LABEL_RIGHT;
  let iconWidth = 0;
  for (const row of content.rows) {
    const w = LABEL_LEFT + row.length * (LABEL_ICON_SIZE + LABEL_ICON_GAP) - LABEL_ICON_GAP + LABEL_RIGHT;
    if (w > iconWidth) iconWidth = w;
  }
  return Math.ceil(Math.max(textWidth, iconWidth));
}

// True when the canvas resized and its CanvasTexture must be rebuilt.
function labelResizeNeeded(current: { width: number; height: number }, dims: { width: number; height: number }): boolean {
  return current.width !== dims.width || current.height !== dims.height;
}

function get2d(canvas: HTMLCanvasElement): CanvasRenderingContext2D {
  const context = canvas.getContext('2d');
  if (!context) throw new Error('2d canvas context unavailable');
  return context;
}

// Camera-space depth in metres; 0 on/behind the near plane.
function labelDepth(camera: THREE.PerspectiveCamera, point: THREE.Vector3): number {
  _labelDepthView.copy(point).applyMatrix4(camera.matrixWorldInverse);
  return _labelDepthView.z < 0 ? -_labelDepthView.z : 0;
}

// World units per screen pixel at a depth.
function worldPerPixel(camera: THREE.PerspectiveCamera, depth: number, canvasHeight: number): number {
  return depth > 0 ? 2 * Math.tan(THREE.MathUtils.degToRad(camera.fov / 2)) * depth / Math.max(1, canvasHeight) : 0;
}

interface LabelSlot {
  sprite: THREE.Sprite;
  context: CanvasRenderingContext2D;
  texture: THREE.CanvasTexture;
  canvas: HTMLCanvasElement;
  signature: string;
  dirty: boolean;
  entity: string | null;
}
interface IconEntry { img: HTMLImageElement | null; settled: boolean }

// Owns sprite labels: stable slots, fixed screen-pixel painting, icon cache, picking.
export class LabelRenderer {
  private readonly scene: THREE.Scene;
  private readonly canvas: HTMLCanvasElement;
  private readonly camera: THREE.PerspectiveCamera;
  private readonly entities: (annotations: boolean) => readonly LabelRows[];
  private readonly hidden: (row: EntityVisual) => boolean;
  private readonly snapshotRow: (entity: string) => EntityState | undefined;
  private readonly invalidate: () => void;
  private readonly labelSlots: LabelSlot[] = [];
  private readonly labelSlotPool = new LabelSlotPool<LabelSlot>(() => this.createLabelSlot(), slot => this.destroyLabelSlot(slot));
  private readonly activeLabels = new Set<string>();
  // Assembled content per entity, rebuilt only when its inputs change.
  private readonly contentCache = new Map<string, ContentMemory>();
  // Item-icon cache keyed by shortname (crossOrigin set before src for WebGL upload).
  private readonly iconCache = new Map<string, IconEntry>();
  private readonly iconWaiters = new Map<string, Set<LabelSlot>>();
  private labelGeometry?: THREE.BufferGeometry;
  private settings: LabelSettings = {
    annotations: false, playerLabelsVisible: true,
    playerFullLabelDistance: PLAYER_FULL_LABEL_DISTANCE, playerLabelDistance: PLAYER_LABEL_DISTANCE,
    playerGearVisible: false, playerBeltVisible: false,
  };

  overflow = false;

  constructor(options: {
    scene: THREE.Scene;
    canvas: HTMLCanvasElement;
    camera: THREE.PerspectiveCamera;
    /** Label candidates: every entity with annotations, otherwise the players. */
    entities: (annotations: boolean) => readonly LabelRows[];
    hidden: (row: EntityVisual) => boolean;
    snapshotRow: (entity: string) => EntityState | undefined;
    /** A label must repaint although neither the view nor the replay changed. */
    invalidate?: () => void;
  }) {
    this.scene = options.scene; this.canvas = options.canvas; this.camera = options.camera;
    this.entities = options.entities; this.hidden = options.hidden; this.snapshotRow = options.snapshotRow;
    this.invalidate = options.invalidate ?? (() => {});
  }

  // Fresh CanvasTexture; rebuilds need new GPU storage after a resize.
  private createTexture(canvas: HTMLCanvasElement): THREE.CanvasTexture {
    const texture = new THREE.CanvasTexture(canvas);
    texture.colorSpace = THREE.SRGBColorSpace;
    texture.minFilter = THREE.LinearFilter;
    texture.generateMipmaps = false;
    return texture;
  }

  // Client coordinates -> clicked player label, or null.
  pick(clientX: number, clientY: number): string | null {
    const bounds = this.canvas.getBoundingClientRect();
    _pickNdc.set((clientX - bounds.left) / bounds.width * 2 - 1, -(clientY - bounds.top) / bounds.height * 2 + 1);
    _pickRay.setFromCamera(_pickNdc, this.camera);
    _pickTargets.length = 0;
    for (const slot of this.labelSlots) {
      if (slot.sprite.visible && slot.entity !== null) _pickTargets.push(slot.sprite);
    }
    if (_pickTargets.length === 0) return null;
    const hit = _pickRay.intersectObjects(_pickTargets, false)[0];
    if (!hit) return null;
    return this.labelSlots.find(slot => slot.sprite === hit.object)?.entity ?? null;
  }

  /** Content and repaint signature for one label. The cached input object is
   * updated in place and compared field by field, so a steady frame allocates
   * nothing per label. */
  private contentFor(row: EntityVisual, distance: number, annotations: boolean): ContentMemory {
    const state = row.category === 'player' ? this.snapshotRow(row.entity) : undefined;
    let cached = this.contentCache.get(row.entity);
    if (!cached) {
      const inputs = labelContentInputs(row, distance, annotations, state, this.settings);
      cached = { inputs, next: { ...inputs }, content: null, signature: '' };
      this.contentCache.set(row.entity, cached);
      this.rebuildContent(cached, row, state, annotations);
    } else {
      fillLabelInputs(cached.next, row, distance, annotations, state, this.settings);
      if (!sameLabelInputs(cached.inputs, cached.next)) {
        cached.inputs = cached.next;
        cached.next = { ...cached.inputs };
        this.rebuildContent(cached, row, state, annotations);
      }
    }
    return cached;
  }

  private rebuildContent(memory: ContentMemory, row: EntityVisual, state: EntityState | undefined, annotations: boolean): void {
    memory.content = buildContent(row, memory.inputs.mode, annotations, state, this.settings);
    memory.signature = memory.content ? labelSignature(memory.content) : '';
  }

  // Resized canvases need new GPU storage.
  private paintLabel(slot: LabelSlot, content: LabelContent): void {
    const { context, canvas } = slot;
    const dims = this.labelDimensions(slot, content);
    const rebuild = labelResizeNeeded(canvas, dims);
    if (canvas.width !== dims.width) canvas.width = dims.width;
    if (canvas.height !== dims.height) canvas.height = dims.height;
    if (rebuild) {
      slot.texture.dispose();
      slot.texture = this.createTexture(canvas);
      slot.sprite.material.map = slot.texture;
    }
    const texture = slot.texture;
    const w = dims.width, h = dims.height;
    context.clearRect(0, 0, w, h);
    if (content.kind === 'distant') {
      context.fillStyle = content.swatch ?? clanColorCss(null);
      context.fillRect(0, 0, w, h);
    } else {
      context.fillStyle = LABEL_BACKGROUND;
      context.fillRect(0, 0, w, h);
      if (content.swatch) {
        context.fillStyle = content.swatch;
        context.fillRect(LABEL_LEFT, LABEL_SWATCH_TOP, LABEL_SWATCH, LABEL_SWATCH_HEIGHT);
      }
      context.fillStyle = LABEL_TEXT_COLOR;
      context.font = LABEL_TEXT_FONT;
      context.fillText(content.text, content.swatch ? LABEL_LEFT + LABEL_SWATCH + LABEL_TEXT_GAP : LABEL_LEFT, LABEL_TEXT_BASELINE_Y);
      let y = LABEL_BASE_H;
      for (const row of content.rows) {
        let x = LABEL_LEFT;
        for (const icon of row) {
          this.paintIcon(slot, x, y, icon);
          x += LABEL_ICON_SIZE + LABEL_ICON_GAP;
        }
        y += LABEL_ROW_H;
      }
    }
    // Selected labels get a yellow border.
    if (content.selected) {
      context.strokeStyle = LABEL_SELECTED;
      context.lineWidth = 2;
      context.strokeRect(1, 1, w - 2, h - 2);
    }
    texture.needsUpdate = true;
  }

  // Load and cache one item icon; late loads mark waiting slots dirty.
  private requestIcon(shortname: string, slot: LabelSlot): HTMLImageElement | null {
    let entry = this.iconCache.get(shortname);
    if (!entry) {
      entry = { img: null, settled: false };
      this.iconCache.set(shortname, entry);
      this.waitIcon(shortname, slot);
      const img = new Image();
      img.crossOrigin = 'anonymous';
      const captured = entry;
      img.onload = () => { captured.img = img; captured.settled = true; this.flushIconWaiters(shortname); };
      img.onerror = () => { captured.settled = true; this.flushIconWaiters(shortname); };
      img.src = itemImageUrl(shortname);
    } else if (!entry.settled) {
      this.waitIcon(shortname, slot);
    }
    return entry.img;
  }

  private waitIcon(shortname: string, slot: LabelSlot): void {
    let waiters = this.iconWaiters.get(shortname);
    if (!waiters) { waiters = new Set(); this.iconWaiters.set(shortname, waiters); }
    waiters.add(slot);
  }

  private flushIconWaiters(shortname: string): void {
    const waiters = this.iconWaiters.get(shortname);
    if (!waiters) return;
    this.iconWaiters.delete(shortname);
    for (const slot of waiters) slot.dirty = true;
    this.invalidate();
  }

  // Drop pending icon waiters for a recycled slot.
  private dropIconWaiters(slot: LabelSlot): void {
    for (const waiters of this.iconWaiters.values()) waiters.delete(slot);
  }

  // One square icon cell matching the inspector slot.
  private paintIcon(slot: LabelSlot, x: number, y: number, icon: LabelIcon): void {
    const { context } = slot;
    const empty = icon.shortname === null && icon.displayName === null;
    context.fillStyle = (!empty && icon.held) ? LABEL_ICON_HELD_FILL : LABEL_ICON_EMPTY_FILL;
    context.fillRect(x, y, LABEL_ICON_SIZE, LABEL_ICON_SIZE);
    if (!empty) {
      const letter = (icon.displayName ?? icon.shortname ?? '?').charAt(0).toUpperCase();
      context.fillStyle = LABEL_ICON_LETTER_COLOR;
      context.font = LABEL_ICON_FONT;
      context.textAlign = 'center';
      context.textBaseline = 'middle';
      context.fillText(letter, x + LABEL_ICON_SIZE / 2, y + LABEL_ICON_SIZE / 2);
      context.textAlign = 'left';
      context.textBaseline = 'alphabetic';
      if (icon.shortname) {
        const img = this.requestIcon(icon.shortname, slot);
        if (img) {
          // Opaque backing hides the placeholder letter.
          context.fillStyle = LABEL_ICON_BACKING;
          context.fillRect(x + LABEL_ICON_PADDING, y + LABEL_ICON_PADDING, LABEL_ICON_SIZE - LABEL_ICON_PADDING * 2, LABEL_ICON_SIZE - LABEL_ICON_PADDING * 2);
          context.drawImage(img, x + LABEL_ICON_PADDING, y + LABEL_ICON_PADDING, LABEL_ICON_SIZE - LABEL_ICON_PADDING * 2, LABEL_ICON_SIZE - LABEL_ICON_PADDING * 2);
        }
      }
    }
    context.strokeStyle = empty ? LABEL_ICON_EMPTY_BORDER : (icon.held ? LABEL_ICON_BORDER_HELD : LABEL_ICON_BORDER);
    context.lineWidth = 1;
    context.strokeRect(x + 0.5, y + 0.5, LABEL_ICON_SIZE - 1, LABEL_ICON_SIZE - 1);
  }

  private measureNameWidth(context: CanvasRenderingContext2D, text: string): number {
    context.font = LABEL_TEXT_FONT;
    return context.measureText(text).width;
  }

  // Canvas pixel dimensions for a label.
  private labelDimensions(slot: LabelSlot, content: LabelContent): { width: number; height: number } {
    if (content.kind === 'distant') return { width: LABEL_DISTANT_SIZE, height: LABEL_DISTANT_SIZE };
    const textWidth = this.measureNameWidth(slot.context, content.text);
    const minWidth = this.measureNameWidth(slot.context, LABEL_NAME_MIN_MEASURE);
    const width = labelCanvasWidth({ swatch: !!content.swatch, rows: content.rows }, textWidth, minWidth);
    return { width, height: content.kind === 'full' ? LABEL_BASE_H + content.rows.length * LABEL_ROW_H : LABEL_BASE_H };
  }

  // World-unit scale for a constant screen-pixel label.
  private labelWorldScale(content: LabelContent, depth: number, canvas: { width: number; height: number }): { x: number; y: number } {
    const worldPerPx = worldPerPixel(this.camera, depth, this.canvas.clientHeight);
    const screenWidth = content.kind === 'distant' ? LABEL_DISTANT_SIZE : canvas.width * LABEL_SCREEN_RATIO;
    return { x: screenWidth * worldPerPx, y: canvas.height / canvas.width * screenWidth * worldPerPx };
  }

  // Allocate a fresh label sprite.
  private createLabelSlot(): LabelSlot {
    const canvas = document.createElement('canvas');
    canvas.width = LABEL_BASE_WIDTH;
    canvas.height = LABEL_BASE_H;
    const context = get2d(canvas);
    const texture = this.createTexture(canvas);
    const sprite = new THREE.Sprite(new THREE.SpriteMaterial({ map: texture, depthTest: false, toneMapped: false }));
    sprite.renderOrder = 10;
    this.labelGeometry ??= sprite.geometry.clone();
    sprite.geometry = this.labelGeometry;
    const slot: LabelSlot = { sprite, context, texture, canvas, signature: '', dirty: false, entity: null };
    this.labelSlots.push(slot);
    this.scene.add(sprite);
    return slot;
  }

  // Release one slot that the pool dropped after a peak.
  private destroyLabelSlot(slot: LabelSlot): void {
    this.dropIconWaiters(slot);
    this.scene.remove(slot.sprite);
    slot.sprite.material.dispose();
    slot.texture.dispose();
    const index = this.labelSlots.indexOf(slot);
    if (index >= 0) this.labelSlots.splice(index, 1);
  }

  // Repaint visible labels; unchanged signatures skip paint.
  draw(settings: LabelSettings): void {
    this.settings = settings;
    const camera = this.camera;
    camera.updateMatrixWorld();
    const annotations = settings.annotations;
    // Gate before the cap: only labels that actually draw count toward overflow.
    const keep = (row: EntityVisual, distance: number): boolean => {
      if (!labelShown(row, annotations) || this.hidden(row)) return false;
      if (row.category === 'player') {
        if (!this.settings.playerLabelsVisible) return false;
        if (playerLabelMode(distance, this.settings.playerFullLabelDistance, this.settings.playerLabelDistance) === 'none') return false;
      }
      return true;
    };
    const { labels, overflow } = visibleLabels(this.entities(annotations), camera, keep);
    this.overflow = overflow;
    this.activeLabels.clear();
    for (const { row } of labels) this.activeLabels.add(row.entity);
    for (const slot of this.labelSlotPool.beginFrame(this.activeLabels)) slot.sprite.visible = false;
    for (const key of this.contentCache.keys()) if (!this.activeLabels.has(key)) this.contentCache.delete(key);

    for (const { row, distance } of labels) {
      const firstSeen = !this.labelSlotPool.owns(row.entity);
      const slot = this.labelSlotPool.get(row.entity);
      // Fresh slots drop stale icon waiters and force a repaint for the new owner.
      if (firstSeen) {
        this.dropIconWaiters(slot);
        slot.signature = '';
      }
      const memory = this.contentFor(row, distance, annotations);
      const content = memory.content;
      if (!content) {
        slot.sprite.visible = false;
        continue;
      }
      slot.entity = row.category === 'player' ? row.entity : null;
      if (slot.signature !== memory.signature || slot.dirty) {
        this.paintLabel(slot, content);
        slot.signature = memory.signature;
        slot.dirty = false;
      }
      const position = row.position;
      if (!position) continue;
      _labelPoint.set(position[0], position[1] + labelHeight(row.category), position[2]);
      slot.sprite.visible = true;
      slot.sprite.position.copy(_labelPoint);
      const scale = this.labelWorldScale(content, labelDepth(camera, _labelPoint), slot.canvas);
      slot.sprite.scale.set(scale.x, scale.y, 1);
    }
  }

  // Release every label sprite, texture, and icon waiter.
  remove(): void {
    for (const slot of this.labelSlots) {
      this.scene.remove(slot.sprite);
      slot.sprite.material.dispose();
      slot.texture.dispose();
    }
    this.iconCache.clear();
    this.iconWaiters.clear();
    this.contentCache.clear();
    this.labelGeometry?.dispose();
    this.labelGeometry = undefined;
    this.labelSlots.length = 0;
    this.overflow = false;
    this.labelSlotPool.clear();
    this.activeLabels.clear();
  }
}
