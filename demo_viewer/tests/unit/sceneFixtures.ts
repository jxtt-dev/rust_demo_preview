import * as THREE from 'three';
import type { AssetCatalog, AssetHandle, Bounds, ModelAsset } from '../../src/scene/assets.ts';
import type { EntityState, Snapshot, Vec3 } from '../../src/replay/types.ts';

export const wall = 2194854973;
export const player = 4108440852;
export const npc = 1784396605;
export const lock = 3518824735;

export const matrix = (x: number, y = 0, z = 0): THREE.Matrix4 => new THREE.Matrix4().makeTranslation(x, y, z);

/** One static test model with a box mesh. */
export function root(): THREE.Group {
  const group = new THREE.Group();
  group.add(new THREE.Mesh(new THREE.BoxGeometry(1, 2, 3), new THREE.MeshStandardMaterial()));
  return group;
}

export const model: ModelAsset = {
  url: 'models/synthetic.glb',
  bytes: 1,
  sha256: '0'.repeat(64),
  correction: 'none',
};

/** Bounds the fake asset provider reports for every model. */
export const bounds: Bounds = { min: [-2, 0, 0.5], max: [2, 2, 1.5] };

export const catalog: AssetCatalog = {
  version: 1,
  revision: 'synthetic',
  prefabRevision: 'synthetic',
  source: { url: 'https://example.test', revision: 'synthetic' },
  gradeTokens: { '1': 'wood', '2': 'stone' },
  skinTokens: { '10225': 'brutalist' },
  prefabs: {
    [wall]: { name: 'wall', path: 'assets/prefabs/building core/wall/wall.prefab', category: 'building', kind: 'none' },
    [player]: { name: 'player', path: 'assets/prefabs/player/player.prefab', category: 'player', kind: 'none' },
    [npc]: { name: 'bottest', path: 'assets/prefabs/npc/scientist/scientistnpc.prefab', category: 'excluded', kind: 'none' },
    [lock]: { name: 'lock.code', path: 'assets/prefabs/locks/keylock/lock.code.prefab', category: 'deployable', kind: 'lock' },
  },
  models: { wood: model, stone: model, brutalist: model },
  bindings: {
    [`${wall}:wood`]: { model: 'wood', match: 'template-match' },
    [`${wall}:stone`]: { model: 'stone', match: 'template-match' },
    [`${wall}:brutalist`]: { model: 'brutalist', match: 'template-match' },
    [`${lock}:default`]: { model: 'wood', match: 'prefab-path' },
  },
};

export function entity(key = '1:0', prefab = wall, position: Vec3 = [1, 2, 3]): EntityState {
  return {
    entity: key,
    components: {
      network: { prefabId: prefab, group: null },
      transform: { position, rotation: [0, 0, 0], space: 'world', positionSource: 'base-entity', rotationSource: 'base-entity', segment: 0, discontinuity: false },
      skin: { id: '0' },
      building: { grade: 1, modelId: '0', beingDemolished: false },
    },
  };
}

export function snapshot(entities: EntityState[]): Snapshot {
  return { tMs: 0, afterSeq: 0, entities, endpoints: [], chat: [], activity: [] };
}

export const tick = (): Promise<void> => new Promise(resolve => setImmediate(resolve));

/** Asset provider that hands out a fresh box scene per acquire and counts them. */
export class Assets {
  acquired: string[] = [];
  disposed = false;
  readonly usage = { models: 0, encodedBytes: 0, decodedBytes: 0 };
  async acquire(key: string): Promise<AssetHandle> {
    this.acquired.push(key);
    this.usage.models++;
    let released = false;
    return {
      scene: root(),
      model,
      bounds,
      levels: [{ error: 0, triangles: 1 }],
      release: () => {
        if (released) return;
        released = true;
        this.usage.models--;
      },
    };
  }
  dispose(): void {
    this.disposed = true;
  }
}
