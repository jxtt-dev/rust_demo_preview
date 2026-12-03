import * as THREE from 'three';

const WHITE = new THREE.Color(0xffffff);
/** Smallest instance capacity. */
const MIN_CAPACITY = 8;
/** Capacity that may shrink again after a spike. */
const SHRINK_CAPACITY = 64;

const _tmpM = new THREE.Matrix4();
const _tmpC = new THREE.Color();

interface WritableNumbers { length: number; [index: number]: number }

function writable(value: unknown): WritableNumbers | undefined {
  return ArrayBuffer.isView(value) ? value as unknown as WritableNumbers : undefined;
}

/** Negate one component axis of every vertex of the listed attributes.
 * A reflection flips handedness, so a VEC4 tangent also flips its w sign. */
function negateAxis(geometry: THREE.BufferGeometry, axis: 0 | 2): void {
  for (const name of ['position', 'normal', 'tangent']) {
    const attribute = geometry.getAttribute(name);
    if (!attribute || attribute.itemSize < 3) continue;
    const flipTangentW = name === 'tangent' && attribute.itemSize === 4;
    if (attribute instanceof THREE.InterleavedBufferAttribute) {
      const data = attribute.data;
      const array = writable(data.array);
      if (!array) continue;
      for (let vertex = 0; vertex < data.count; vertex++) {
        const base = vertex * data.stride + attribute.offset;
        array[base + axis] = -array[base + axis];
        if (flipTangentW) array[base + 3] = -array[base + 3];
      }
    } else {
      const array = writable(attribute.array);
      if (!array) continue;
      for (let i = axis; i < array.length; i += attribute.itemSize) array[i] = -array[i];
      if (flipTangentW) for (let i = 3; i < array.length; i += attribute.itemSize) array[i] = -array[i];
    }
    attribute.needsUpdate = true;
  }
}

/** Swap two vertices of every attribute, interleaved or not. */
function swapVertices(geometry: THREE.BufferGeometry, first: number, second: number): void {
  for (const attribute of Object.values(geometry.attributes)) {
    const size = attribute.itemSize;
    for (let k = 0; k < size; k++) {
      let array: WritableNumbers | undefined;
      let a: number;
      let b: number;
      if (attribute instanceof THREE.InterleavedBufferAttribute) {
        array = writable(attribute.data.array);
        a = first * attribute.data.stride + attribute.offset + k;
        b = second * attribute.data.stride + attribute.offset + k;
      } else {
        array = writable(attribute.array);
        a = first * size + k;
        b = second * size + k;
      }
      if (!array) break;
      const swap = array[a];
      array[a] = array[b];
      array[b] = swap;
    }
  }
}

// Bake wall/ramp correction into a cloned geometry (mesh-local axis negate + winding reverse).
// Morph attributes are not edited: an instanced draw uses the static bind pose,
// so morph target deltas never move these vertices.
function mirrorGeometry(geometry: THREE.BufferGeometry, axis: 0 | 2): THREE.BufferGeometry {
  const copy = geometry.clone();
  negateAxis(copy, axis);
  const index = copy.getIndex();
  if (index) {
    const array = writable(index.array);
    if (array) {
      for (let i = 0; i + 2 < array.length; i += 3) {
        const swap = array[i + 1];
        array[i + 1] = array[i + 2];
        array[i + 2] = swap;
      }
      index.needsUpdate = true;
    }
    return copy;
  }
  const vertices = Object.values(copy.attributes)[0]?.count ?? 0;
  for (let i = 0; i + 2 < vertices; i += 3) swapVertices(copy, i + 1, i + 2);
  for (const attribute of Object.values(copy.attributes)) attribute.needsUpdate = true;
  return copy;
}

// Global X reflection + mesh-local mirror fold keep the world right-handed.
const MIRROR_X = new THREE.Matrix4().makeScale(-1, 1, 1);

// Dense local slots; removal swaps the last slot. Bounds update on matrix/count change.
export class InstanceBatch {
  private readonly keyList: string[] = [];
  private readonly slotMap = new Map<string, number>();
  private readonly meshList: THREE.InstancedMesh[] = [];
  private readonly parts: { geometry: THREE.BufferGeometry; material: THREE.Material | THREE.Material[]; base: THREE.Matrix4; color: THREE.Color }[] = [];
  private readonly matrices: THREE.Matrix4[] = [];
  private readonly colors: THREE.Color[] = [];
  private readonly owned: THREE.BufferGeometry[] = [];
  private capacity = 0;
  private renderOrder = 0;
  private disposed = false;
  // Per-slot dirty sets bound GPU uploads; whole-array flags cover rebuilds.
  private matrixAllDirty = false;
  private colorAllDirty = false;
  private readonly matrixDirty = new Set<number>();
  private readonly colorDirty = new Set<number>();
  // Bounds shrink when the live count shrinks.
  private boundsDirty = false;
  private readonly parent: THREE.Group;

