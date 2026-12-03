import type * as THREE from 'three';
import { ConnectionLines } from './connectionLines.ts';
import { ConnectionRegistry, connectionEndpoints } from './connections.ts';
import type { ConnectionGeometry, ConnectionVisual } from './connections.ts';
import type { EntityState } from '../replay/types.ts';
import type { Pose } from './poses.ts';

/** The IO connection registry and the line buffer that draws it. */
export class ConnectionLayer {
  private readonly registry = new ConnectionRegistry();
  private list: ConnectionVisual[] = [];
  private endpointSet = new Set<string>();
  private readonly geometryByKey = new Map<string, ConnectionGeometry>();
  private readonly lines: ConnectionLines;

  constructor(parent: THREE.Group) {
    this.lines = new ConnectionLines(parent);
    this.lines.setEnabled(false);
  }

  get connections(): readonly ConnectionVisual[] { return this.list; }

  get geometry(): ReadonlyMap<string, ConnectionGeometry> { return this.geometryByKey; }

  get endpoints(): ReadonlySet<string> { return this.endpointSet; }

  has(entity: string): boolean { return this.registry.has(entity); }

  add(entity: string, row: EntityState): void { this.registry.add(entity, row); }

  remove(entity: string): void { this.registry.remove(entity); }

  clear(): void {
    this.registry.clear();
    this.list = [];
    this.endpointSet.clear();
    this.geometryByKey.clear();
  }

  /** Rebuild the public list and endpoint set from the registry. */
  rebuild(): void {
    this.list = [...this.registry.list()];
    this.endpointSet = connectionEndpoints(this.list);
  }

  /** Re-lay the lines only when the topology changed or a current/former
   * endpoint touched the recompute set. */
  relay(
    topologyDirty: boolean,
    recompute: ReadonlySet<string>,
    priorEndpoints: ReadonlySet<string>,
    matrices: ReadonlyMap<string, THREE.Matrix4>,
    poses: ReadonlyMap<string, Pose>,
    hasVisual: (key: string) => boolean,
  ): void {
    let needsLines = topologyDirty;
    if (!topologyDirty) {
      for (const key of recompute) {
        if (priorEndpoints.has(key) || this.endpointSet.has(key)) { needsLines = true; break; }
      }
    }
    if (topologyDirty) this.rebuild();
    if (needsLines) this.lay(matrices, poses, hasVisual);
  }

  /** Record each link's geometry availability and upload the line buffer. A
   * placed visual supplies its rendered matrix; a row with no visual falls back
   * to the resolved pose, such as an excluded prefab. */
  lay(matrices: ReadonlyMap<string, THREE.Matrix4>, poses: ReadonlyMap<string, Pose>, hasVisual: (key: string) => boolean): void {
    this.geometryByKey.clear();
    const placed = (key: string): boolean => matrices.has(key) || (!hasVisual(key) && poses.has(key));
    for (const link of this.list) {
      this.geometryByKey.set(link.key, placed(link.source) && placed(link.target) ? 'derived-entity-endpoints' : 'unavailable');
    }
    this.lines.set(this.list, matrices, poses, hasVisual);
  }

  setEnabled(show: boolean): void { this.lines.setEnabled(show); }

  dispose(parent: THREE.Group): void { this.lines.dispose(parent); }
}
