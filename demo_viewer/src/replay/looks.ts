import type { EntityLook } from './types.ts';

/** Fields of a row that select its model. */
interface LookFields {
  network?: { prefabId: number | null };
  building?: { grade: number | null };
  skin?: { id: string };
}

/** Collects the different looks among decoded rows. Decoding a large state takes
 * a while, and the page can fetch models in that time. */
export class LookCollector {
  private readonly seen = new Set<string>();
  private readonly send: (looks: EntityLook[]) => void;
  private fresh: EntityLook[] = [];

  constructor(send: (looks: EntityLook[]) => void) { this.send = send; }

  add(components: LookFields): void {
    const prefabId = components.network?.prefabId;
    if (prefabId === null || prefabId === undefined) return;
    const grade = components.building?.grade ?? null, skin = components.skin?.id ?? '0';
    const key = `${prefabId}|${grade}|${skin}`;
    if (this.seen.has(key)) return;
    this.seen.add(key);
    this.fresh.push([prefabId, grade, skin]);
  }

  /** Send the looks that are new since the last call. */
  flush(): void {
    if (!this.fresh.length) return;
    this.send(this.fresh);
    this.fresh = [];
  }
}
