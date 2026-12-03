import * as THREE from 'three';
import type { Vec3 } from '../replay/types.ts';
import type { Pose } from './poses.ts';
import type { ConnectionVisual } from './connections.ts';

const CONNECTION_COLOR = 0x89bacf;
const VIEW_LINE_COLOR = 0x7fd4ff;
/** Smallest position buffer, in components (16 segments). */
const MIN_CAPACITY = 48;
/** Components per endpoint position. */
const POSITION_STRIDE = 3;

// A dynamic line-segment object with its own geometry. IO connection lines and
// view-direction lines are two separate instances of this class.
class LineSegmentsBuffer {
  private geometry = new THREE.BufferGeometry();
  private readonly material = new THREE.LineBasicMaterial({ color: 0xffffff });
  private readonly line: THREE.LineSegments;
  private values = new Float32Array(0);
  private capacity = 0;
  private enabled = true;
  private haveData = false;

  constructor(parent: THREE.Group, color: number, enabled = true) {
    this.material.color.setHex(color);
    this.line = new THREE.LineSegments(this.geometry, this.material);
    this.enabled = enabled;
    this.line.visible = false;
    parent.add(this.line);
  }

  setEnabled(enabled: boolean): void {
    this.enabled = enabled;
    this.line.visible = enabled && this.haveData;
  }

  setOverlay(overlay: boolean): void {
    this.material.depthTest = !overlay;
    this.material.depthWrite = !overlay;
    this.line.renderOrder = overlay ? 6 : 0;
  }

  /** Reusable array for `count` position components. Grows the GPU buffer first. */
  protected staging(count: number): Float32Array {
    if (count > this.capacity) {
      this.capacity = Math.max(count, this.capacity * 2, MIN_CAPACITY);
      this.geometry.dispose();
      this.geometry = new THREE.BufferGeometry();
      this.line.geometry = this.geometry;
      this.values = new Float32Array(this.capacity);
      this.geometry.setAttribute('position', new THREE.BufferAttribute(this.values, POSITION_STRIDE).setUsage(THREE.DynamicDrawUsage));
    }
    return this.values;
  }

  /** Upload the first `count` staged components. */
  protected commit(count: number): void {
    this.haveData = count > 0;
    this.line.visible = this.enabled && this.haveData;
    this.geometry.setDrawRange(0, count / POSITION_STRIDE);
    const position = this.geometry.getAttribute('position');
    if (position) position.needsUpdate = true;
    const bounds = new THREE.Box3().setFromArray(this.values.subarray(0, count));
    this.geometry.boundingBox = bounds;
    this.geometry.boundingSphere = bounds.getBoundingSphere(new THREE.Sphere());
  }

  dispose(parent: THREE.Group): void {
    parent.remove(this.line);
    this.geometry.dispose();
    this.material.dispose();
  }
}

/** Write one native-space pose position into the staging array as renderer space. */
function writePose(values: Float32Array, offset: number, pose: Pose): number {
  const elements = pose.matrix.elements;
  values[offset] = -elements[12];
  values[offset + 1] = elements[13];
  values[offset + 2] = elements[14];
  return offset + POSITION_STRIDE;
}

/** Write one renderer-space matrix position into the staging array. */
function writeMatrix(values: Float32Array, offset: number, matrix: THREE.Matrix4): number {
  const elements = matrix.elements;
  values[offset] = elements[12];
  values[offset + 1] = elements[13];
  values[offset + 2] = elements[14];
  return offset + POSITION_STRIDE;
}

export class ConnectionLines extends LineSegmentsBuffer {
  constructor(parent: THREE.Group) { super(parent, CONNECTION_COLOR); }

  /** Draw links from the rendered body matrix, or from the resolved pose when a
   * row has no visual (for example an excluded prefab). */
  set(
    connections: readonly ConnectionVisual[],
    matrices: ReadonlyMap<string, THREE.Matrix4>,
    poses: ReadonlyMap<string, Pose>,
    hasVisual: (key: string) => boolean,
  ): void {
    const available = (key: string): boolean => matrices.has(key) || (!hasVisual(key) && poses.has(key));
    let count = 0;
    for (const link of connections) if (available(link.source) && available(link.target)) count += POSITION_STRIDE * 2;
    const values = this.staging(count);
    let offset = 0;
    for (const link of connections) {
      const fromMatrix = matrices.get(link.source);
      const toMatrix = matrices.get(link.target);
      const fromPose = hasVisual(link.source) ? undefined : poses.get(link.source);
      const toPose = hasVisual(link.target) ? undefined : poses.get(link.target);
      if (!fromMatrix && !fromPose) continue;
      if (!toMatrix && !toPose) continue;
      offset = fromMatrix ? writeMatrix(values, offset, fromMatrix) : writePose(values, offset, fromPose!);
      offset = toMatrix ? writeMatrix(values, offset, toMatrix) : writePose(values, offset, toPose!);
    }
    this.commit(count);
  }
}

export class ViewLineBuffer extends LineSegmentsBuffer {
  constructor(parent: THREE.Group, enabled = true) { super(parent, VIEW_LINE_COLOR, enabled); }

  set(segments: ReadonlyMap<string, { from: Vec3; to: Vec3 }>): void {
    const values = this.staging(segments.size * POSITION_STRIDE * 2);
    let offset = 0;
    for (const segment of segments.values()) {
      values[offset] = segment.from[0];
      values[offset + 1] = segment.from[1];
      values[offset + 2] = segment.from[2];
      values[offset + 3] = segment.to[0];
      values[offset + 4] = segment.to[1];
      values[offset + 5] = segment.to[2];
      offset += POSITION_STRIDE * 2;
    }
    this.commit(offset);
  }
}
