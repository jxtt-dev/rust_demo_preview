import type { Vec3 } from './replay/types.ts';

/** Every render category the asset catalog assigns to a prefab. */
export const RENDER_CATEGORIES = ['building', 'deployable', 'player', 'vehicle', 'projectile', 'excluded', 'unknown'] as const;
export type RenderCategory = (typeof RENDER_CATEGORIES)[number];

/** Renderer-space position and category for a live scene visual. */
export interface SceneVisual {
  entity: string;
  category: RenderCategory | null;
  position: Vec3 | null;
}

/** View toggles shared by the UI store and the scene. */
export interface ViewToggles {
  clan: boolean;
  labels: boolean;
  viewLines: boolean;
  showWiresPipes: boolean;
  showPlayers: boolean;
  showBuildings: boolean;
  showDoors: boolean;
  showDeployables: boolean;
  showPrefabs: boolean;
  /** Show bases that stood before the recording from its first moment. */
  earlyBases: boolean;
  overlayPlayers: boolean;
  /** Draw far-away models with fewer triangles. */
  simplifyFar: boolean;
  /** Draw movements between two recorded positions. Off shows each recorded
   * position as soon as it arrives. */
  smoothMovement: boolean;
  terrainMesh: boolean;
  terrainWireframe: boolean;
  terrainTexture: boolean;
}

/** Player label toggles shared by the UI store and the scene. */
export interface PlayerLabelToggles {
  showPlayerLabels: boolean;
  playerGear: boolean;
  playerBelt: boolean;
}
