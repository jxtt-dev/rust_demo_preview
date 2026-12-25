/** Readers for the model and texture files that the launcher makes from an
 * installed game. docs/game-files.md describes both formats. */

import type { Vec3 } from '../replay/types.ts';

/** Number of a block format in a texture file. */
export const BLOCKS = { BC1: 1, BC4: 4, BC5: 5, BC7: 7, RGBA8: 8 } as const;
type Blocks = (typeof BLOCKS)[keyof typeof BLOCKS];

/** A texture as a material uses it. */
export interface TextureUse {
  /** File name on the server. The last letter tells sRGB (`s`) from linear (`l`). */
  readonly id: string;
  /** Source of red, green, blue, and alpha: `r`, `g`, `b`, `a`, `0`, or `1`. */
  readonly channels: string;
  readonly format: Blocks;
}

/** Scale and offset of texture coordinates. */
export type UvTransform = readonly [number, number, number, number];
type Rgb = Vec3;

/** A second surface painted over the first through a mask. */
export interface LookLayer {
  readonly map: TextureUse | null;
  readonly uv: UvTransform;
  /** The picture uses the second set of texture coordinates. */
  readonly mapSecond: boolean;
  readonly color: readonly [number, number, number, number];
  readonly mask: TextureUse | null;
  readonly maskUv: UvTransform;
  /** The mask uses the second set of texture coordinates. */
  readonly maskSecond: boolean;
  readonly invert: boolean;
  /** Channel of the painted vertex data that scales the mask. */
  readonly vertex: number;
  readonly factor: number;
  readonly falloff: number;
}

/** A material of the game. Colours are linear. */
export interface Look {
  readonly name: string;
  readonly mode: 'opaque' | 'mask' | 'blend';
  readonly cutoff: number;
  readonly doubleSided: boolean;
  readonly decal: boolean;
  readonly color: readonly [number, number, number, number];
  readonly uv: UvTransform;
  readonly map: TextureUse | null;
  readonly normalMap: TextureUse | null;
  readonly normalScale: number;
  readonly occlusionMap: TextureUse | null;
  readonly occlusionStrength: number;
  /** Smoothness in alpha, and metalness in red or the specular colour. */
  readonly surfaceMap: TextureUse | null;
  readonly specularWorkflow: boolean;
  readonly smoothness: number;
  readonly metalness: number;
  readonly specular: Rgb;
  readonly emission: Rgb;
  readonly emissionMap: TextureUse | null;
  readonly vertexColors: boolean;
  readonly layers: readonly LookLayer[];
}

interface PartRecord {
  readonly material: number;
  readonly vertices: number;
  readonly position: number;
  readonly normal: number;
  readonly uv: number;
  readonly uv1?: number | null;
  readonly color?: number | null;
  readonly paint?: number | null;
  readonly index: number;
  readonly wide: boolean;
  /** First index and index count at each level. */
  readonly levels: readonly (readonly [number, number])[];
}

interface ModelRecord {
  readonly min: Rgb;
  readonly max: Rgb;
  readonly levels: readonly { readonly error: number; readonly triangles: number }[];
  readonly materials: readonly Look[];
  readonly parts: readonly PartRecord[];
}

/** One material of a model, as views into the file. */
export interface LocalPart {
  readonly material: number;
  readonly position: Float32Array;
  readonly normal: Int16Array;
  readonly uv: Float32Array;
  readonly uv1?: Float32Array;
  readonly color?: Uint8Array;
  /** Where the layers of the material show. */
  readonly paint?: Uint8Array;
  readonly index: Uint16Array | Uint32Array;
  readonly levels: readonly (readonly [first: number, count: number])[];
}

export interface LocalModel extends Pick<ModelRecord, 'min' | 'max' | 'levels' | 'materials'> {
  readonly parts: readonly LocalPart[];
  readonly bytes: number;
}

export interface LocalTexture {
  readonly format: Blocks;
  readonly srgb: boolean;
  /** Largest first. */
  readonly mips: readonly { readonly width: number; readonly height: number; readonly data: Uint8Array }[];
}

const MODEL_MAGIC = 0x4d504452; // "RDPM"
const TEXTURE_MAGIC = 0x54504452; // "RDPT"
const VERSION = 1;
const MODEL_HEAD = 16;
const TEXTURE_HEAD = 32;
const MIP_RECORD = 16;
const MAX_MIPS = 16;

type ViewType<T> = { new (buffer: ArrayBuffer, offset: number, length: number): T; readonly BYTES_PER_ELEMENT: number };

function check(condition: boolean, what: string): asserts condition {
  if (!condition) throw new Error(`invalid local ${what}`);
}

/** Read a model file. The arrays are views into `file`. */
export function parseLocalModel(file: ArrayBuffer): LocalModel {
  check(file.byteLength >= MODEL_HEAD, 'model');
  const [magic, version, length] = new Uint32Array(file, 0, 4);
  check(magic === MODEL_MAGIC && version === VERSION && length % 4 === 0 && MODEL_HEAD + length <= file.byteLength, 'model header');
  const record = JSON.parse(new TextDecoder().decode(new Uint8Array(file, MODEL_HEAD, length))) as ModelRecord;
  const start = MODEL_HEAD + length;
  // The constructors reject a range outside the file.
  const view = <T>(type: ViewType<T>, offset: number, count: number): T => new type(file, start + offset, count);
  const { levels, materials } = record;
  check(levels.length > 0 && record.parts.length > 0, 'model contents');
  const parts = record.parts.map(part => {
    check(part.material < materials.length && part.levels.length === levels.length, 'model part');
    // Without this data the layers would hide the material below them.
    check(!materials[part.material].layers.length || typeof part.paint === 'number', 'model part');
    const indices = part.levels.reduce((end, [first, count]) => Math.max(end, first + count), 0);
    const { vertices } = part;
    return {
      material: part.material,
      position: view(Float32Array, part.position, vertices * 3),
      normal: view(Int16Array, part.normal, vertices * 4),
      uv: view(Float32Array, part.uv, vertices * 2),
      ...(typeof part.uv1 === 'number' && { uv1: view(Float32Array, part.uv1, vertices * 2) }),
      ...(typeof part.color === 'number' && { color: view(Uint8Array, part.color, vertices * 4) }),
      ...(typeof part.paint === 'number' && { paint: view(Uint8Array, part.paint, vertices * 4) }),
      index: part.wide ? view(Uint32Array, part.index, indices) : view(Uint16Array, part.index, indices),
      levels: part.levels,
    };
  });
  return { min: record.min, max: record.max, levels, materials, parts, bytes: file.byteLength };
}

/** Read a texture file. The mips are views into `file`. */
export function parseLocalTexture(file: ArrayBuffer): LocalTexture {
  check(file.byteLength >= TEXTURE_HEAD, 'texture');
  const [magic, version, format, srgb, count] = new Uint32Array(file, 0, 5);
  check(magic === TEXTURE_MAGIC && version === VERSION && count > 0 && count <= MAX_MIPS &&
    TEXTURE_HEAD + count * MIP_RECORD <= file.byteLength &&
    (Object.values(BLOCKS) as number[]).includes(format), 'texture header');
  const table = new Uint32Array(file, TEXTURE_HEAD, count * 4);
  const mips = Array.from({ length: count }, (_, mip) => {
    const [width, height, offset, size] = table.subarray(mip * 4);
    return { width, height, data: new Uint8Array(file, offset, size) };
  });
  return { format: format as Blocks, srgb: srgb !== 0, mips };
}
