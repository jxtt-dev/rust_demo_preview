import type { EntryIndex, Manifest, PlayerCatalog, TimelineEntryIndex } from './types.ts';
import { id, i32, integer, list, literal, nKey, nText, nullable, object, requireValue, safe, text, u32, validatePath, vector } from './checks.ts';
import {
  CHUNK_SPAN_MS,
  CHUNK_TARGET_BYTES,
  CHECKPOINT_INTERVAL_MS,
  MAX_ACTIVE_ENTITIES,
  MAX_COLLECTION,
  MAX_DURATION_MS,
  MAX_ENTRIES,
  MAX_ENTRY_BYTES,
  MAX_INPUT_BYTES,
  MAX_MANIFEST_BYTES,
  MAX_RECORD_BYTES,
  MAX_TOTAL_ENTRY_BYTES,
} from './limits.ts';

const playerObservation = object({ tMs: safe, seq: safe, entity: nKey, name: nText });
export function validatePlayers(value: unknown): asserts value is PlayerCatalog {
  object({ players: list(object({ steamId: id(), observations: list(playerObservation) })) })(value);
  let previous = -1n;
  for (const player of (value as PlayerCatalog).players) {
    const numeric = BigInt(player.steamId);
    requireValue(numeric > previous, 'Player IDs are not sorted and unique');
    previous = numeric;
    let seq = -1;
    for (const observation of player.observations) {
      requireValue(observation.seq > seq, 'Player observations are not sorted by seq');
      seq = observation.seq;
    }
  }
}
const entry = object({ path: validatePath, bytes: integer(1, MAX_ENTRY_BYTES), records: integer(0, MAX_COLLECTION) });
const decorPlacement = object({ prefabId: u32, position: vector(3), rotation: vector(3), scale: vector(3) });
const timelineFields = { path: validatePath, bytes: integer(1, MAX_ENTRY_BYTES), records: integer(1, MAX_COLLECTION), firstTMs: safe, lastTMs: safe, firstSeq: safe, lastSeq: safe };
const timeline = object(timelineFields);
/**
 * Validate the manifest contract. `manifestBytes` is the declared decoded size
 * of the `manifest.json` ZIP entry; the archive reader passes it so the 64 GiB
 * total counts the entry, as the Rust reader does.
 */
