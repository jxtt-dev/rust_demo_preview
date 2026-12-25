import type { ConnectionGeometry, ConnectionVisual } from './connections.ts';
import type { EntityVisual } from './entityVisual.ts';

/** One warning row shown in the Info panel. `count` is set when the same code
 * and message were emitted for more than one entity. */
export interface SceneWarning { code: string; entity: string | null; message: string; count?: number }

/** Entities that currently report one warning text. */
interface Total { readonly code: string; readonly message: string; count: number; entity: string | null }

const ROTATION_INTERPRETATION = 'Visual rotations use degrees in YXZ order and an X-reflected renderer basis. The mesh Z negation is applied once at load; the original mesh bytes and pivots are unchanged.';
const IO_DERIVED = 'IO segments join rendered entity positions, not recorded wire geometry; a lock endpoint uses the host socket. The raw point/origin spaces remain unverified.';

const textKey = (code: string, message: string): string => `${code}\n${message}`;

/** Scene warning aggregator: per-entity warnings, the placement and rotation
 * counters, and the deduplicated list that the UI reads. */
export class SceneWarnings {
  private readonly byEntity = new Map<string, Total[]>();
  /** Every warning text in use, so the list does not walk all entities again. */
  private readonly totals = new Set<Total>();
  /** `totals` by message. Codes that share a message are rare. */
  private readonly byMessage = new Map<string, Total[]>();
  private unverifiedPlacements = 0;
  private derivedPlacements = 0;
  /** Keys whose model uses the recorded rotation. */
  private readonly rotated = new Set<string>();

  clear(): void {
    this.byEntity.clear();
    this.totals.clear();
    this.byMessage.clear();
    this.unverifiedPlacements = 0;
    this.derivedPlacements = 0;
    this.rotated.clear();
  }

  clearEntity(entity: string): void {
    const list = this.byEntity.get(entity);
    if (!list) return;
    this.byEntity.delete(entity);
    for (const total of list) {
      if (total.entity === entity) total.entity = null;
      this.countDown(total);
    }
  }

  private countDown(total: Total): void {
    if (--total.count > 0) return;
    this.totals.delete(total);
    const others = this.byMessage.get(total.message)?.filter(other => other !== total);
    if (others?.length) this.byMessage.set(total.message, others);
    else this.byMessage.delete(total.message);
  }

  /** Take back one warning of an entity. */
  remove(entity: string, code: string, message: string): void {
    const list = this.byEntity.get(entity);
    const at = list?.findIndex(total => total.code === code && total.message === message) ?? -1;
    if (!list || at < 0) return;
    const [total] = list.splice(at, 1);
    if (!list.length) this.byEntity.delete(entity);
    if (total.entity === entity) total.entity = null;
    this.countDown(total);
  }

  push(entity: string, code: string, message: string): void {
    let list = this.byEntity.get(entity);
    if (!list) {
      list = [];
      this.byEntity.set(entity, list);
    }
    // A full snapshot comes here once per building part, so no text is joined.
    const known = this.byMessage.get(message);
    let total = known?.find(other => other.code === code);
    if (!total) {
      total = { code, message, count: 0, entity };
      this.totals.add(total);
      if (known) known.push(total);
      else this.byMessage.set(message, [total]);
    }
    total.count++;
    list.push(total);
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

  /** The entity behind a warning that only one entity reports. */
  private reporter(total: Total): string | null {
    if (total.entity === null) {
      for (const [entity, list] of this.byEntity) if (list.includes(total)) { total.entity = entity; break; }
    }
    return total.entity;
  }

  /** Deduplicated warnings for the current scene state. */
  build(connections: readonly ConnectionVisual[], geometry: ReadonlyMap<string, ConnectionGeometry>): SceneWarning[] {
    const aggregated = new Map<string, SceneWarning>();
    const emit = (code: string, entity: string | null, message: string): void => {
      const key = textKey(code, message);
      const previous = aggregated.get(key);
      if (previous) {
        previous.count = (previous.count ?? 1) + 1;
        previous.entity = null;
        return;
      }
      aggregated.set(key, { code, entity, message, count: 1 });
    };
    for (const total of this.totals) {
      const { code, message, count } = total;
      const key = textKey(code, message);
      aggregated.set(key, { code, entity: count === 1 ? this.reporter(total) : null, message, count });
    }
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
