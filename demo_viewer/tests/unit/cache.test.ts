import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ReplayArchive, DECODE_YIELD_ROWS } from '../../src/replay/archive.ts';
import { CACHE_LIMIT, EntryCache } from '../../src/replay/archiveCache.ts';
import { ReplayEngine } from '../../src/replay/engine.ts';
import { archiveBlob, replaceTimeline } from './conformance.ts';
import type { ReplayEvent } from '../../src/replay/types.ts';

test('decoded cache stays within budget and closing aborts pending decodes', async () => {
  const budget = await ReplayArchive.open(await archiveBlob());
  try {
    const engine = new ReplayEngine(budget);
    await engine.seek(0);
    const index = budget.manifest.events[0];
    const rows = await budget.events(index), again = await budget.events(index);
    assert.equal(again, rows, 'a repeated read reuses the cached entry');
    assert.ok(budget.cacheStats.entries > 0);
    assert.ok(budget.cacheStats.bytes <= CACHE_LIMIT);
    await engine.advance(100);
    assert.ok(budget.cacheStats.bytes <= CACHE_LIMIT);
  } finally { await budget.close(); }
  assert.deepEqual(budget.cacheStats, { bytes: 0, entries: 0, limit: CACHE_LIMIT, pending: 0 });

  const late = await ReplayArchive.open(await archiveBlob());
  const gate: { resolve?: (rows: unknown[]) => void } = {};
  const pending = new Promise<unknown[]>(resolve => {
    gate.resolve = resolve;
  });
  const task = (late as unknown as { cache: { load: (index: unknown, load: () => Promise<unknown[]>, signal?: AbortSignal) => Promise<unknown[]> } }).cache.load(late.manifest.events[0], () => pending);
  await late.close();
  gate.resolve!([{ tMs: 1, seq: 0, kind: 'chat.message', channel: 1, sender: { steamId: '1', name: 'A' }, text: 'x' }]);
  await assert.rejects(task, { name: 'AbortError' });
  assert.deepEqual(late.cacheStats, { bytes: 0, entries: 0, limit: CACHE_LIMIT, pending: 0 });

  const chat = Array.from({ length: DECODE_YIELD_ROWS }, (_, i) => ({ tMs: i, seq: i, kind: 'chat.message', channel: 1, sender: { steamId: '1', name: 'A' }, text: `m${i}` } as ReplayEvent));
  const closing = await ReplayArchive.open(await archiveBlob((entries, m) => replaceTimeline(entries, m, chat)));
  let closed = false;
  try {
    const index = closing.manifest.events[0];
    assert.equal(index.records, DECODE_YIELD_ROWS, 'the entry must decode in exactly one batch');
    const decode = closing.events(index).then<{ rows?: ReplayEvent[]; error?: Error }, { rows?: ReplayEvent[]; error?: Error }>(
      eventRows => ({ rows: eventRows }),
      error => ({ error: error as Error }),
    );
    // Close on the decoder's own yield queue: the message is posted before the
    // decoder posts its batch yield, so FIFO delivers the close first.
    const closer = new MessageChannel();
    closer.port1.onmessage = () => {
      closer.port1.close();
      closer.port2.close();
      closed = true;
      void closing.close().catch(() => {});
    };
    closer.port2.postMessage(undefined);
    const outcome = await decode;
    assert.equal(outcome.error?.name, 'AbortError', 'closing while the entry decodes must abort it');
    assert.deepEqual(closing.cacheStats, { bytes: 0, entries: 0, limit: CACHE_LIMIT, pending: 0 }, 'no late write may repopulate the closed cache');
    await assert.rejects(closing.events(index), { name: 'AbortError' });
  } finally { if (!closed) await closing.close(); }
});

test('the cache evicts the oldest entry when the limit is exceeded', async () => {
  const lifetime = new AbortController();
  const cache = new EntryCache(lifetime.signal, 10);
  const index = (path: string): { path: string; bytes: number; records: number } => ({ path, bytes: 6, records: 1 });
  assert.deepEqual(await cache.load(index('a'), async () => [1, 2]), [1, 2]);
  assert.deepEqual(await cache.load(index('b'), async () => [3]), [3]);
  assert.deepEqual(cache.stats, { bytes: 6, entries: 1, limit: 10, pending: 0 }, 'the older entry must be evicted');
  // The evicted entry decodes again; loading it evicts the other one.
  let decodes = 0;
  assert.deepEqual(await cache.load(index('a'), async () => { decodes++; return [4]; }), [4]);
  assert.equal(decodes, 1);
  assert.deepEqual(cache.stats, { bytes: 6, entries: 1, limit: 10, pending: 0 });
});
