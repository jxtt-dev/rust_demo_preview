import * as THREE from 'three';
import { modelParts, type ModelLevel, type ModelPart } from './modelParts.ts';
import type { CullView } from './cullView.ts';
import { joinSmallLevels, LevelRange, MAX_LEVELS } from './detailLevels.ts';

/** Smallest instance capacity. */
const MIN_CAPACITY = 8;
/** Capacity that may shrink again after a spike. */
const SHRINK_CAPACITY = 64;

const _center = new THREE.Vector3();

/** The visible instances of a batch at one detail level: one set of instance
 * buffers that every part mesh shares. */
class VisibleSet {
  readonly meshes: THREE.InstancedMesh[] = [];
  count = 0;
  /** Batch slot behind each written instance. */
  slots = new Int32Array(0);
  private matrix!: THREE.InstancedBufferAttribute;
  private color!: THREE.InstancedBufferAttribute;
  /** True while the whole colour buffer holds white. */
  private white = true;
  /** Written range that the GPU has not received yet, in instances. */
  private low = Infinity;
  private high = -1;
  private readonly parent: THREE.Group;
  private readonly parts: readonly ModelPart[];

  constructor(parent: THREE.Group, parts: readonly ModelPart[], renderOrder: number) {
    this.parent = parent;
    this.parts = parts;
    this.allocate(MIN_CAPACITY);
    for (const part of parts) {
      const mesh = new THREE.InstancedMesh(part.geometry, part.material, 0);
      mesh.instanceMatrix = this.matrix;
      mesh.instanceColor = this.color;
      // The batch culls per instance, so the renderer must not test the mesh.
      mesh.frustumCulled = false;
      mesh.matrixAutoUpdate = mesh.matrixWorldAutoUpdate = false;
      mesh.boundingSphere = new THREE.Sphere();
      mesh.visible = false;
      this.meshes.push(mesh);
      parent.add(mesh);
    }
    this.setRenderOrder(renderOrder);
  }

  get capacity(): number { return this.slots.length; }

  private allocate(capacity: number): void {
    this.slots = new Int32Array(capacity).fill(-1);
    this.matrix = new THREE.InstancedBufferAttribute(new Float32Array(capacity * 16), 16).setUsage(THREE.DynamicDrawUsage) as THREE.InstancedBufferAttribute;
    this.color = new THREE.InstancedBufferAttribute(new Float32Array(capacity * 3).fill(1), 3);
    this.white = true;
    this.low = Infinity;
    this.high = -1;
    // The renderer calls this after every upload, also after the first one.
    this.matrix.onUpload(() => { this.low = Infinity; this.high = -1; });
  }

  /** Change the instance capacity. Existing contents are dropped. */
  reserve(capacity: number): void {
    if (capacity === this.capacity) return;
    // Dispose first: the renderer releases the buffers the meshes hold now.
    for (const mesh of this.meshes) mesh.dispose();
    this.allocate(capacity);
    for (const mesh of this.meshes) {
      mesh.instanceMatrix = this.matrix;
      mesh.instanceColor = this.color;
    }
  }

  /** Copy the listed batch slots into the instance buffers. With `reuse`, an entry
   * that already holds the right slot is kept. */
  write(slots: Int32Array, count: number, matrices: Float32Array, colors: Float32Array, tinted: boolean, reuse: boolean): void {
    const out = this.matrix.array as Float32Array;
    const own = this.slots;
    let low = Infinity;
    let high = -1;
    for (let i = 0; i < count; i++) {
      const slot = slots[i];
      if (reuse && own[i] === slot) continue;
      own[i] = slot;
      if (i < low) low = i;
      high = i;
      const to = i * 16;
      const from = slot * 16;
      for (let k = 0; k < 16; k++) out[to + k] = matrices[from + k];
    }
    // Entries past the end still name slots whose contents may have changed.
    if (!reuse) own.fill(-1, count);
    if (high >= 0) {
      this.low = Math.min(this.low, low);
      this.high = Math.max(this.high, high);
      this.matrix.clearUpdateRanges();
      this.matrix.addUpdateRange(this.low * 16, (this.high - this.low + 1) * 16);
      this.matrix.needsUpdate = true;
    }
    if (tinted || !this.white) this.writeColors(slots, count, colors, tinted);
    this.count = count;
    for (const mesh of this.meshes) {
      mesh.count = count;
      mesh.visible = count > 0;
    }
  }

  private writeColors(slots: Int32Array, count: number, colors: Float32Array, tinted: boolean): void {
    const out = this.color.array as Float32Array;
    if (tinted) {
      for (let i = 0; i < count; i++) for (let k = 0; k < 3; k++) out[i * 3 + k] = colors[slots[i] * 3 + k];
    } else out.fill(1);
    this.white = !tinted;
    this.color.needsUpdate = true;
  }

