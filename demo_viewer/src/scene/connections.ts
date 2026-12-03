import type { EntityState, IOSlot, NullableVec3, NullableVec4 } from '../replay/types.ts';

/** One recorded IO slot observation that contributes to a connection. */
export type Observation = { owner: string; direction: 'input' | 'output'; origin: NullableVec3 | null; points: (NullableVec4 | null)[]; rawType: number | null; colour: number | null; thickness: number | null; inUse: boolean | null };

export interface ConnectionVisual {
  key: string; source: string; sourceSlot: number; target: string; targetSlot: number;
  /** Raw records, not geometry. Their point/origin space and fourth component are unverified. */
  observations: Observation[];
}

/** Render state: whether both endpoints have a resolved pose. */
export type ConnectionGeometry = 'derived-entity-endpoints' | 'unavailable';

// One connection per directed IO key, built incrementally from each row's IO observations.
export class ConnectionRegistry {
  private byKey = new Map<string, ConnectionVisual>();
  private contributors = new Map<string, Set<string>>();
  private byEntity = new Map<string, Map<string, Observation[]>>();

  has(entity: string): boolean { return this.byEntity.has(entity); }

  /** The current connections. Treat the rows as read-only: the registry owns them. */
  list(): readonly ConnectionVisual[] { return [...this.byKey.values()]; }

  clear(): void { this.byKey.clear(); this.contributors.clear(); this.byEntity.clear(); }

  // Register one row's IO observations.
  add(entity: string, row: EntityState): void {
    const contributions = new Map<string, Observation[]>();
    for (const direction of ['input', 'output'] as const) {
      const slots: IOSlot[] = row.components.io?.[direction === 'input' ? 'inputs' : 'outputs'] ?? [];
      for (const slot of slots) {
        if (!slot.connectedEntity || slot.connectedToSlot === null || slot.connectedToSlot < 0) continue;
        const source = direction === 'output' ? row.entity : slot.connectedEntity;
        const target = direction === 'output' ? slot.connectedEntity : row.entity;
        const sourceSlot = direction === 'output' ? slot.slot : slot.connectedToSlot;
        const targetSlot = direction === 'output' ? slot.connectedToSlot : slot.slot;
        const key = `${source}/${sourceSlot}>${target}/${targetSlot}`;
        const observation: Observation = { owner: row.entity, direction, origin: slot.origin, points: slot.points, rawType: slot.rawType, colour: slot.colour, thickness: slot.thickness, inUse: slot.inUse };
        let list = contributions.get(key);
        if (!list) { list = []; contributions.set(key, list); }
        list.push(observation);
        let connection = this.byKey.get(key);
        if (!connection) {
          connection = { key, source, sourceSlot, target, targetSlot, observations: [] };
          this.byKey.set(key, connection);
        }
        connection.observations.push(observation);
        let contributors = this.contributors.get(key);
        if (!contributors) { contributors = new Set(); this.contributors.set(key, contributors); }
        contributors.add(entity);
      }
    }
    if (contributions.size) this.byEntity.set(entity, contributions);
    else this.byEntity.delete(entity);
  }

  remove(entity: string): void {
    const contributions = this.byEntity.get(entity);
    if (!contributions) return;
    for (const [key, observations] of contributions) {
      const connection = this.byKey.get(key);
      if (connection) for (const observation of observations) {
        const index = connection.observations.indexOf(observation);
        if (index >= 0) connection.observations.splice(index, 1);
      }
      const contributors = this.contributors.get(key);
      if (!contributors) continue;
      contributors.delete(entity);
      if (contributors.size === 0) { this.byKey.delete(key); this.contributors.delete(key); }
    }
    this.byEntity.delete(entity);
  }
}

// Entities at either end of any connection.
export function connectionEndpoints(connections: readonly ConnectionVisual[]): Set<string> {
  const endpoints = new Set<string>();
  for (const link of connections) { endpoints.add(link.source); endpoints.add(link.target); }
  return endpoints;
}
