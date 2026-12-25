import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { ReplayArchive } from '../../src/replay/archive.ts';
import { ReplayEngine } from '../../src/replay/engine.ts';
import { LiveArchive } from '../../src/replay/liveArchive.ts';
import { fileSource, PackedFile, unpackEvents, unpackHeights } from '../../src/replay/packedFile.ts';
import type { ReplaySource } from '../../src/replay/source.ts';
import type { ReplayEvent } from '../../src/replay/types.ts';
import { LiveServer, SESSION } from './liveServer.ts';

const bytesOf = (name: string): Uint8Array<ArrayBuffer> => new Uint8Array(readFileSync(new URL(`../../../crates/core/tests/fixtures/${name}`, import.meta.url)));
/** One demo in both formats, written by the Rust exporter. */
const pack = bytesOf('small.rustpack'), replay = bytesOf('small.rustreplay');
const file = (bytes: Uint8Array<ArrayBuffer>, name = 'small.rustpack'): File => new File([bytes], name);

/** Every event; a pack file keeps the source of chat rows only. */
async function allEvents(source: ReplaySource): Promise<ReplayEvent[]> {
  const chunks = await Promise.all(source.manifest.events.map(index => source.events(index)));
  return chunks.flat().map(event => {
    const row = { ...event };
    if (row.kind !== 'chat.message') delete row.source;
    return row;
  });
}

async function sameReplay(packed: LiveArchive): Promise<void> {
  const archive = await ReplayArchive.open(new Blob([replay]));
  await packed.waitFor(archive.manifest.durationMs);
  assert.ok(archive.manifest.events.length > 5 && archive.manifest.checkpoints.length === 3);
  assert.deepEqual(await allEvents(packed), await allEvents(archive));
  assert.deepEqual(await packed.players(), await archive.players());
  const a = new ReplayEngine(archive), b = new ReplayEngine(packed);
  for (const target of [0, 64_000, 30_000, 29_999, 31_500, 100, 60_000, 65_000]) assert.deepEqual(await b.seek(target), await a.seek(target), `state at ${target}`);
  await archive.close();
  await packed.close();
}

test('a picked pack file plays like the exported archive', async () => {
  const packed = await LiveArchive.open(file(pack), undefined, () => Promise.reject(new Error('needs no launcher')));
  assert.equal(packed.session, undefined);
  await sameReplay(packed);
});

test('a served pack file plays like the exported archive, without its original', async () => {
  const live = new LiveServer(), ranges: [number, number][] = [];
  live.send({ type: 'file', bytes: pack.length });
  const packed = await LiveArchive.open({ name: 'small.rustpack', demo: 'small.rustpack' }, undefined, (path, init) => {
    const range = /\/file\?from=(\d+)&to=(\d+)$/.exec(path);
    if (!range) return live.fetch(path, init);
    ranges.push([Number(range[1]), Number(range[2])]);
    return Promise.resolve(new Response(pack.slice(Number(range[1]), Number(range[2]))));
  });
  assert.equal(packed.session, SESSION);
  await sameReplay(packed);
  const index = JSON.parse(new TextDecoder().decode(await gunzip(pack))) as { original: { segments: { blocks: [number, number, number][] }[] } };
  const original = index.original.segments.flatMap(segment => segment.blocks);
  assert.ok(original.length > 0);
  for (const [at, stored] of original) assert.ok(ranges.every(([from, to]) => to <= at || from >= at + stored), 'read the original section');
  assert.equal(live.streamClosed, true);
});

async function gunzip(bytes: Uint8Array<ArrayBuffer>): Promise<ArrayBuffer> {
  const footer = new DataView(bytes.buffer, bytes.length - 24), at = Number(footer.getBigUint64(0, true));
  return new Response(new Blob([bytes.slice(at, at + footer.getUint32(8, true))]).stream().pipeThrough(new DecompressionStream('gzip'))).arrayBuffer();
}

/** The file with another index. */
async function withIndex(change: (index: { view: { version: number; events: number[][] } | null }) => void): Promise<Uint8Array<ArrayBuffer>> {
  const index = JSON.parse(new TextDecoder().decode(await gunzip(pack))) as Parameters<typeof change>[0];
  change(index);
  const raw = new TextEncoder().encode(JSON.stringify(index));
  const stored = new Uint8Array(await new Response(new Blob([raw]).stream().pipeThrough(new CompressionStream('gzip'))).arrayBuffer());
  const footer = new DataView(pack.slice(-24).buffer), at = Number(footer.getBigUint64(0, true));
  footer.setUint32(8, stored.length, true);
  footer.setUint32(12, raw.length, true);
  return new Uint8Array(await new Blob([pack.slice(0, at), stored, footer]).arrayBuffer());
}

