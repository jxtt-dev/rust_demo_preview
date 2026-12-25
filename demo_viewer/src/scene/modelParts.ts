import * as THREE from 'three';
import { attributeView, boundingSphere } from './geometryMath.ts';

/** One detail level of a model. */
export interface ModelLevel {
  /** Largest distance from the original surface, in metres at instance scale one. */
  readonly error: number;
  readonly triangles: number;
}

/** One drawable piece of a model: root-frame geometry with a single material. */
export interface ModelPart {
  readonly geometry: THREE.BufferGeometry;
  /** The geometry at each detail level of the model, finest first. The first one is
   * `geometry`. They share their vertex and index buffers and differ only in
   * `drawRange`, so dispose them together. */
  readonly levels: readonly THREE.BufferGeometry[];
  readonly material: THREE.Material;
  /** Colour multiplier recorded by an instanced source mesh. White for the rest. */
  readonly color: THREE.Color;
}

const WHITE = new THREE.Color(0xffffff);
const FLIP_Z = new THREE.Matrix4().makeScale(1, 1, -1);
/** Marks a group whose children are already merged, corrected root-frame parts. */
const FLAT = 'flatModel';
const MAX_INT16 = 32767;

const _normalMatrix = new THREE.Matrix3();

interface Source { geometry: THREE.BufferGeometry; matrix: THREE.Matrix4; material: THREE.Material; color: THREE.Color; start: number; count: number }

/** The vertex attributes the material reads. The rest only cost memory: rigged
 * models draw in their bind pose, so skin data is never used. */
function usedAttributes(geometry: THREE.BufferGeometry, material: THREE.Material): string[] {
  const names = ['position'];
  const maps = Object.values(material).filter((value): value is THREE.Texture => value instanceof THREE.Texture);
  if (geometry.hasAttribute('normal')) names.push('normal');
  if (geometry.hasAttribute('tangent') && (material as THREE.MeshStandardMaterial).normalMap) names.push('tangent');
  if (geometry.hasAttribute('color') && material.vertexColors) names.push('color');
  if (geometry.hasAttribute('uv') && maps.some(map => map.channel === 0)) names.push('uv');
  if (geometry.hasAttribute('uv1') && maps.some(map => map.channel === 1)) names.push('uv1');
  return names;
}

/** Every static mesh under `root`, with its transform into the root frame. */
function collect(root: THREE.Group, correction: 'none' | 'mesh-z-negate', material: (own: THREE.Material) => THREE.Material): Source[] {
  const sources: Source[] = [];
  root.updateMatrixWorld(true);
  root.traverseVisible(object => {
    if (!(object instanceof THREE.Mesh)) return;
    const geometry: THREE.BufferGeometry = object.geometry;
    const total = geometry.index?.count ?? geometry.getAttribute('position').count;
    const place = (matrix: THREE.Matrix4, color: THREE.Color): void => {
      // The wall/ramp correction reflects the mesh in its own frame.
      if (correction === 'mesh-z-negate') matrix.multiply(FLIP_Z);
      if (Array.isArray(object.material)) {
        for (const group of geometry.groups) {
          const own: THREE.Material | undefined = object.material[group.materialIndex ?? 0];
          if (own) sources.push({ geometry, matrix, material: material(own), color, start: group.start, count: Math.min(group.count, total - group.start) });
        }
      } else sources.push({ geometry, matrix, material: material(object.material), color, start: 0, count: total });
    };
    if (object instanceof THREE.InstancedMesh) {
      for (let i = 0; i < object.count; i++) {
        const matrix = new THREE.Matrix4();
        object.getMatrixAt(i, matrix);
        const color = new THREE.Color(0xffffff);
        if (object.instanceColor) object.getColorAt(i, color);
        place(matrix.premultiply(object.matrixWorld), color);
      }
    } else place(new THREE.Matrix4().copy(object.matrixWorld), WHITE);
  });
  // A model made only of invisible layers still needs something to show.
  const visible = sources.filter(source => source.material.visible);
  if (!visible.length) for (const source of sources) source.material.visible = true;
  return visible.length ? visible : sources;
}

/** Bake the sources into one geometry. Positions keep float precision; normals
 * use 16 bits per axis. A reflecting transform reverses the winding, so the
 * result always faces the same way as the source. */
