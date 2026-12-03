import { labelIconRow, labelText, playerLabelMode, truncatePlayerName } from './labels.ts';
import type { LabelIcon, LabelSettings, PlayerLabelMode } from './labels.ts';
import type { EntityVisual } from './entityVisual.ts';
import type { RenderCategory } from '../viewTypes.ts';
import { clanColorCss } from '../utils.ts';
import type { EntityState } from '../replay/types.ts';

/** Annotation labels longer than this (in code points) are cut with an ellipsis. */
const LABEL_ANNOTATION_MAX = 80;

export interface LabelContent {
  kind: 'annot' | 'full' | 'distant';
  text: string;
  swatch: string | null;
  rows: LabelIcon[][];
  selected: boolean;
}

/** The inputs that decide a label's content, kept to detect a change cheaply. */
export interface LabelContentInputs {
  name: string;
  clanId: string | null;
  selected: boolean;
  proxy: boolean;
  referenceProxy: boolean;
  rawModel: string | null;
  placement: EntityVisual['placement'];
  category: RenderCategory;
  row: EntityState | undefined;
  gear: boolean;
  belt: boolean;
  annotations: boolean;
  /** Distance band; a player label changes kind across a band boundary. */
  mode: PlayerLabelMode | null;
  full: number;
  label: number;
}

export interface ContentMemory {
  inputs: LabelContentInputs;
  next: LabelContentInputs;
  content: LabelContent | null;
  signature: string;
}

/** Cut a label to the annotation limit without splitting a surrogate pair. */
function cutAnnotation(text: string): string {
  const points = Array.from(text);
  return points.length > LABEL_ANNOTATION_MAX ? `${points.slice(0, LABEL_ANNOTATION_MAX - 1).join('')}…` : text;
}

/** True when a cached label may keep its content for the new inputs. */
export function sameLabelInputs(a: LabelContentInputs, b: LabelContentInputs): boolean {
  return a.name === b.name && a.clanId === b.clanId && a.selected === b.selected && a.proxy === b.proxy &&
    a.referenceProxy === b.referenceProxy && a.rawModel === b.rawModel && a.placement === b.placement &&
    a.category === b.category && a.row === b.row && a.gear === b.gear && a.belt === b.belt &&
    a.annotations === b.annotations && a.mode === b.mode && a.full === b.full && a.label === b.label;
}

/** Cache inputs for one label at a camera distance. */
export function labelContentInputs(row: EntityVisual, distance: number, annotations: boolean, state: EntityState | undefined, settings: LabelSettings): LabelContentInputs {
  return fillLabelInputs({} as LabelContentInputs, row, distance, annotations, state, settings);
}

/** Write the current label inputs into a reusable object. */
export function fillLabelInputs(inputs: LabelContentInputs, row: EntityVisual, distance: number, annotations: boolean, state: EntityState | undefined, settings: LabelSettings): LabelContentInputs {
  inputs.name = row.name;
  inputs.clanId = row.clanId;
  inputs.selected = row.selected;
  inputs.proxy = row.proxy;
  inputs.referenceProxy = row.referenceProxy;
  inputs.rawModel = row.rawModel;
  inputs.placement = row.placement;
  inputs.category = row.category;
  inputs.row = state;
  inputs.gear = settings.playerGearVisible;
  inputs.belt = settings.playerBeltVisible;
  inputs.annotations = annotations;
  inputs.mode = labelMode(row, distance, settings);
  inputs.full = settings.playerFullLabelDistance;
  inputs.label = settings.playerLabelDistance;
  return inputs;
}

/** Distance band of a row, or null when the row is not a player. */
function labelMode(row: EntityVisual, distance: number, settings: LabelSettings): PlayerLabelMode | null {
  return row.category === 'player' ? playerLabelMode(distance, settings.playerFullLabelDistance, settings.playerLabelDistance) : null;
}

/** Assemble one label's drawable content. */
export function buildContent(row: EntityVisual, mode: PlayerLabelMode | null, annotations: boolean, state: EntityState | undefined, settings: LabelSettings): LabelContent | null {
  if (row.category !== 'player') {
    return { kind: 'annot', text: cutAnnotation(labelText(row, annotations)), swatch: null, rows: [], selected: row.selected };
  }
  if (mode === 'none') return null;
  const swatch = clanColorCss(row.clanId);
  if (mode === 'distant') return { kind: 'distant', text: '', swatch, rows: [], selected: row.selected };
  const inventory = state?.components.inventory;
  const heldUid = state?.components.heldItem?.itemUid ?? state?.components.heldEntity?.itemUid ?? null;
  const rows: LabelIcon[][] = [];
  // Gear above belt; belt keeps all 6 squares.
  if (settings.playerGearVisible) {
    const gear = labelIconRow(inventory?.wear ?? null, 8, null);
    if (gear.length) rows.push(gear);
  }
  if (settings.playerBeltVisible) {
    rows.push(labelIconRow(inventory?.belt ?? null, 6, heldUid, true));
  }
  return { kind: 'full', text: truncatePlayerName(row.name), swatch, rows, selected: row.selected };
}

/** Label content for a row at a camera distance. The same distance band keys the
 * renderer's content cache. */
export function labelContentAt(row: EntityVisual, distance: number, annotations: boolean, state: EntityState | undefined, settings: LabelSettings): LabelContent | null {
  return buildContent(row, labelMode(row, distance, settings), annotations, state, settings);
}

/** Repaint key covering the drawn content. */
export function labelSignature(content: LabelContent): string {
  let key = `${content.kind}|${content.selected ? 1 : 0}|${content.text}|${content.swatch ?? ''}`;
  for (const row of content.rows) {
    key += '|';
    for (const icon of row) key += `${icon.shortname ?? ''}:${icon.displayName ?? ''}:${icon.held ? 1 : 0},`;
  }
  return key;
}
