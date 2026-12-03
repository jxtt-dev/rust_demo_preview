import type { ConnectionGeometry, ConnectionVisual } from './connections.ts';
import type { EntityVisual } from './entityVisual.ts';

/** One warning row shown in the Info panel. `count` is set when the same code
 * and message were emitted for more than one entity. */
export interface SceneWarning { code: string; entity: string | null; message: string; count?: number }

const ROTATION_INTERPRETATION = 'Visual rotations use degrees in YXZ order and an X-reflected renderer basis. The mesh Z negation is applied once at load; the original mesh bytes and pivots are unchanged.';
const IO_DERIVED = 'IO segments join rendered entity positions, not recorded wire geometry; a lock endpoint uses the host socket. The raw point/origin spaces remain unverified.';

/** Scene warning aggregator: per-entity warnings, the placement and rotation
 * counters, and the deduplicated list that the UI reads. */
export class SceneWarnings {
  private readonly byEntity = new Map<string, { code: string; message: string }[]>();
  private unverifiedPlacements = 0;
  private derivedPlacements = 0;
  /** Keys whose model uses the recorded rotation. */
  private readonly rotated = new Set<string>();

  clear(): void {
    this.byEntity.clear();
    this.unverifiedPlacements = 0;
    this.derivedPlacements = 0;
    this.rotated.clear();
  }

  clearEntity(entity: string): void {
    this.byEntity.delete(entity);
  }

  push(entity: string, code: string, message: string): void {
    let list = this.byEntity.get(entity);
    if (!list) {
      list = [];
      this.byEntity.set(entity, list);
    }
    list.push({ code, message });
  }

  /** Move the placement counters from the previous visual to its replacement. */
  trackPlacement(previous: EntityVisual | null, next: EntityVisual | null): void {
    if (previous?.placement === 'unverified-world') this.unverifiedPlacements--;
    else if (previous?.placement === 'derived-parent') this.derivedPlacements--;
    if (next?.placement === 'unverified-world') this.unverifiedPlacements++;
    else if (next?.placement === 'derived-parent') this.derivedPlacements++;
  }

  /** Record whether a visual uses the recorded rotation. */
  trackRotation(key: string, rotations: boolean): void {
    if (rotations) this.rotated.add(key);
    else this.rotated.delete(key);
  }

  forgetRotation(key: string): void {
    this.rotated.delete(key);
  }

  /** Deduplicated warnings for the current scene state. */
  build(connections: readonly ConnectionVisual[], geometry: ReadonlyMap<string, ConnectionGeometry>): SceneWarning[] {
    const aggregated = new Map<string, SceneWarning>();
    const emit = (code: string, entity: string | null, message: string): void => {
      const key = JSON.stringify([code, message]);
      const previous = aggregated.get(key);
      if (previous) {
        previous.count = (previous.count ?? 1) + 1;
        previous.entity = null;
        return;
      }
      aggregated.set(key, { code, entity, message, count: 1 });
    };
    for (const [entity, list] of this.byEntity) for (const warning of list) emit(warning.code, entity, warning.message);
    if (this.rotated.size > 0) emit('rotation-interpretation', null, ROTATION_INTERPRETATION);
    if (this.unverifiedPlacements) emit('placement-space', null, `${this.unverifiedPlacements} entities use an unverified coordinate space. They are drawn at their recorded coordinates as labelled reference placement, not as exact world placement.`);
    if (this.derivedPlacements) emit('placement-derived', null, `${this.derivedPlacements} entities use placement folded from their parent chain (locks use the host socket). They are drawn as labelled derived placement, not as exact world placement.`);
    if (connections.length) emit('derived-io', null, IO_DERIVED);
    for (const link of connections) if (geometry.get(link.key) === 'unavailable') {
      emit('io-placement', link.source, `IO connection line ${link.source}/${link.sourceSlot} -> ${link.target}/${link.targetSlot} is not drawn because an endpoint placement is unavailable.`);
    }
    return [...aggregated.values()];
  }
}
