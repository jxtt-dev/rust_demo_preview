import type { PoseEndpoint, Transform, Vec3 } from './types.ts';
import { isKnownVec3 } from '../utils.ts';

/** Longest pause (ms) between two samples that one movement can cross. A server
 * that lags leaves pauses of up to 0.8 s in the middle of a run. */
export const POSE_LOOKAHEAD_MS = 1000;
/** Samples further apart than this (ms) do not shape each other's speed. */
export const POSE_NEIGHBOUR_MS = 500;
/** Samples of a moving entity normally come closer together than this (ms). */
const STEADY_GAP_MS = 250;
/** An entity that stood still sends nothing, so its next sample is a start and
 * not a slow drift. The start is shown in the last moments before the sample. */
const START_MIN_MS = 100;
/** Running speed of a player in metres per millisecond. */
const RUN_SPEED = 0.0055;
/** A longer and faster step than these is a jump (respawn, teleport). */
const JUMP_METRES = 2, JUMP_SPEED = 0.2, START_JUMP_SPEED = 0.03;

/** One recorded position with its time. */
export interface PoseSample { tMs: number; transform: Transform }

/** The first position packet after a spawn. The converter marks it as a new
 * segment, because it comes from another packet type, but nothing jumped. */
function firstUpdate(from: Transform, to: Transform): boolean {
  return from.positionSource === 'base-entity' && to.positionSource === 'entity-position' && to.segment === from.segment + 1;
}

/** True when two transforms belong to one movement across a gap of `gap` ms.
 * Both use the same coordinate space, so the space itself may be unverified. */
export function compatible(from: Transform, to: Transform, gap: number): boolean {
  if (gap <= 0 || gap > POSE_LOOKAHEAD_MS || from.space !== to.space) return false;
  return firstUpdate(from, to) || (!to.discontinuity && from.segment === to.segment && from.positionSource === to.positionSource && from.rotationSource === to.rotationSource);
}

const distance = (a: Vec3, b: Vec3): number => Math.hypot(b[0] - a[0], b[1] - a[1], b[2] - a[2]);
const sameVector = (a: Transform['rotation'], b: Transform['rotation']): boolean => a === b || (!!a && !!b && a[0] === b[0] && a[1] === b[1] && a[2] === b[2]);

/** The position of `other`, when it is close enough in time to shape the speed at `at`. */
function neighbour(other: PoseSample | undefined, at: PoseSample): Vec3 | null {
  if (!other || !isKnownVec3(other.transform.position)) return null;
  const [first, second] = other.tMs < at.tMs ? [other, at] : [at, other];
  const gap = second.tMs - first.tMs;
  if (gap > POSE_NEIGHBOUR_MS || !compatible(first.transform, second.transform, gap)) return null;
  const step = distance(other.transform.position, at.transform.position as Vec3);
  return step > JUMP_METRES && step / gap > JUMP_SPEED ? null : other.transform.position;
}

/** Speed at a sample between two steps, one axis at a time. The curve then never
 * leaves the range between two recorded positions (monotone cubic). */
function speedBetween(before: number, after: number, beforeMs: number, afterMs: number): number {
  if (before * after <= 0) return 0;
  const a = 2 * afterMs + beforeMs, b = afterMs + 2 * beforeMs;
  return (a + b) / (a / before + b / after);
}

/** The movement from the current sample to the next one, or null for a jump and
 * for a change that does not move the entity. `before` and `after` are the samples
 * around the two; they only shape the speed at the recorded positions. */
export function poseEndpoint(entity: string, from: Transform, fromMs: number | undefined, to: PoseSample, before?: PoseSample, after?: PoseSample): PoseEndpoint | null {
  const a = from.position, b = to.transform.position;
  // A position without a time can be in the space of an earlier parent.
  if (fromMs === undefined || !isKnownVec3(a) || !isKnownVec3(b)) return null;
  const known = to.tMs - fromMs <= POSE_LOOKAHEAD_MS;
  const gap = known ? to.tMs - fromMs : POSE_LOOKAHEAD_MS;
  if (!compatible(from, to.transform, gap)) return null;
  const step = distance(a, b);
  if (step === 0 && sameVector(from.rotation, to.transform.rotation)) return null;
  const current: PoseSample | null = known ? { tMs: fromMs, transform: from } : null;
  const previous = current && neighbour(before, current);
  let steady = known && gap <= STEADY_GAP_MS;
  // A pause in the middle of a run keeps the speed of the run.
  if (!steady && previous && current) steady = step / gap >= distance(previous, a) / (current.tMs - before!.tMs) / 2 && step > 0;
  const duration = steady ? gap : Math.min(gap, STEADY_GAP_MS, Math.max(START_MIN_MS, step / RUN_SPEED));
  if (step > JUMP_METRES && step / duration > (steady ? JUMP_SPEED : START_JUMP_SPEED)) return null;
  const next = neighbour(after, to);
  const fromVelocity: Vec3 = [0, 0, 0], toVelocity: Vec3 = [0, 0, 0];
  for (let axis = 0; axis < 3; axis++) {
    const speed = (b[axis] - a[axis]) / duration;
    if (steady) fromVelocity[axis] = previous ? speedBetween((a[axis] - previous[axis]) / (fromMs - before!.tMs), speed, fromMs - before!.tMs, duration) : speed;
    if (next) toVelocity[axis] = speedBetween(speed, (next[axis] - b[axis]) / (after!.tMs - to.tMs), duration, after!.tMs - to.tMs);
  }
  return { entity, fromMs: to.tMs - duration, toMs: to.tMs, from, to: to.transform, fromVelocity, toVelocity };
}

/** Position of a movement at `tMs`. It meets both recorded positions exactly. */
export function endpointPosition(endpoint: PoseEndpoint, tMs: number): Vec3 {
  const { fromVelocity, toVelocity } = endpoint, a = endpoint.from.position as Vec3, b = endpoint.to.position as Vec3;
  const duration = endpoint.toMs - endpoint.fromMs, u = Math.max(0, Math.min(1, (tMs - endpoint.fromMs) / duration));
  if (!fromVelocity || !toVelocity) return [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u];
  const u2 = u * u, u3 = u2 * u, end = 3 * u2 - 2 * u3, leave = (u3 - 2 * u2 + u) * duration, arrive = (u3 - u2) * duration;
  const at = (axis: number): number => a[axis] + (b[axis] - a[axis]) * end + fromVelocity[axis] * leave + toVelocity[axis] * arrive;
  return [at(0), at(1), at(2)];
}
