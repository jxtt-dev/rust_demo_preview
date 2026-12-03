import * as THREE from 'three';
import { compatible } from '../replay/pose.ts';
import type { PoseEndpoint, Snapshot } from '../replay/types.ts';
import type { EntityState, Vec3 } from '../replay/types.ts';
import { isKnownVec3 } from '../utils.ts';
// Poses: native YXZ-degrees quaternions folded up the parent chain.

const BASIS = new THREE.Matrix4().makeScale(-1, 1, 1);
export const UNIT = new THREE.Vector3(1, 1, 1);

/** Deepest parent chain the resolver follows. A deeper chain is treated as a
 * cycle and its placement is withheld. */
const MAX_PARENT_DEPTH = 64;

export function nativeQuaternion(rotation: Vec3): THREE.Quaternion {
  return new THREE.Quaternion().setFromEuler(new THREE.Euler(THREE.MathUtils.degToRad(rotation[0]), THREE.MathUtils.degToRad(rotation[1]), THREE.MathUtils.degToRad(rotation[2]), 'YXZ'));
}

/** One global X reflection: renderer X is negated native X, Y and Z are unchanged.
 * The conjugation keeps rotations and the handedness correct. */
export function rendererMatrix(native: THREE.Matrix4): THREE.Matrix4 {
  return new THREE.Matrix4().multiplyMatrices(BASIS, native).multiply(BASIS);
}

export interface Pose {
  matrix: THREE.Matrix4;
  rotationKnown: boolean;
  spaceUnverified: boolean;
  composed: boolean;
}

export interface PoseResolver<TPose> {
  rows: Map<string, EntityState>;
  endpoints: Map<string, PoseEndpoint>;
  tMs: number;
  result: Map<string, TPose>;
  failed: Set<string>;
  visiting: Set<string>;
  warn: (code: string, entity: string, message: string) => void;
}

export function resolvePoseOf(key: string, depth: number, ctx: PoseResolver<Pose>): Pose | undefined {
  const cached = ctx.result.get(key);
  if (cached) return cached;
  if (ctx.failed.has(key)) return undefined;
  const row = ctx.rows.get(key);
  if (!row) return undefined;
  const transform = row.components.transform;
  const fail = (message: string): undefined => { ctx.failed.add(key); ctx.warn('placement', key, message); return undefined; };
  if (depth > MAX_PARENT_DEPTH || ctx.visiting.has(key)) return fail('Parent cycle or depth limit; placement withheld.');
  const parent = row.components.parent;
  const parented = !!parent?.entity && ctx.rows.has(parent.entity);
  // Any null component makes the recorded vector unknown for placement.
  const rawPosition = transform?.position;
  const position = isKnownVec3(rawPosition) ? rawPosition : null;
  const rawRotation = transform?.rotation;
  const rotation = isKnownVec3(rawRotation) ? rawRotation : null;
  // A lock draws on a host socket. The scene resolves that host pose explicitly
  // (entityVisual.ts bodyMatrix) and ignores this pose for placement; this pose
  // only supplies the rotation/space flags and keeps a lock with no own
  // transform from failing.
  const socketed = !!row.components.lock && parented;
  if (!position && !socketed) return fail(row.components.lock ? 'Lock has no verified transform/socket; placement withheld.' : 'Position is unknown; placement withheld.');
  if (transform?.space === 'parent-local' && !parented) return fail('Parent lifetime is unavailable; local placement withheld.');
  const space = transform?.space;
  const composed = !position || space === 'parent-local' || (space === 'unverified' && parented);
  const matrix = new THREE.Matrix4();
  let rotationKnown = true;
  if (position) {
    let point = new THREE.Vector3(...position);
    let quaternion = rotation ? nativeQuaternion(rotation) : new THREE.Quaternion();
    let endpointRotation = false;
    const endpoint = ctx.endpoints.get(key);
    if (endpoint && compatible(endpoint.from, endpoint.to, endpoint.toMs - endpoint.fromMs) &&
        ctx.tMs >= endpoint.fromMs && ctx.tMs <= endpoint.toMs && isKnownVec3(endpoint.from.position) && isKnownVec3(endpoint.to.position)) {
      const alpha = (ctx.tMs - endpoint.fromMs) / (endpoint.toMs - endpoint.fromMs);
      point = new THREE.Vector3(...endpoint.from.position).lerp(new THREE.Vector3(...endpoint.to.position), alpha);
      // Interpolated endpoint rotations are recorded, so they are known.
      if (isKnownVec3(endpoint.from.rotation) && isKnownVec3(endpoint.to.rotation)) {
        quaternion = nativeQuaternion(endpoint.from.rotation).slerp(nativeQuaternion(endpoint.to.rotation), alpha);
        endpointRotation = true;
      }
    }
    matrix.compose(point, quaternion, UNIT);
    rotationKnown = endpointRotation || rotation !== null;
  }
  // A lock reads its host socket, so resolve the host pose even when the lock
  // keeps its own transform. An incremental pass may visit the lock first.
  if (socketed && !composed) {
    ctx.visiting.add(key);
    const hostPose = resolvePoseOf(parent!.entity!, depth + 1, ctx);
    ctx.visiting.delete(key);
    if (!hostPose) return fail('Lock host lifetime is unavailable; placement withheld.');
  }
  if (composed) {
    const parentKey = parent?.entity;
    if (!parentKey) return fail('Parent lifetime is unavailable; local placement withheld.');
    ctx.visiting.add(key);
    const parentPose = resolvePoseOf(parentKey, depth + 1, ctx);
    ctx.visiting.delete(key);
    if (!parentPose) return fail('Parent lifetime is unavailable; local placement withheld.');
    matrix.premultiply(parentPose.matrix);
    rotationKnown &&= parentPose.rotationKnown;
  }
  const pose: Pose = { matrix, rotationKnown, spaceUnverified: !composed && transform?.space === 'unverified', composed };
  ctx.result.set(key, pose);
  return pose;
}

