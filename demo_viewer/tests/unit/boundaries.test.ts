// Runs the boundary vectors shared with the Rust validator.
// crates/core/tests/fixtures/boundaries.json holds one case per rule.

import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { parseJson, text, validatePath } from '../../src/replay/checks.ts';
import { MAX_ENTRY_BYTES, MAX_MANIFEST_BYTES, MAX_RECORD_BYTES } from '../../src/replay/limits.ts';

interface BoundaryCase {
  kind: 'record' | 'entry' | 'manifest' | 'text' | 'path';
  name: string;
  input: string;
  accept: boolean;
  limit?: number;
}

interface BoundaryFixture {
  description: string;
  cases: BoundaryCase[];
}

const fixture: BoundaryFixture = JSON.parse(await readFile(new URL('../../../crates/core/tests/fixtures/boundaries.json', import.meta.url), 'utf8'));
const ENCODER = new TextEncoder();

function jsonLimit(kind: BoundaryCase['kind']): number {
  if (kind === 'record') return MAX_RECORD_BYTES;
  if (kind === 'entry') return MAX_ENTRY_BYTES;
  if (kind === 'manifest') return MAX_MANIFEST_BYTES;
  throw new Error(`unknown JSON boundary kind: ${kind}`);
}

function run(item: BoundaryCase): void {
  switch (item.kind) {
    case 'record':
    case 'entry':
    case 'manifest':
      parseJson(ENCODER.encode(item.input), item.limit ?? jsonLimit(item.kind));
      break;
    case 'text':
      text(item.input);
      break;
    case 'path':
      validatePath(item.input);
      break;
    default:
      throw new Error(`unknown boundary kind: ${String(item.kind)}`);
  }
}

test('the shared boundary vectors agree with the viewer validators', () => {
  assert.ok(fixture.cases.length > 0, fixture.description);
  for (const item of fixture.cases) {
    if (item.accept) assert.doesNotThrow(() => run(item), item.name);
    else assert.throws(() => run(item), Error, item.name);
  }
});

test('the record limit rejects one byte past the limit', () => {
  assert.throws(() => parseJson(new Uint8Array(MAX_RECORD_BYTES + 1), MAX_RECORD_BYTES), /JSON entry too large/);
});