test('a wrong pack file gives a clear message', async () => {
  const open = (bytes: Uint8Array<ArrayBuffer>): Promise<PackedFile> => PackedFile.open(fileSource(new Blob([bytes])));
  const version = pack.slice();
  version[8] = 9;
  await assert.rejects(open(new Uint8Array(0)), /not a \.rustpack file/);
  await assert.rejects(open(replay), /not a \.rustpack file/);
  await assert.rejects(open(version), /newer Rust Demo Preview/);
  await assert.rejects(open(pack.slice(0, -1)), /incomplete/);
  await assert.rejects(open(pack.slice(0, 20)), /incomplete/);
  await assert.rejects(open(await withIndex(index => { index.view = null; })), /Restore the \.dem file/);
  await assert.rejects(open(await withIndex(index => { if (index.view) index.view.version = 2; })), /newer Rust Demo Preview/);
  await assert.rejects(open(await withIndex(index => { if (index.view) index.view.events[0][2] = 2 ** 40; })), /damaged/);
  await assert.rejects(open(await withIndex(index => { if (index.view) index.view.events[0][0] = pack.length; })), /damaged/);
  assert.ok(await open(await withIndex(() => undefined)));
});

test('a damaged pack file is an error or plays, and never hangs', async () => {
  let seed = 7, failed = 0;
  const random = (limit: number): number => {
    seed = (seed * 48_271) % 2_147_483_647;
    return seed % limit;
  };
  for (let round = 0; round < 60; round++) {
    const bad = pack.slice();
    bad[random(bad.length)] ^= 1 + random(255);
    try {
      const packed = await LiveArchive.open(file(bad));
      await allEvents(packed);
      await new ReplayEngine(packed).seek(60_000);
      await packed.close();
    } catch (error) {
      assert.ok(error instanceof Error);
      failed++;
    }
  }
  assert.ok(failed > 5, `${failed} damaged files were found`);
});

// The Rust writer creates these blocks, so they prove that both sides agree.
const blocks = JSON.parse(readFileSync(new URL('../../../crates/core/tests/fixtures/event-columns.json', import.meta.url), 'utf8')) as { hex: string; rows: { kind: string; set?: { transform?: { position: number[] | null } } }[] }[];

test('event columns decode to the packed rows', () => {
  assert.equal(blocks.length, 2);
  for (const { hex, rows } of blocks) assert.deepEqual(unpackEvents(new Uint8Array(Buffer.from(hex, 'hex'))), rows);
});

test('a damaged event block is an error or a wrong value, never a loop', () => {
  const block = new Uint8Array(Buffer.from(blocks[1].hex, 'hex'));
  for (let at = 4; at < block.length; at++) {
    const bad = block.slice();
    bad[at] ^= 0xff;
    try {
      assert.ok(unpackEvents(bad).length <= blocks[1].rows.length);
    } catch (error) {
      assert.ok(error instanceof Error);
    }
  }
});

test('packed heights come back bit for bit', () => {
  const levels = new Uint8Array(new Float32Array([-2.5, 0, 7.25]).buffer);
  const head = [3, 0, 0, 0, 2, 0, 0, 0];
  // Height numbers 1 2 / 0 2: the differences are 1, 1, -1, and 2 - (0 + 2 - 1) = 1.
  const packed = new Uint8Array([...head, ...levels, 2, 2, 1, 2, 0, 0, 0, 0]);
  assert.deepEqual([...new Float32Array(unpackHeights(packed).buffer)], [0, 7.25, -2.5, 7.25]);
  assert.deepEqual(unpackHeights(new Uint8Array([0, 0, 0, 0, 0, 0, 0, 0, 9, 8])), new Uint8Array([9, 8]));
  assert.throws(() => unpackHeights(packed.slice(0, -1)), /damaged/);
  const wrong = packed.slice();
  wrong[20] = 8;
  assert.throws(() => unpackHeights(wrong), /damaged/);
});
