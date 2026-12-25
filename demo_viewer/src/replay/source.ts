// The timeline that the engine plays, independent of where it comes from.

import type { LiveListener } from './liveArchive.ts';
import type { LookCollector } from './looks.ts';
import type { ActivityEvent, EntityState, Manifest, PlayerCatalog, ReplayEvent, TerrainData, TimelineEntryIndex } from './types.ts';

/** Checkpoint rows as a change of the state at checkpoint `from`. Checkpoint 0
 * is the empty world, so a change from it holds every row. */
export interface CheckpointChange {
  from: number;
  changed: EntityState[];
  removed: string[];
}

/** Takes the events of a scan in their order. */
export interface EventReader {
  read(event: ReplayEvent): void;
  /** True when a patch of this entity matters. */
  watches(entity: string): boolean;
}

/** A `.rustreplay` archive, a `.rustpack` file, or a demo that the launcher
 * decodes right now. */
export interface ReplaySource {
  /** The entry lists of a live demo grow while it decodes. */
  readonly manifest: Manifest;
  readonly timingStats: { coldDecodes: number; decodeMs: number };
  /** Wait until the state at `tMs` can be built. Undefined when it already can. */
  waitFor(tMs: number, signal?: AbortSignal): Promise<void> | undefined;
  events(index: TimelineEntryIndex, signal?: AbortSignal): Promise<ReplayEvent[]>;
  /** Give the spawns of an entry, and the patches that `reader` watches, to
   * `reader`. This is several times faster than a full decode. The reader may
   * get more events. */
  scan(index: TimelineEntryIndex, reader: EventReader): Promise<void>;
  activity(index: TimelineEntryIndex, signal?: AbortSignal): Promise<ActivityEvent[]>;
  /** Rows of checkpoint `id`. The caller holds the state at checkpoint `base`. */
  checkpoint(id: number, signal?: AbortSignal, base?: number): Promise<CheckpointChange>;
  /** Decode an entry in the background; false when that was not needed. */
  prefetch(index: TimelineEntryIndex): boolean;
  /** Decode a checkpoint in the background; returns the number of new decodes. */
  prefetchCheckpoint(id: number): number;
  players(signal?: AbortSignal): Promise<PlayerCatalog>;
  terrain(signal?: AbortSignal): Promise<TerrainData | null>;
  close(): Promise<void>;
  /** Receives the look of every row that the source decodes. */
  looks?: LookCollector;
  /** Session id of a live demo, for a second worker of this page. */
  readonly session?: string | undefined;
  /** Report the parts of a live demo that arrive after its first frame. */
  listen?(listener: LiveListener): void;
  /** Settles when a live demo has reported its terrain, or after `maximumMs`. */
  terrainSettled?(maximumMs: number): Promise<void>;
}

/** A demo or pack file that the launcher's viewer server opens. */
export interface LiveDemoRef {
  /** File name for the page. */
  readonly name: string;
  /** Demo of the launcher's demo folder. */
  readonly demo?: string;
  /** Session that another worker of this page has opened. */
  readonly session?: string;
}

/** What the viewer can open: a file that the user picked, or a launcher demo. */
export type ReplayInput = File | LiveDemoRef;

/** True for everything but a `.rustreplay` file. */
export function isLiveInput(input: Blob | LiveDemoRef): input is ReplayInput {
  if (!(input instanceof Blob)) return true;
  return input instanceof File && /\.(dem|rustpack)$/i.test(input.name);
}
