import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { parseJson, validatePath } from '../../src/replay/checks.ts';
import { validateManifest } from '../../src/replay/manifestValidation.ts';
import * as limits from '../../src/replay/limits.ts';
import type { Manifest, TimelineEntryIndex } from '../../src/replay/types.ts';
import { fixture } from './conformance.ts';

/** Evaluate the integer/float expression of one `limits.rs` constant. */
function evaluate(expression: string): number {
  const tokens = expression.replace(/_/g, '').match(/\d+(?:\.\d+)?(?:e[+-]?\d+)?|<<|\*|\+|-|\(|\)/gi) ?? [];
  let index = 0;
  const primary = (): number => {
    const token = tokens[index++];
    if (token === '(') {
      const value = sum();
      index++;
      return value;
    }
    if (token === '-') return -primary();
    return Number(token);
  };
  const shift = (): number => {
    let value = primary();
    while (tokens[index] === '<<') {
      index++;
      value = value * 2 ** primary();
    }
    return value;
  };
  const product = (): number => {
    let value = shift();
    while (tokens[index] === '*') {
      index++;
      value *= shift();
    }
    return value;
  };
  const sum = (): number => {
    let value = product();
    while (tokens[index] === '+' || tokens[index] === '-') {
      const add = tokens[index++] === '+';
      const right = product();
      value = add ? value + right : value - right;
    }
    return value;
  };
  return sum();
}

/** Every viewer limit that mirrors a `limits.rs` constant. */
const MIRROR: [string, number][] = [
  ['MAX_INPUT_BYTES', limits.MAX_INPUT_BYTES],
  ['MAX_DURATION_MS', limits.MAX_DURATION_MS],
  ['MAX_SAFE_INTEGER', limits.MAX_SAFE_INTEGER],
  ['MAX_RECORD_BYTES', limits.MAX_RECORD_BYTES],
  ['MAX_ENTRY_BYTES', limits.MAX_ENTRY_BYTES],
  ['MAX_PLAYER_CATALOG_BYTES', limits.MAX_PLAYER_CATALOG_BYTES],
  ['MAX_TERRAIN_SURFACE', limits.MAX_TERRAIN_SURFACE],
  ['MAX_TERRAIN_HEIGHT_SIDE', limits.MAX_TERRAIN_HEIGHT_SIDE],
  ['MAX_MANIFEST_BYTES', limits.MAX_MANIFEST_BYTES],
  ['MAX_ARCHIVE_BYTES', limits.MAX_ARCHIVE_BYTES],
  ['MAX_TOTAL_ENTRY_BYTES', limits.MAX_TOTAL_ENTRY_BYTES],
  ['MAX_ENTRIES', limits.MAX_ENTRIES],
  ['MAX_COLLECTION', limits.MAX_COLLECTION],
  ['MAX_ACTIVE_ENTITIES', limits.MAX_ACTIVE_ENTITIES],
  ['MAX_STRING_BYTES', limits.MAX_STRING_BYTES],
  ['MAX_DEPTH', limits.MAX_DEPTH],
  ['CHUNK_TARGET_BYTES', limits.CHUNK_TARGET_BYTES],
  ['CHUNK_SPAN_MS', limits.CHUNK_SPAN_MS],
  ['CHECKPOINT_INTERVAL_MS', limits.CHECKPOINT_INTERVAL_MS],
  ['MAX_ENTRY_PATH_BYTES', limits.MAX_ENTRY_PATH_BYTES],
];

test('every viewer limit equals its crates/core/src/limits.rs constant', async () => {
  const source = await readFile(new URL('../../../crates/core/src/limits.rs', import.meta.url), 'utf8');
  for (const [name, expected] of MIRROR) {
    const match = new RegExp(`const ${name}: [^=]+ = ([^;]+);`).exec(source);
    assert.ok(match, `${name} must exist in limits.rs`);
    assert.equal(evaluate(match[1]), expected, name);
  }
});

test('JSON container depth accepts 32 levels and rejects 33', () => {
  const nested = (depth: number): string => '['.repeat(depth) + '0' + ']'.repeat(depth);
  assert.doesNotThrow(() => parseJson(new TextEncoder().encode(nested(limits.MAX_DEPTH))));
  assert.throws(() => parseJson(new TextEncoder().encode(nested(limits.MAX_DEPTH + 1))), /JSON nesting limit/);
});

test('JSON collection size accepts 100,000 members and rejects 100,001', () => {
  const array = (members: number): Uint8Array => new TextEncoder().encode(`[${Array(members).fill('0').join(',')}]`);
  assert.doesNotThrow(() => parseJson(array(limits.MAX_COLLECTION)));
  assert.throws(() => parseJson(array(limits.MAX_COLLECTION + 1)), /JSON collection limit/);
});

test('entry paths accept 128 bytes and reject 129', () => {
  validatePath('a'.repeat(limits.MAX_ENTRY_PATH_BYTES));
  assert.throws(() => validatePath('a'.repeat(limits.MAX_ENTRY_PATH_BYTES + 1)), /Unsafe archive path/);
});

