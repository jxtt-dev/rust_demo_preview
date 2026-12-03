import type { Transform } from './types.ts';

/** Interpolation look-ahead window (ms) for pose endpoints. */
export const POSE_LOOKAHEAD_MS = 250;

/** True when two transforms can interpolate across a gap of `gap` ms. */
export function compatible(from: Transform, to: Transform, gap: number): boolean {
  return gap > 0 && gap <= POSE_LOOKAHEAD_MS && !to.discontinuity && from.space !== 'unverified' && from.segment === to.segment && from.space === to.space && from.positionSource === to.positionSource && from.rotationSource === to.rotationSource;
}