export function resolvePoses(snapshot: Snapshot, warn: (code: string, entity: string, message: string) => void): Map<string, Pose> {
  const ctx: PoseResolver<Pose> = {
    rows: new Map(snapshot.entities.map(row => [row.entity, row])),
    endpoints: new Map(snapshot.endpoints.map(value => [value.entity, value])),
    tMs: snapshot.tMs,
    result: new Map(), failed: new Set(), visiting: new Set(), warn,
  };
  for (const row of snapshot.entities) resolvePoseOf(row.entity, 0, ctx);
  return ctx.result;
}

// Lock socket rule: a lock sits on the thin vertical face of its host, at the
// vertical middle of the host model bounds. The thinner horizontal extent (Z
// against X) selects the face, so a thin wall receives the lock on its Z face.
export function lockSocketPose(hostPose: THREE.Matrix4, bounds?: { min: Vec3; max: Vec3 }): THREE.Matrix4 {
  const euler = new THREE.Euler().setFromQuaternion(new THREE.Quaternion().setFromRotationMatrix(hostPose), 'YXZ');
  let dx = 0, dy = 0, dz = 0, dyaw = 0;
  if (bounds) {
    dy = (bounds.min[1] + bounds.max[1]) / 2;
    if (bounds.max[2] - bounds.min[2] < bounds.max[0] - bounds.min[0]) {
      dyaw = -Math.PI / 2;
      dz = (bounds.min[2] + bounds.max[2]) / 2;
    } else dx = (bounds.min[0] + bounds.max[0]) / 2;
  }
  const yaw = euler.y, cy = Math.cos(yaw), sy = Math.sin(yaw);
  const point = new THREE.Vector3().setFromMatrixPosition(hostPose);
  return new THREE.Matrix4().compose(
    new THREE.Vector3(point.x + dx * cy + dz * sy, point.y + dy, point.z - dx * sy + dz * cy),
    new THREE.Quaternion().setFromEuler(new THREE.Euler(euler.x, yaw + dyaw, euler.z, 'YXZ')), UNIT);
}
