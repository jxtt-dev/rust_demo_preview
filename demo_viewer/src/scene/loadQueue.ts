/** Order in which waiting models are fetched. Lower values go first. */
export const LOAD_PRIORITY = { shown: 0, decor: 1, ahead: 2, common: 3 } as const;
export type LoadPriority = (typeof LOAD_PRIORITY)[keyof typeof LOAD_PRIORITY];

interface Waiting { key: string; priority: LoadPriority; start: () => void }

/** Runs a limited number of tasks at once and starts the most urgent waiting
 * task next. The browser would run them in the order of their requests, so a
 * model that is on screen would wait behind models that are only loaded ahead. */
export class LoadQueue {
  private readonly limit: number;
  private readonly waiting: Waiting[] = [];
  private running = 0;

  constructor(limit: number) { this.limit = limit; }

  async run<T>(key: string, priority: LoadPriority, task: () => Promise<T>): Promise<T> {
    if (this.running >= this.limit) await new Promise<void>(start => { this.waiting.push({ key, priority, start }); });
    else this.running++;
    try {
      return await task();
    } finally {
      // The next task takes over this one's place.
      const next = this.takeFirst();
      if (next) next.start();
      else this.running--;
    }
  }

  /** Make a waiting task at least this urgent. */
  raise(key: string, priority: LoadPriority): void {
    for (const entry of this.waiting) if (entry.key === key && entry.priority > priority) entry.priority = priority;
  }

  private takeFirst(): Waiting | undefined {
    let best = 0;
    for (let i = 1; i < this.waiting.length; i++) if (this.waiting[i].priority < this.waiting[best].priority) best = i;
    return this.waiting.splice(best, 1)[0];
  }
}
