import * as THREE from 'three';

// Whole-array versions of three.js per-vertex helpers. The results match; the
// loops avoid a method call and a vector per vertex, which dominates load time.

/** Numbers of one attribute: item `i` starts at `offset + i * stride`. */
export interface AttributeView { readonly array: ArrayLike<number>; readonly offset: number; readonly stride: number }

/** Direct access to an attribute. Normalized integers are converted first. */
export function attributeView(attribute: THREE.BufferAttribute | THREE.InterleavedBufferAttribute): AttributeView {
  if (!attribute.normalized) {
    if (attribute instanceof THREE.InterleavedBufferAttribute) return { array: attribute.data.array, offset: attribute.offset, stride: attribute.data.stride };
    return { array: attribute.array, offset: 0, stride: attribute.itemSize };
  }
  const { count, itemSize } = attribute;
  const array = new Float32Array(count * itemSize);
  for (let i = 0; i < count; i++) for (let k = 0; k < itemSize; k++) array[i * itemSize + k] = attribute.getComponent(i, k);
  return { array, offset: 0, stride: itemSize };
}

/** Area-weighted vertex normals of an indexed mesh, like `computeVertexNormals`. */
export function vertexNormals(position: Float32Array, index: ArrayLike<number>): Float32Array {
  const normal = new Float32Array(position.length);
  for (let i = 0; i + 2 < index.length; i += 3) {
    const a = index[i] * 3;
    const b = index[i + 1] * 3;
    const c = index[i + 2] * 3;
    const bx = position[b], by = position[b + 1], bz = position[b + 2];
    const ux = position[c] - bx, uy = position[c + 1] - by, uz = position[c + 2] - bz;
    const vx = position[a] - bx, vy = position[a + 1] - by, vz = position[a + 2] - bz;
    const x = uy * vz - uz * vy;
    const y = uz * vx - ux * vz;
    const z = ux * vy - uy * vx;
    normal[a] += x; normal[a + 1] += y; normal[a + 2] += z;
    normal[b] += x; normal[b + 1] += y; normal[b + 2] += z;
    normal[c] += x; normal[c + 1] += y; normal[c + 2] += z;
  }
  for (let i = 0; i < normal.length; i += 3) {
    const x = normal[i], y = normal[i + 1], z = normal[i + 2];
    const scale = 1 / (Math.sqrt(x * x + y * y + z * z) || 1);
    normal[i] = x * scale;
    normal[i + 1] = y * scale;
    normal[i + 2] = z * scale;
  }
  return normal;
}

/** Sphere around the box centre, like `computeBoundingSphere`. */
export function boundingSphere(position: Float32Array): THREE.Sphere {
  let minX = Infinity, minY = Infinity, minZ = Infinity, maxX = -Infinity, maxY = -Infinity, maxZ = -Infinity;
  for (let i = 0; i < position.length; i += 3) {
    const x = position[i], y = position[i + 1], z = position[i + 2];
    if (x < minX) minX = x;
    if (x > maxX) maxX = x;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
    if (z < minZ) minZ = z;
    if (z > maxZ) maxZ = z;
  }
  const center = new THREE.Vector3((minX + maxX) / 2, (minY + maxY) / 2, (minZ + maxZ) / 2);
  let far = 0;
  for (let i = 0; i < position.length; i += 3) {
    const x = position[i] - center.x, y = position[i + 1] - center.y, z = position[i + 2] - center.z;
    const distance = x * x + y * y + z * z;
    if (distance > far) far = distance;
  }
  return new THREE.Sphere(center, Math.sqrt(far));
}