function bake(sources: readonly Source[], names: readonly string[]): THREE.BufferGeometry {
  let vertices = 0;
  let corners = 0;
  const indexed = sources.length > 1 || sources[0].geometry.index !== null;
  for (const source of sources) {
    vertices += source.geometry.getAttribute('position').count;
    corners += source.count;
  }
  const position = new Float32Array(vertices * 3);
  const normal = names.includes('normal') ? new Int16Array(vertices * 4) : null;
  const tangent = names.includes('tangent') ? new Float32Array(vertices * 4) : null;
  const plain = names.filter(name => name === 'uv' || name === 'uv1' || name === 'color')
    .map(name => ({ name, size: sources[0].geometry.getAttribute(name).itemSize, array: new Float32Array(0) }));
  for (const target of plain) target.array = new Float32Array(vertices * target.size);
  const index = indexed ? (vertices > 65535 ? new Uint32Array(corners) : new Uint16Array(corners)) : null;

  let vertexBase = 0;
  let cornerBase = 0;
  for (const { geometry, matrix, start, count } of sources) {
    const vertexCount = geometry.getAttribute('position').count;
    const flipped = matrix.determinant() < 0;
    {
      const { array, offset, stride } = attributeView(geometry.getAttribute('position'));
      const m = matrix.elements;
      for (let i = 0, from = offset, to = vertexBase * 3; i < vertexCount; i++, from += stride, to += 3) {
        const x = array[from], y = array[from + 1], z = array[from + 2];
        position[to] = m[0] * x + m[4] * y + m[8] * z + m[12];
        position[to + 1] = m[1] * x + m[5] * y + m[9] * z + m[13];
        position[to + 2] = m[2] * x + m[6] * y + m[10] * z + m[14];
      }
    }
    if (normal) {
      const { array, offset, stride } = attributeView(geometry.getAttribute('normal'));
      const m = _normalMatrix.getNormalMatrix(matrix).elements;
      for (let i = 0, from = offset, to = vertexBase * 4; i < vertexCount; i++, from += stride, to += 4) {
        const x = array[from], y = array[from + 1], z = array[from + 2];
        const nx = m[0] * x + m[3] * y + m[6] * z;
        const ny = m[1] * x + m[4] * y + m[7] * z;
        const nz = m[2] * x + m[5] * y + m[8] * z;
        const scale = MAX_INT16 / (Math.sqrt(nx * nx + ny * ny + nz * nz) || 1);
        normal[to] = Math.round(nx * scale);
        normal[to + 1] = Math.round(ny * scale);
        normal[to + 2] = Math.round(nz * scale);
      }
    }
    if (tangent) {
      const { array, offset, stride } = attributeView(geometry.getAttribute('tangent'));
      const m = matrix.elements;
      for (let i = 0, from = offset, to = vertexBase * 4; i < vertexCount; i++, from += stride, to += 4) {
        const x = array[from], y = array[from + 1], z = array[from + 2], w = array[from + 3];
        const tx = m[0] * x + m[4] * y + m[8] * z;
        const ty = m[1] * x + m[5] * y + m[9] * z;
        const tz = m[2] * x + m[6] * y + m[10] * z;
        const scale = 1 / (Math.sqrt(tx * tx + ty * ty + tz * tz) || 1);
        tangent[to] = tx * scale;
        tangent[to + 1] = ty * scale;
        tangent[to + 2] = tz * scale;
        // A reflection flips the handedness that w records.
        tangent[to + 3] = flipped ? -w : w;
      }
    }
    for (const { name, size, array: target } of plain) {
      const { array, offset, stride } = attributeView(geometry.getAttribute(name));
      for (let i = 0, from = offset, to = vertexBase * size; i < vertexCount; i++, from += stride, to += size) {
        for (let k = 0; k < size; k++) target[to + k] = array[from + k];
      }
    }
    if (index) {
      const own = geometry.index ? attributeView(geometry.index).array : null;
      for (let i = 0; i < count; i++) {
        // Swap the last two corners of a reflected triangle.
        const corner = flipped && i % 3 !== 0 ? (i % 3 === 1 ? i + 1 : i - 1) : i;
        index[cornerBase + i] = vertexBase + (own ? own[start + corner] : start + corner);
      }
    } else if (flipped) {
      for (const { array, size } of [{ array: position, size: 3 }, ...(normal ? [{ array: normal, size: 4 }] : []), ...(tangent ? [{ array: tangent, size: 4 }] : []), ...plain]) {
        for (let i = 0; i + 2 < vertexCount; i += 3) {
          for (let k = 0; k < size; k++) {
            const a = (i + 1) * size + k;
            const b = (i + 2) * size + k;
            const swap = array[a];
            array[a] = array[b];
            array[b] = swap;
          }
        }
      }
    }
    vertexBase += vertexCount;
    cornerBase += count;
  }
  const result = new THREE.BufferGeometry();
  result.setAttribute('position', new THREE.BufferAttribute(position, 3));
  result.boundingSphere = boundingSphere(position);
  if (normal) result.setAttribute('normal', new THREE.BufferAttribute(normal, 4, true));
  if (tangent) result.setAttribute('tangent', new THREE.BufferAttribute(tangent, 4));
  for (const { name, size, array } of plain) result.setAttribute(name, new THREE.BufferAttribute(array, size));
  if (index) result.setIndex(new THREE.BufferAttribute(index, 1));
  return result;
}