  /** Depth-sort position of the set: the centre of its visible instances. */
  setCenter(x: number, y: number, z: number): void {
    for (const mesh of this.meshes) mesh.boundingSphere!.center.set(x, y, z);
  }

  setRenderOrder(order: number): void {
    this.meshes.forEach((mesh, index) => {
      mesh.renderOrder = order + ((this.parts[index].material.userData.renderOrder as number | undefined) ?? 0);
    });
  }

  dispose(): void {
    for (const mesh of this.meshes) { this.parent.remove(mesh); mesh.dispose(); }
    this.meshes.length = 0;
  }
}

// Reused between batches: each cull pass fills it from the start.
let _visible = new Int32Array(1024);
let _depths = new Float64Array(1024);
/** The visible slots, grouped by level. */
let _grouped = new Int32Array(1024);
const _counts = new Int32Array(MAX_LEVELS);
/** Instances per selected level, before small groups join. */
const _chosen = new Int32Array(MAX_LEVELS);
const _starts = new Int32Array(MAX_LEVELS);
const _drawn = new Uint8Array(MAX_LEVELS);
/** Sums of the visible sphere centres per level. */
const _sums = new Float64Array(MAX_LEVELS * 3);
const _range = new LevelRange();
const FULL_DETAIL: readonly ModelLevel[] = [{ error: 0, triangles: 0 }];

function scratch(count: number): void {
  if (_visible.length >= count) return;
  _visible = new Int32Array(count * 2);
  _depths = new Float64Array(count * 2);
  _grouped = new Int32Array(count * 2);
}

/** All instances of one model. Dense local slots hold every instance; removal
 * swaps in the last slot. `cull` copies the instances inside the view into the
 * draw buffers, so instances outside it cost no vertex work. Each of them draws at
 * the coarsest level whose deviation stays below the view's pixel limit. */
export class InstanceBatch {
  private readonly keyList: string[] = [];
  private readonly slotMap = new Map<string, number>();
  private readonly parts: readonly ModelPart[];
  private readonly ownedGeometry: boolean;
  private readonly parent: THREE.Group;
  private readonly levels: readonly ModelLevel[];
  /** One visible set per detail level, created on first use. */
  private readonly sets: (VisibleSet | undefined)[];
  private renderOrder = 0;
  /** Level that each slot drew last. It only steadies the choice, so a stale value
   * is harmless: the limits hold for every start level. */
  private detail = new Uint8Array(0);
  /** Model-space bounding sphere over every part. */
  private readonly sphere = new THREE.Sphere();
  /** Blended parts draw their instances from back to front. */
  private readonly sorted: boolean;

  private matrices = new Float32Array(MIN_CAPACITY * 16);
  private colors = new Float32Array(MIN_CAPACITY * 3);
  /** World-space bounding sphere per slot: x, y, z, radius. */
  private spheres = new Float32Array(MIN_CAPACITY * 4);
  /** Slots with a colour other than white. */
  private tinted = 0;

  private disposed = false;
  /** The visible set must be selected again. */
  private dirty = false;
  /** Slot contents moved, so buffered copies cannot be reused by slot number. */
  private contentsDirty = false;
  /** View version of the last cull. -1 until a view is known: every instance draws. */
  private viewVersion = -1;

  constructor(parent: THREE.Group, root: THREE.Group, correction: 'none' | 'mesh-z-negate' = 'none', levels: readonly ModelLevel[] = FULL_DETAIL) {
    const { parts, owned } = modelParts(root, correction);
    if (!parts.length) throw new Error('GLB contains no static mesh');
    this.parts = parts;
    this.ownedGeometry = owned;
    this.sorted = parts.some(part => part.material.transparent);
    const box = new THREE.Box3();
    for (const { geometry } of parts) {
      if (!geometry.boundingBox) geometry.computeBoundingBox();
      box.union(geometry.boundingBox!);
    }
    box.getBoundingSphere(this.sphere);
    this.parent = parent;
    this.levels = levels.length ? levels : FULL_DETAIL;
    this.sets = this.levels.map(() => undefined);
    this.setFor(0);
  }

  get keys(): readonly string[] { return this.keyList; }
  get count(): number { return this.keyList.length; }
  /** The meshes of every level in use, finest first. */
  get meshes(): readonly THREE.InstancedMesh[] { return this.sets.flatMap(set => set?.meshes ?? []); }
  /** Instances the last cull selected. */
  get visibleCount(): number { return this.visibleCounts.reduce((sum, count) => sum + count, 0); }
  /** Instances the last cull selected per detail level. */
  get visibleCounts(): readonly number[] { return this.sets.map(set => set?.count ?? 0); }

