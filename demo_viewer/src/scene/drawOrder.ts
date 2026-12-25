import type * as THREE from 'three';

/** Building parts overlap in the same plane, and the last surface drawn wins. The
 * renderer's own order follows object ids, so the picture would depend on which
 * model happened to load first. These orders follow what is drawn instead. */

/** A number that depends only on the text (32-bit FNV-1a). */
export function contentOrder(text: string): number {
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) hash = Math.imul(hash ^ text.charCodeAt(i), 0x01000193);
  return hash >>> 0;
}

/** Give a material or geometry its place in the draw order. */
export function setDrawOrder(target: { userData: Record<string, unknown> }, content: string): void {
  target.userData.drawOrder = contentOrder(content);
}

const orderOf = (target: { userData: Record<string, unknown> } | null): number => (target?.userData.drawOrder as number | undefined) ?? -1;

/** Every material has an id; the type declarations leave it out. */
const idOf = (material: THREE.Material): number => (material as THREE.Material & { id: number }).id;

type Item = Pick<THREE.RenderItem, 'groupOrder' | 'renderOrder' | 'z' | 'id' | 'material' | 'geometry'>;

/** Opaque surfaces: grouped by material, then from front to back. */
export function compareOpaque(a: Item, b: Item): number {
  return a.groupOrder - b.groupOrder || a.renderOrder - b.renderOrder ||
    (a.material === b.material ? 0 : orderOf(a.material) - orderOf(b.material) || idOf(a.material) - idOf(b.material)) ||
    a.z - b.z || orderOf(a.geometry) - orderOf(b.geometry) || a.id - b.id;
}

/** Blended surfaces: from back to front. */
export function compareBlended(a: Item, b: Item): number {
  return a.groupOrder - b.groupOrder || a.renderOrder - b.renderOrder || b.z - a.z || orderOf(a.geometry) - orderOf(b.geometry) || a.id - b.id;
}