export function validateManifest(value: unknown, manifestBytes = 0): asserts value is Manifest {
  requireValue(Number.isSafeInteger(manifestBytes) && manifestBytes >= 0 && manifestBytes <= MAX_MANIFEST_BYTES, 'Invalid manifest byte size');
  object({
    format: literal('rustreplay'), version: literal(1),
    producer: object({ version: text, schemaRevision: text, prefabCatalogRevision: nText, itemCatalogRevision: nText }),
    inputBytes: integer(0, MAX_INPUT_BYTES), durationMs: integer(0, MAX_DURATION_MS),
    timing: object({ method: literal('recorded-packet-ms'), addedDelayMs: literal(0), gameDelay: literal('unverified') }),
    coordinates: object({ space: literal('unity-native'), units: literal('metres'), axes: literal('x-right-y-up-z-forward'), handedness: literal('left'), rotationRepresentation: literal('native-xyz'), rotationUnits: literal('unverified'), rotationOrder: literal('unverified') }),
    demo: object({ version: literal(3), recorderId: nullable(id()), recordedAtRaw: nText, recordedAtIso: nText }),
    map: object({ name: nText, sizeMetres: nullable(u32), seed: nullable(u32), checksum: nText }),
    events: list(timeline), checkpoints: list(object({ tMs: safe, afterSeq: integer(-1), entities: integer(0, MAX_ACTIVE_ENTITIES), entries: list(entry) })),
    aux: object({ players: entry, chat: list(timeline), stats: list(timeline), activity: list(timeline) }),
    terrain: nullable(object({ metadata: entry, heights: entry, surface: entry })),
    decor: list(decorPlacement),
    requiredAssets: list(object({ prefabId: u32, grade: nullable(i32), skinId: nullable(id()), modelId: nullable(id()) })),
    coverage: object({ packets: list(object({ rawType: integer(0, 255), count: safe, status: literal('supported', 'partial', 'unknown') })), unknownPrefabIds: list(u32), unsupportedFields: list(text), gaps: list(object({ kind: literal('healthSentinel', 'parentLocalSpace', 'metabolism', 'tickParent', 'positionWithParent', 'ownershipMissing', 'recorderBinding', 'inventoryBinding', 'inventoryConflict', 'decodeFailure'), fromMs: safe, toMs: safe, detail: text })), warnings: list(text) }),
  })(value);
  const m = value as Manifest;
  requireValue(m.terrain !== null || m.coverage.warnings.length > 0, 'Missing terrain requires a coverage warning');
  requireValue(m.demo.recordedAtIso === null || m.demo.recordedAtRaw !== null, 'recordedAtIso requires recordedAtRaw');
  if (m.map.checksum !== null) requireValue(/^[a-z0-9-]+:[a-f0-9]+$/.test(m.map.checksum), 'Invalid map checksum');
  const seen = new Set(['manifest.json']);
  let bytes = manifestBytes;
  const add = (item: EntryIndex, expected: string) => {
    requireValue(item.path === expected && !seen.has(item.path), `Invalid or duplicate entry role: ${item.path}`);
    seen.add(item.path);
    requireValue(seen.size <= MAX_ENTRIES, 'Too many archive entries');
    bytes += item.bytes;
    requireValue(bytes <= MAX_TOTAL_ENTRY_BYTES, 'Archive decoded byte budget exceeded');
  };
  const indexes = (items: TimelineEntryIndex[], prefix: string, contiguous: boolean) => {
    let seq = -1, time = 0;
    items.forEach((item, i) => {
      add(item, `${prefix}/${String(i).padStart(6, '0')}.jsonl`);
      requireValue(item.firstTMs >= time && item.lastTMs >= item.firstTMs && item.lastTMs <= m.durationMs && item.lastTMs - item.firstTMs <= CHUNK_SPAN_MS, 'Invalid timeline time index');
      requireValue(item.firstSeq > seq && item.lastSeq >= item.firstSeq && (!contiguous || (item.firstSeq === seq + 1 && item.records === item.lastSeq - item.firstSeq + 1)) && item.records <= item.lastSeq - item.firstSeq + 1, 'Invalid timeline sequence index');
      requireValue(item.records !== 1 || (item.firstTMs === item.lastTMs && item.firstSeq === item.lastSeq), 'Single-record chunk requires equal time and sequence endpoints');
      requireValue(item.bytes <= CHUNK_TARGET_BYTES || (item.records === 1 && item.bytes <= MAX_RECORD_BYTES + 1), 'Invalid chunk byte target');
      time = item.lastTMs;
      seq = item.lastSeq;
    });
  };
  indexes(m.events, 'events', true);
  indexes(m.aux.chat, 'aux/chat', false);
  indexes(m.aux.stats, 'aux/stats', false);
  indexes(m.aux.activity, 'aux/activity', true);
  const finalSeq = m.events.at(-1)?.lastSeq ?? -1;
  for (const log of [m.aux.chat, m.aux.stats]) requireValue((log.at(-1)?.lastSeq ?? -1) <= finalSeq, 'Aux cursor exceeds events');
  requireValue(m.checkpoints.length === Math.floor(m.durationMs / CHECKPOINT_INTERVAL_MS) + 1, 'Missing checkpoint interval');
  let previousCursor = -1;
  m.checkpoints.forEach((cp, i) => {
    requireValue(cp.tMs === i * CHECKPOINT_INTERVAL_MS && cp.afterSeq >= previousCursor && cp.afterSeq <= finalSeq, 'Invalid checkpoint cursor/time');
    if (i === 0) requireValue(cp.afterSeq === -1 && cp.entities === 0 && cp.entries.length === 0, 'Invalid initial checkpoint');
    else {
      requireValue(cp.afterSeq !== -1 || cp.entities === 0, 'Before-events state must be empty');
      for (const chunk of m.events) {
        if (chunk.lastTMs <= cp.tMs) requireValue(cp.afterSeq >= chunk.lastSeq, 'Checkpoint omits earlier events');
        if (chunk.firstTMs > cp.tMs) requireValue(cp.afterSeq < chunk.firstSeq, 'Checkpoint includes future events');
        if (chunk.firstTMs <= cp.tMs) requireValue(cp.afterSeq >= chunk.firstSeq, 'Checkpoint omits known first event');
        if (chunk.lastTMs > cp.tMs) requireValue(cp.afterSeq < chunk.lastSeq, 'Checkpoint includes known future last event');
      }
    }
    let records = 0;
    cp.entries.forEach((shard, j) => {
      add(shard, `checkpoints/${String(i).padStart(6, '0')}/${String(j).padStart(6, '0')}.jsonl`);
      requireValue(shard.records > 0 && (shard.bytes <= CHUNK_TARGET_BYTES || (shard.records === 1 && shard.bytes <= MAX_RECORD_BYTES + 1)), 'Invalid checkpoint shard');
      records += shard.records;
    });
    requireValue(records === cp.entities && (cp.entities !== 0 || cp.entries.length === 0), 'Checkpoint entity count mismatch');
    previousCursor = cp.afterSeq;
  });
  add(m.aux.players, 'aux/players.json');
  if (m.terrain) {
    requireValue(m.terrain.metadata.bytes <= MAX_RECORD_BYTES, 'Invalid terrain metadata byte size');
    add(m.terrain.metadata, 'terrain/metadata.json');
    add(m.terrain.heights, 'terrain/heights.bin');
    add(m.terrain.surface, 'terrain/surface.png');
    requireValue(m.terrain.metadata.records === 1 && m.terrain.heights.records === 0 && m.terrain.surface.records === 0, 'Invalid terrain record counts');
  }
  const unique = (items: unknown[]) => requireValue(new Set(items.map(x => JSON.stringify(x))).size === items.length, 'Duplicate catalog value');
  unique(m.requiredAssets.map(asset => [asset.prefabId, asset.grade, asset.skinId, asset.modelId]));
  unique(m.coverage.unknownPrefabIds);
  let raw = -1;
  for (const packet of m.coverage.packets) {
    requireValue(packet.rawType > raw, 'Packet coverage must be sorted and unique');
    raw = packet.rawType;
  }
  for (const gap of m.coverage.gaps) requireValue(gap.fromMs <= gap.toMs && gap.toMs <= m.durationMs, 'Invalid coverage gap');
}
