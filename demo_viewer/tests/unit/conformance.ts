// Shared test input for the viewer suites: the conformance fixture of
// crates/core/tests/fixtures/conformance.json plus builders that turn it into a
// real ZIP archive. tests/unit/*.test.ts use it; the file itself is not a test.

import { readFile } from 'node:fs/promises';
import { deflateRawSync } from 'node:zlib';
import { BlobWriter, Uint8ArrayReader, ZipWriter } from '@zip.js/zip.js';
import { applyEvent, emptyState } from '../../src/replay/reducer.ts';
import type {
  ActivityEvent,
  AdvanceDelta,
  EntityState,
  Manifest,
  PlayerCatalog,
  PoseEndpoint,
  ReplayEvent,
  Snapshot,
  TimelineEntryIndex,
} from '../../src/replay/types.ts';

/** Shape of the shared conformance fixture. */
export interface ConformanceExample {
  description: string;
  manifest: Manifest;
  events: ReplayEvent[];
  players: PlayerCatalog;
  checkpointRecords: Record<string, EntityState[]>;
  activity: ActivityEvent[];
  expected: { tMs: number; afterSeq: number; entities: EntityState[] }[];
}

export const fixture: ConformanceExample = JSON.parse(await readFile(new URL('../../../crates/core/tests/fixtures/conformance.json', import.meta.url), 'utf8'));
export const encode = (value: unknown): Uint8Array => new TextEncoder().encode(JSON.stringify(value));
export const jsonl = (values: unknown[]): Uint8Array => new TextEncoder().encode(values.map(value => JSON.stringify(value) + '\n').join(''));

export type Edit = (entries: Map<string, Uint8Array>, manifest: Manifest) => void;

/** Build a ZIP archive from the fixture, optionally edited, and return it as a Blob. */
export async function archiveBlob(edit?: Edit, zip64 = false, level = 0, overrun = false): Promise<Blob> {
  const manifest = structuredClone(fixture.manifest), entries = new Map<string, Uint8Array>();
  for (const item of manifest.events) entries.set(item.path, jsonl(fixture.events.filter(event => event.seq >= item.firstSeq && event.seq <= item.lastSeq)));
  for (const [path, rows] of Object.entries(fixture.checkpointRecords)) entries.set(path, jsonl(rows));
  entries.set(manifest.aux.players.path, encode(fixture.players));
  for (const item of manifest.aux.chat) entries.set(item.path, jsonl(fixture.events.filter(event => event.kind === 'chat.message' && event.seq >= item.firstSeq && event.seq <= item.lastSeq)));
  for (const item of manifest.aux.stats) entries.set(item.path, jsonl(fixture.events.filter(event => event.kind === 'stat.event' && event.seq >= item.firstSeq && event.seq <= item.lastSeq)));
  for (const item of manifest.aux.activity) entries.set(item.path, jsonl(fixture.activity.filter(row => row.seq >= item.firstSeq && row.seq <= item.lastSeq)));
  edit?.(entries, manifest);
  entries.set('manifest.json', encode(manifest));
  const writer = new ZipWriter(new BlobWriter(), { zip64, level, useWebWorkers: false, dataDescriptor: false });
  for (const [path, bytes] of entries) {
    if (overrun && path === manifest.events[0].path) {
      const actual = new Uint8Array(bytes.length + 1024);
      actual.set(bytes);
      actual.fill(32, bytes.length);
      await writer.add(path, new Uint8ArrayReader(deflateRawSync(actual)), { passThrough: true, compressionMethod: 8, uncompressedSize: bytes.length, crc32: 0 });
    } else await writer.add(path, new Uint8ArrayReader(bytes));
  }
  return writer.close();
}

export function applyDelta(local: Map<string, EntityState>, delta: AdvanceDelta): void {
  for (const row of delta.changed) local.set(row.entity, row);
  for (const key of delta.removed) local.delete(key);
}

/** Replace every event, chat, stat, activity and checkpoint entry with a new
 * timeline built from `events` and the optional activity rows. */
export function replaceTimeline(entries: Map<string, Uint8Array>, manifest: Manifest, events: ReplayEvent[], checkpointRows?: EntityState[], activity: ActivityEvent[] = []): void {
  for (const path of entries.keys()) if (['events/', 'aux/chat/', 'aux/stats/', 'aux/activity/'].some(prefix => path.startsWith(prefix))) entries.delete(path);
  function indexRows(rows: readonly { tMs: number; seq: number }[], prefix: string): TimelineEntryIndex[] {
    const groups: { tMs: number; seq: number }[][] = [];
    for (const event of rows) {
      let group = groups.at(-1);
      if (!group || event.tMs - group[0].tMs > 5000) {
        group = [];
        groups.push(group);
      }
      group.push(event);
    }
    return groups.map((group, i) => {
      const path = `${prefix}/${String(i).padStart(6, '0')}.jsonl`, bytes = jsonl(group);
      entries.set(path, bytes);
      return { path, bytes: bytes.length, records: group.length, firstTMs: group[0].tMs, lastTMs: group.at(-1)!.tMs, firstSeq: group[0].seq, lastSeq: group.at(-1)!.seq };
    });
  }
  manifest.events = indexRows(events, 'events');
  manifest.aux.chat = indexRows(events.filter(event => event.kind === 'chat.message'), 'aux/chat');
  manifest.aux.stats = indexRows(events.filter(event => event.kind === 'stat.event'), 'aux/stats');
  manifest.aux.activity = indexRows(activity, 'aux/activity');
  const state = emptyState();
  for (const event of events) if (event.tMs <= 30000) applyEvent(state, event);
  const rows = checkpointRows ?? [...state.entities.values()].sort((a, b) => a.entity < b.entity ? -1 : 1);
  const cp = manifest.checkpoints[1], path = 'checkpoints/000001/000000.jsonl', bytes = jsonl(rows);
  cp.afterSeq = state.afterSeq;
  cp.entities = rows.length;
  cp.entries = rows.length ? [{ path, bytes: bytes.length, records: rows.length }] : [];
  if (rows.length) entries.set(path, bytes);
  else entries.delete(path);
}

export function semantic(tMs: number, afterSeq: number, entities: EntityState[], chat: Snapshot['chat'], endpoints: PoseEndpoint[]) {
  return {
    tMs,
    afterSeq,
    entities: [...entities].sort((a, b) => a.entity < b.entity ? -1 : a.entity > b.entity ? 1 : 0),
    chat: chat.map(event => event.seq),
    endpoints: [...endpoints].sort((a, b) => a.entity.localeCompare(b.entity) || a.toMs - b.toMs),
  };
}
