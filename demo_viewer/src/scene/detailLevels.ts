import type { ModelLevel } from './modelParts.ts';

/** Most detail levels a model can have. */
export const MAX_LEVELS = 8;
/** An instance takes a coarser level only when it is this much below the limit, so
 * a small camera movement does not swap levels back and forth. */
const HYSTERESIS = 0.85;
/** Triangles a further draw call must save. Smaller groups draw at a finer level. */
const MIN_SAVED_TRIANGLES = 20_000;

/** A model whose reduced meshes look different from the full one, although their
 * reported deviation is small. The factor makes the deviation stricter; Infinity
 * keeps the model at full detail. */
export interface LevelRule {
  /** Part of the model path, in lower case. */
  readonly path: string;
  readonly factor: number;
}
export const LEVEL_RULES: readonly LevelRule[] = [
  // The bushes of the reduced meshes have another shade of green.
  { path: 'junkpile', factor: Infinity },
  // The reduced meshes lose the corrugated ceiling.
  { path: 'triangle.container', factor: 5 },
];

/** The levels a model may use after its rule. */
export function trustedLevels(model: { readonly url: string; readonly local?: string }, levels: readonly ModelLevel[], rules = LEVEL_RULES): readonly ModelLevel[] {
  if (levels.length < 2) return levels;
  const path = (model.local ?? model.url).toLowerCase();
  const factor = rules.find(rule => path.includes(rule.path))?.factor ?? 1;
  if (factor === Infinity) return levels.slice(0, 1);
  return factor === 1 ? levels : levels.map(level => ({ ...level, error: level.error * factor }));
}

/** Distances from which the levels of one model may draw. The deviation of a level
 * then covers at most `limit` pixels. A scale moves the deviation and the bounding
 * sphere alike, so the limits are ratios to the sphere radius and hold for every
 * instance. They are squared, which saves a root per instance. */
export class LevelRange {
  /** An instance changes to level k from this ratio on. */
  private readonly enter = new Float64Array(MAX_LEVELS + 1);
  /** An instance keeps level k down to this ratio. */
  private readonly leave = new Float64Array(MAX_LEVELS + 1);
  /** Levels that may draw. */
  count = 1;

  /** `pixels` is the size of one metre at a distance of one metre, in pixels.
   * `radius` is the bounding sphere of the model at scale one. */
  update(levels: readonly ModelLevel[], pixels: number, limit: number, radius: number): void {
    this.count = limit > 0 && pixels > 0 && radius > 0 ? Math.min(levels.length, MAX_LEVELS) : 1;
    for (let k = 1; k < this.count; k++) {
      // Measured from the near side of the sphere, one radius before its centre.
      const distance = levels[k].error * pixels / limit / radius;
      this.leave[k] = (1 + distance) ** 2;
      this.enter[k] = (1 + distance / HYSTERESIS) ** 2;
    }
    this.enter[this.count] = Infinity;
  }

  /** The level of an instance that drew at level `current`. `depth` is the squared
   * distance to the centre of its bounding sphere, `size` its squared radius. */
  pick(current: number, depth: number, size: number): number {
    let level = current < this.count ? current : this.count - 1;
    while (level > 0 && depth < this.leave[level] * size) level--;
    while (depth >= this.enter[level + 1] * size) level++;
    return level;
  }
}

/** Decide which level draws each selected level: a group that saves few triangles
 * joins the next finer group instead of costing its own draw calls. Changes
 * `counts` to the drawn counts and fills `drawn`. */
export function joinSmallLevels(counts: Int32Array, drawn: Uint8Array, levels: readonly ModelLevel[], used: number, parts: number): void {
  for (let k = used - 1; k >= 0; k--) {
    drawn[k] = k;
    if (counts[k] === 0) continue;
    let finer = k - 1;
    while (finer >= 0 && counts[finer] === 0) finer--;
    if (finer < 0 || (levels[finer].triangles - levels[k].triangles) * counts[k] >= MIN_SAVED_TRIANGLES * parts) continue;
    drawn[k] = finer;
    counts[finer] += counts[k];
    counts[k] = 0;
  }
  // A finer group may itself have joined another one.
  for (let k = 1; k < used; k++) drawn[k] = drawn[drawn[k]];
}