  private setFor(level: number): VisibleSet {
    // Coarse levels often use fewer materials, which leaves parts without triangles.
    return this.sets[level] ??= new VisibleSet(
      this.parent,
      this.parts.map(part => ({ ...part, geometry: part.levels[level] })).filter(part => part.geometry.drawRange.count > 0),
      this.renderOrder,
    );
  }

  private resize(capacity: number): void {
    const grow = (array: Float32Array<ArrayBuffer>, size: number): Float32Array<ArrayBuffer> => {
      const next = new Float32Array(capacity * size);
      next.set(array.subarray(0, Math.min(array.length, next.length)));
      return next;
    };
    this.matrices = grow(this.matrices, 16);
    this.colors = grow(this.colors, 3);
    this.spheres = grow(this.spheres, 4);
  }

  private get capacity(): number { return this.matrices.length / 16; }

  /** Make room for `count` instances at once, so filling a new batch does not grow
   * it step by step. */
  reserve(count: number): void {
    let { capacity } = this;
    while (capacity < count) capacity *= 2;
    if (!this.disposed && capacity > this.capacity) this.resize(capacity);
  }

  private isTinted(slot: number): boolean {
    const { colors } = this;
    return colors[slot * 3] !== 1 || colors[slot * 3 + 1] !== 1 || colors[slot * 3 + 2] !== 1;
  }

  /** True when the slot already holds these values at buffer precision. */
  private holds(slot: number, matrix: THREE.Matrix4, color: THREE.Color): boolean {
    const { elements } = matrix;
    for (let k = 0; k < 16; k++) if (this.matrices[slot * 16 + k] !== Math.fround(elements[k])) return false;
    return this.colors[slot * 3] === Math.fround(color.r) && this.colors[slot * 3 + 1] === Math.fround(color.g) && this.colors[slot * 3 + 2] === Math.fround(color.b);
  }

  set(key: string, matrix: THREE.Matrix4, color: THREE.Color): void {
    if (this.disposed) return;
    let slot = this.slotMap.get(key);
    if (slot === undefined) {
      slot = this.keyList.length;
      if (slot === this.capacity) this.resize(slot * 2);
      this.slotMap.set(key, slot);
      this.keyList.push(key);
    } else {
      if (this.holds(slot, matrix, color)) return;
      if (this.isTinted(slot)) this.tinted--;
      this.contentsDirty = true;
    }
    const { matrices } = this, { elements } = matrix, at = slot * 16;
    for (let k = 0; k < 16; k++) matrices[at + k] = elements[k];
    color.toArray(this.colors, slot * 3);
    if (this.isTinted(slot)) this.tinted++;
    _center.copy(this.sphere.center).applyMatrix4(matrix).toArray(this.spheres, slot * 4);
    this.spheres[slot * 4 + 3] = this.sphere.radius * matrix.getMaxScaleOnAxis();
    this.dirty = true;
  }

  remove(key: string): void {
    if (this.disposed) return;
    const slot = this.slotMap.get(key);
    if (slot === undefined) return;
    if (this.isTinted(slot)) this.tinted--;
    const last = this.keyList.length - 1;
    if (slot !== last) {
      const moved = this.keyList[last];
      this.keyList[slot] = moved;
      this.slotMap.set(moved, slot);
      this.matrices.copyWithin(slot * 16, last * 16, last * 16 + 16);
      this.detail[slot] = this.detail[last];
      this.colors.copyWithin(slot * 3, last * 3, last * 3 + 3);
      this.spheres.copyWithin(slot * 4, last * 4, last * 4 + 4);
    }
    this.slotMap.delete(key);
    this.keyList.pop();
    this.dirty = this.contentsDirty = true;
    if (this.capacity > SHRINK_CAPACITY && this.keyList.length * 4 <= this.capacity) this.resize(Math.max(MIN_CAPACITY, this.keyList.length * 2));
  }

  /** Drop every instance at once. */
  clear(): void {
    if (this.disposed || this.keyList.length === 0) return;
    this.slotMap.clear();
    this.keyList.length = 0;
    this.tinted = 0;
    this.dirty = this.contentsDirty = true;
  }

  setRenderOrder(order: number): void {
    this.renderOrder = order;
    for (const set of this.sets) set?.setRenderOrder(order);
  }

  /** Publish pending changes. Before the first `cull` every instance draws; after
   * it, the next `cull` selects the instances. */
  flush(): void {
    if (this.disposed || !this.dirty || this.viewVersion >= 0) return;
    const { length } = this.keyList;
    scratch(length);
    for (let slot = 0; slot < length; slot++) _visible[slot] = slot;
    _counts.fill(0);
    _counts[0] = length;
    this.publish(_visible);
  }