  constructor(parent: THREE.Group, root: THREE.Group, correction: 'none' | 'mesh-z-negate' = 'none') {
    this.parent = parent;
    root.updateMatrixWorld(true);
    // Mirror copies are cached per source geometry and axis: the same geometry
    // can need X parity and Z correction in different subtrees.
    const mirrored = new Map<THREE.BufferGeometry, Map<0 | 2, THREE.BufferGeometry>>();
    const mirrorOf = (geometry: THREE.BufferGeometry, axis: 0 | 2): THREE.BufferGeometry => {
      let cache = mirrored.get(geometry);
      if (!cache) { cache = new Map(); mirrored.set(geometry, cache); }
      let copy = cache.get(axis);
      if (!copy) { copy = mirrorGeometry(geometry, axis); cache.set(axis, copy); this.owned.push(copy); }
      return copy;
    };
    root.traverseVisible(object => {
      if (!(object instanceof THREE.Mesh)) return;
      // Rigged GLBs render in static bind pose.
      const base = new THREE.Matrix4().copy(object.matrixWorld);
      let geometry = object.geometry;
      // Fold mirrored-subtree parity into geometry so instancing sees a positive basis.
      if (base.determinant() < 0) {
        geometry = mirrorOf(geometry, 0);
        base.multiply(MIRROR_X);
      }
      if (correction === 'mesh-z-negate') geometry = mirrorOf(geometry, 2);
      const material = object.material;
      if (object instanceof THREE.InstancedMesh) {
        for (let i = 0; i < object.count; i++) {
          const instance = new THREE.Matrix4();
          object.getMatrixAt(i, instance);
          const color = new THREE.Color(0xffffff);
          if (object.instanceColor) object.getColorAt(i, color);
          this.parts.push({ geometry, material, base: base.clone().multiply(instance), color });
        }
      } else this.parts.push({ geometry, material, base, color: WHITE });
    });
    if (!this.parts.length) throw new Error('GLB contains no static mesh');
  }

  get keys(): readonly string[] { return this.keyList; }
  get count(): number { return this.keyList.length; }
  get meshes(): readonly THREE.InstancedMesh[] { return this.meshList; }

  /** Rebuild every mesh at `capacity` slots and upload all live instances. */
  private resize(capacity: number): void {
    this.capacity = Math.max(MIN_CAPACITY, capacity);
    for (const mesh of this.meshList) { this.parent.remove(mesh); mesh.dispose(); }
    this.meshList.length = 0;
    for (const part of this.parts) {
      const mesh = new THREE.InstancedMesh(part.geometry, part.material, this.capacity);
      mesh.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
      mesh.count = this.keyList.length;
      for (let i = 0; i < this.keyList.length; i++) {
        mesh.setMatrixAt(i, _tmpM.multiplyMatrices(this.matrices[i], part.base));
        mesh.setColorAt(i, _tmpC.copy(this.colors[i]).multiply(part.color));
      }
      this.parent.add(mesh);
      this.meshList.push(mesh);
      mesh.renderOrder = this.renderOrder;
    }
    // Full-buffer upload after rebuild.
    this.matrixAllDirty = this.colorAllDirty = true;
    this.boundsDirty = true;
  }

  private grow(): void {
    this.resize(this.capacity * 2);
  }

  /** Release a capacity spike once the live count is far below it. */
  private shrink(): void {
    if (this.capacity <= SHRINK_CAPACITY || this.keyList.length * 4 > this.capacity) return;
    this.resize(this.keyList.length * 2);
  }

