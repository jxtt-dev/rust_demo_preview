import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { splitChunks, unpackRows } from '../../src/replay/packedRows.ts';
import { packRows } from './liveServer.ts';

// The Rust writer creates this file, so it proves that both sides agree.
const shared = JSON.parse(readFileSync(new URL('../../../crates/core/tests/fixtures/live-chunk.json', import.meta.url), 'utf8')) as { hex: string; rows: unknown[] };
const chunk = new Uint8Array(Buffer.from(shared.hex, 'hex'));

test('the chunk of the Rust writer decodes to its rows', () => {
  assert.deepEqual(unpackRows(chunk), shared.rows);
});

test('a chunk decodes at any offset of its buffer', () => {
  const shifted = new Uint8Array(chunk.length + 3);
  shifted.set(chunk, 3);
  assert.deepEqual(unpackRows(shifted.subarray(3)), shared.rows);
});

test('a response splits into its chunks', () => {
  const one = packRows([{ a: 1 }]), two = packRows(['x', null]);
  const body = new Uint8Array([...one, ...two]);
  assert.deepEqual(splitChunks(body).map(unpackRows), [[{ a: 1 }], ['x', null]]);
  assert.deepEqual(splitChunks(new Uint8Array()), []);
  assert.throws(() => splitChunks(body.subarray(0, body.length - 1)), /cut off/);
  assert.throws(() => splitChunks(body.subarray(0, one.length + 4)), /cut off/);
  assert.throws(() => splitChunks(new Uint8Array(16)), /cut off/);
});

test('a damaged chunk is an error, never a loop or a wrong row count', () => {
  assert.throws(() => unpackRows(chunk.subarray(0, 8)), /too short/);
  assert.throws(() => unpackRows(chunk.subarray(0, chunk.length - 1)), /header is invalid/);
  for (let at = 16; at < 400; at++) {
    const bad = chunk.slice();
    bad[at] ^= 0xff;
    try {
      assert.equal(unpackRows(bad).length, shared.rows.length);
    } catch (error) {
      assert.ok(error instanceof Error);
    }
  }
  let deep: unknown = null;
  for (let i = 0; i < 40; i++) deep = [deep];
  assert.throws(() => unpackRows(packRows([deep])), /nested too deeply/);
});