  /** Select the instances inside the view. Does nothing while neither the view nor
   * the instances changed. Returns true when the drawn set may have changed. */
  cull(view: CullView): boolean {
    if (this.disposed || (!this.dirty && this.viewVersion === view.version)) return false;
    this.viewVersion = view.version;
    const { spheres } = this;
    const { planes, x: cx, y: cy, z: cz } = view;
    const { length } = this.keyList;
    scratch(length);
    if (this.detail.length < length) {
      const detail = new Uint8Array(this.capacity);
      detail.set(this.detail);
      this.detail = detail;
    }
    const { detail, levels } = this;
    _range.update(levels, view.pixels, view.detailLimit, this.sphere.radius);
    const used = _range.count;
    // Blended instances are grouped after sorting. The others go straight to the list
    // of their level, one after the other in `_grouped`.
    const direct = used > 1 && !this.sorted;
    if (direct && _grouped.length < length * used) _grouped = new Int32Array(length * used * 2);
    _counts.fill(0);
    _sums.fill(0);
    let count = 0;
    for (let slot = 0; slot < length; slot++) {
      const at = slot * 4;
      const x = spheres[at];
      const y = spheres[at + 1];
      const z = spheres[at + 2];
      const outside = -spheres[at + 3];
      if (planes[0] * x + planes[1] * y + planes[2] * z + planes[3] < outside ||
          planes[4] * x + planes[5] * y + planes[6] * z + planes[7] < outside ||
          planes[8] * x + planes[9] * y + planes[10] * z + planes[11] < outside ||
          planes[12] * x + planes[13] * y + planes[14] * z + planes[15] < outside ||
          planes[16] * x + planes[17] * y + planes[18] * z + planes[19] < outside ||
          planes[20] * x + planes[21] * y + planes[22] * z + planes[23] < outside) continue;
      const depth = (x - cx) * (x - cx) + (y - cy) * (y - cy) + (z - cz) * (z - cz);
      if (this.sorted) _depths[slot] = depth;
      let level = 0;
      if (used > 1) level = detail[slot] = _range.pick(detail[slot], depth, outside * outside);
      if (direct) _grouped[level * length + _counts[level]] = slot;
      else _visible[count] = slot;
      count++;
      _counts[level]++;
      _sums[level * 3] += x;
      _sums[level * 3 + 1] += y;
      _sums[level * 3 + 2] += z;
    }
    if (this.sorted && count > 1) _visible.subarray(0, count).sort((a, b) => _depths[b] - _depths[a]);
    if (_counts[0] === count) this.publish(direct ? _grouped : _visible);
    else {
      _chosen.set(_counts);
      joinSmallLevels(_counts, _drawn, levels, used, this.parts.length);
      for (let k = 1; k < used; k++) {
        if (_drawn[k] === k || _chosen[k] === 0) continue;
        for (let axis = 0; axis < 3; axis++) _sums[_drawn[k] * 3 + axis] += _sums[k * 3 + axis];
      }
      _starts[0] = 0;
      for (let k = 1; k < used; k++) _starts[k] = _starts[k - 1] + _counts[k - 1];
      if (direct) {
        for (let k = 0; k < used; k++) {
          const to = _starts[_drawn[k]];
          _visible.set(_grouped.subarray(k * length, k * length + _chosen[k]), to);
          _starts[_drawn[k]] = to + _chosen[k];
        }
        this.publish(_visible);
      } else {
        for (let i = 0; i < count; i++) _grouped[_starts[_drawn[detail[_visible[i]]]]++] = _visible[i];
        this.publish(_grouped);
      }
    }
    for (let k = 0; k < used; k++) {
      const n = _counts[k];
      if (n > 0) this.sets[k]!.setCenter(_sums[k * 3] / n, _sums[k * 3 + 1] / n, _sums[k * 3 + 2] / n);
    }
    return true;
  }

  /** Write the slots, grouped by level with `_counts` entries each. */
  private publish(slots: Int32Array): void {
    let start = 0;
    for (let level = 0; level < this.sets.length; level++) {
      const count = _counts[level];
      if (count === 0 && !this.sets[level]) continue;
      const set = this.setFor(level);
      // Levels share the instances, so each buffer only grows to what it draws.
      set.reserve(this.sets.length === 1 ? this.capacity : Math.min(this.capacity, Math.max(set.capacity, 2 ** Math.ceil(Math.log2(Math.max(1, count))))));
      set.write(slots.subarray(start, start + count), count, this.matrices, this.colors, this.tinted > 0, !this.contentsDirty);
      start += count;
    }
    this.dirty = this.contentsDirty = false;
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    for (const set of this.sets) set?.dispose();
    if (this.ownedGeometry) for (const { levels } of this.parts) for (const geometry of levels) geometry.dispose();
    this.keyList.length = 0;
    this.slotMap.clear();
  }
}