/** Merge a model into one root-frame geometry per material, so a model costs one
 * draw call per material instead of one per mesh node. The geometries are new;
 * the caller owns them. */
function mergeParts(root: THREE.Group, correction: 'none' | 'mesh-z-negate', material: (own: THREE.Material) => THREE.Material = own => own): ModelPart[] {
  const buckets = new Map<string, { sources: Source[]; names: string[] }>();
  for (const source of collect(root, correction, material)) {
    if (source.count <= 0) continue;
    const names = usedAttributes(source.geometry, source.material);
    const sizes = names.map(name => `${name}${source.geometry.getAttribute(name).itemSize}`);
    const key = `${source.material.uuid}|${source.color.getHexString()}|${sizes.join()}`;
    const bucket = buckets.get(key);
    if (bucket) bucket.sources.push(source);
    else buckets.set(key, { sources: [source], names });
  }
  return [...buckets.values()].map(({ sources, names }) => {
    const geometry = bake(sources, names);
    return { geometry, levels: [geometry], material: sources[0].material, color: sources[0].color };
  });
}

/** Replace a loaded model with its merged parts. The result keeps no reference to
 * the source geometry, so the decoded originals can be collected. `material` may
 * replace a material by an equal one that other models share. */
export function flattenModel(root: THREE.Group, correction: 'none' | 'mesh-z-negate', material: (own: THREE.Material) => THREE.Material): THREE.Group {
  const known = new Map<THREE.Material, THREE.Material>();
  const shared = (own: THREE.Material): THREE.Material => {
    let found = known.get(own);
    if (!found) known.set(own, found = material(own));
    return found;
  };
  const flat = flatGroup(mergeParts(root, correction, shared));
  flat.name = root.name;
  return flat;
}

/** A flattened model made of finished parts. */
export function flatGroup(parts: readonly ModelPart[]): THREE.Group {
  const flat = new THREE.Group();
  flat.userData[FLAT] = true;
  for (const part of parts) {
    const mesh = new THREE.Mesh(part.geometry, part.material);
    mesh.userData.color = part.color;
    mesh.userData.levels = part.levels;
    flat.add(mesh);
  }
  return flat;
}

/** Triangles that a geometry draws. */
export function drawnTriangles(geometry: THREE.BufferGeometry): number {
  const total = geometry.index?.count ?? geometry.getAttribute('position').count;
  return Math.floor(Math.min(geometry.drawRange.count, total - geometry.drawRange.start) / 3);
}

/** The drawable parts of a model. `owned` is true when the call created the
 * geometries; a flattened model hands out the ones its library owns. */
export function modelParts(root: THREE.Group, correction: 'none' | 'mesh-z-negate'): { parts: ModelPart[]; owned: boolean } {
  if (root.userData[FLAT] !== true) return { parts: mergeParts(root, correction), owned: true };
  const parts = root.children.map(child => {
    const mesh = child as THREE.Mesh<THREE.BufferGeometry, THREE.Material>;
    const levels = mesh.userData.levels as readonly THREE.BufferGeometry[] | undefined;
    return { geometry: mesh.geometry, levels: levels ?? [mesh.geometry], material: mesh.material, color: (mesh.userData.color as THREE.Color | undefined) ?? WHITE };
  });
  return { parts, owned: false };
}