test('text values accept 65,536 bytes and reject 65,537', () => {
  const string = (bytes: number): Uint8Array => new TextEncoder().encode(JSON.stringify('a'.repeat(bytes)));
  assert.doesNotThrow(() => parseJson(string(limits.MAX_STRING_BYTES)));
  assert.throws(() => parseJson(string(limits.MAX_STRING_BYTES + 1)), /Invalid text/);
});

function manifestWithChat(count: number, bytes: number): Manifest {
  const manifest = structuredClone(fixture.manifest);
  const chat: TimelineEntryIndex[] = Array.from({ length: count }, (_, i) => ({
    path: `aux/chat/${String(i).padStart(6, '0')}.jsonl`, bytes, records: 1, firstTMs: 0, lastTMs: 0, firstSeq: i, lastSeq: i,
  }));
  manifest.aux.chat = chat;
  return manifest;
}

/** Fixture with `count` checkpoint shards in the second checkpoint. */
function manifestWithShards(count: number): Manifest {
  const manifest = structuredClone(fixture.manifest);
  const checkpoint = manifest.checkpoints[1];
  checkpoint.afterSeq = fixture.manifest.events.at(-1)!.firstSeq;
  checkpoint.entities = count;
  checkpoint.entries = Array.from({ length: count }, (_, i) => ({
    path: `checkpoints/000001/${String(i).padStart(6, '0')}.jsonl`, bytes: 1, records: 1,
  }));
  return manifest;
}

/** Fixture whose second checkpoint declares `count` entities in full shards. */
function manifestWithEntities(count: number): Manifest {
  const manifest = structuredClone(fixture.manifest);
  const checkpoint = manifest.checkpoints[1];
  checkpoint.afterSeq = fixture.manifest.events.at(-1)!.firstSeq;
  checkpoint.entities = count;
  checkpoint.entries = [];
  for (let left = count; left > 0; left -= limits.MAX_COLLECTION) {
    const index = String(checkpoint.entries.length).padStart(6, '0');
    checkpoint.entries.push({
      path: `checkpoints/000001/${index}.jsonl`, bytes: 1, records: Math.min(left, limits.MAX_COLLECTION),
    });
  }
  return manifest;
}

test('a checkpoint accepts 300,000 entities and rejects 300,001', () => {
  validateManifest(manifestWithEntities(limits.MAX_ACTIVE_ENTITIES), 0);
  assert.throws(() => validateManifest(manifestWithEntities(limits.MAX_ACTIVE_ENTITIES + 1), 0), /Invalid integer: 300001/);
});

test('terrain metadata accepts 16 MiB and rejects one byte more', () => {
  const manifest = structuredClone(fixture.manifest);
  manifest.terrain = {
    metadata: { path: 'terrain/metadata.json', bytes: limits.MAX_RECORD_BYTES, records: 1 },
    heights: { path: 'terrain/heights.bin', bytes: 1, records: 0 },
    surface: { path: 'terrain/surface.png', bytes: 1, records: 0 },
  };
  validateManifest(manifest, 0);
  manifest.terrain.metadata.bytes = limits.MAX_RECORD_BYTES + 1;
  assert.throws(() => validateManifest(manifest, 0), /Invalid terrain metadata byte size/);
});

test('the archive accepts 16,384 entries and rejects 16,385', () => {
  // manifest.json, players, and the fixture's timeline chunks.
  const { events, aux } = fixture.manifest;
  const FIXED_ENTRIES = 2 + events.length + aux.chat.length + aux.stats.length + aux.activity.length;
  validateManifest(manifestWithShards(limits.MAX_ENTRIES - FIXED_ENTRIES), 0);
  assert.throws(() => validateManifest(manifestWithShards(limits.MAX_ENTRIES - FIXED_ENTRIES + 1), 0), /Too many archive entries/);
});

test('one chunk accepts up to one record of MAX_RECORD_BYTES and rejects one byte more', () => {
  const manifest = structuredClone(fixture.manifest);
  manifest.aux.chat = [{ path: 'aux/chat/000000.jsonl', bytes: limits.MAX_RECORD_BYTES + 1, records: 1, firstTMs: 0, lastTMs: 0, firstSeq: 0, lastSeq: 0 }];
  validateManifest(manifest, 0);
  manifest.aux.chat[0].bytes = limits.MAX_RECORD_BYTES + 2;
  assert.throws(() => validateManifest(manifest, 0), /Invalid chunk byte target/);
});

test('the decoded byte total rejects an excess past 64 GiB', () => {
  // Each chat entry is one record, so the chunk target allows up to one record.
  const entries = Math.floor(limits.MAX_TOTAL_ENTRY_BYTES / (limits.MAX_RECORD_BYTES + 1)) + 1;
  assert.throws(() => validateManifest(manifestWithChat(entries, limits.MAX_RECORD_BYTES + 1), 0), /Archive decoded byte budget exceeded/);
});