  set(key: string, matrix: THREE.Matrix4, color: THREE.Color): void {
    if (this.disposed) return;
    const existing = this.slotMap.get(key);
    const fresh = existing === undefined;
    let slot: number;
    if (fresh) {
      if (this.keyList.length === this.capacity) this.grow();
      slot = this.keyList.length;
      this.slotMap.set(key, slot);
      this.keyList.push(key);
      this.matrices.push(new THREE.Matrix4());
      this.colors.push(new THREE.Color());
    } else {
      slot = existing;
      // An existing slot skips the upload when its value is unchanged.
      if (this.matrices[slot].equals(matrix) && this.colors[slot].equals(color)) return;
    }
    this.matrices[slot].copy(matrix);
    this.colors[slot].copy(color);
    this.matrixDirty.add(slot);
    this.colorDirty.add(slot);
    this.meshList.forEach((mesh, index) => {
      mesh.count = this.keyList.length;
      mesh.setMatrixAt(slot, _tmpM.multiplyMatrices(matrix, this.parts[index].base));
      mesh.setColorAt(slot, _tmpC.copy(color).multiply(this.parts[index].color));
    });
  }

  remove(key: string): void {
    if (this.disposed) return;
    const slot = this.slotMap.get(key);
    if (slot === undefined) return;
    const last = this.keyList.length - 1;
    if (slot !== last) {
      const moved = this.keyList[last];
      this.keyList[slot] = moved;
      this.slotMap.set(moved, slot);
      this.matrices[slot].copy(this.matrices[last]);
      this.colors[slot].copy(this.colors[last]);
      this.meshList.forEach((mesh, index) => {
        mesh.setMatrixAt(slot, _tmpM.multiplyMatrices(this.matrices[slot], this.parts[index].base));
        mesh.setColorAt(slot, _tmpC.copy(this.colors[slot]).multiply(this.parts[index].color));
      });
      this.matrixDirty.add(slot);
      this.colorDirty.add(slot);
    }
    this.slotMap.delete(key);
    this.keyList.pop();
    this.matrices.pop();
    this.colors.pop();
    for (const mesh of this.meshList) mesh.count = this.keyList.length;
    // Count shrank: recompute culling bounds and drop a capacity spike.
    this.boundsDirty = true;
    this.shrink();
  }

  setRenderOrder(order: number): void {
    this.renderOrder = order;
    for (const mesh of this.meshList) mesh.renderOrder = order;
  }

  // Sparse uploads use scalar-component ranges (16 per matrix, 3 per color).
  flush(): void {
    if (this.disposed) return;
    const matrixChanged = this.matrixAllDirty || this.matrixDirty.size > 0;
    const colorChanged = this.colorAllDirty || this.colorDirty.size > 0;
    if (!matrixChanged && !colorChanged && !this.boundsDirty) return;
    const rangesFor = (dirty: Set<number>, itemSize: number): { start: number; count: number }[] => {
      const ranges: { start: number; count: number }[] = [];
      for (const slot of [...dirty].sort((a, b) => a - b)) {
        const start = slot * itemSize;
        const previous = ranges.at(-1);
        if (previous && previous.start + previous.count === start) previous.count += itemSize;
        else ranges.push({ start, count: itemSize });
      }
      return ranges;
    };
    const matrixRanges = this.matrixAllDirty ? null : rangesFor(this.matrixDirty, 16);
    const colorRanges = this.colorAllDirty ? null : rangesFor(this.colorDirty, 3);
    for (const mesh of this.meshList) {
      if (matrixChanged) {
        if (matrixRanges) {
          const limit = mesh.count * 16;
          for (const range of matrixRanges) if (range.start < limit) mesh.instanceMatrix.addUpdateRange(range.start, Math.min(range.count, limit - range.start));
        }
        mesh.instanceMatrix.needsUpdate = true;
      }
      if (colorChanged && mesh.instanceColor) {
        if (colorRanges) {
          const limit = mesh.count * 3;
          for (const range of colorRanges) if (range.start < limit) mesh.instanceColor.addUpdateRange(range.start, Math.min(range.count, limit - range.start));
        }
        mesh.instanceColor.needsUpdate = true;
      }
      if (matrixChanged || this.boundsDirty) { mesh.computeBoundingBox(); mesh.computeBoundingSphere(); }
    }
    this.matrixAllDirty = this.colorAllDirty = false;
    this.matrixDirty.clear();
    this.colorDirty.clear();
    this.boundsDirty = false;
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    for (const mesh of this.meshList) { this.parent.remove(mesh); mesh.dispose(); }
    for (const geometry of this.owned) geometry.dispose();
    this.owned.length = 0;
    this.meshList.length = 0;
    this.keyList.length = 0;
    this.matrices.length = 0;
    this.colors.length = 0;
    this.slotMap.clear();
  }
}
