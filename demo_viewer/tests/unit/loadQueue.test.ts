import assert from 'node:assert/strict';
import { test } from 'node:test';
import { LOAD_PRIORITY, LoadQueue } from '../../src/scene/loadQueue.ts';

const settle = (): Promise<void> => new Promise(resolve => setImmediate(resolve));

test('the load queue starts the most urgent waiting task next', async () => {
  const queue = new LoadQueue(2);
  const started: string[] = [];
  const finish = new Map<string, () => void>();
  const run = (key: string, priority: 0 | 1 | 2 | 3): Promise<string> => queue.run(key, priority, () => {
    started.push(key);
    return new Promise(resolve => finish.set(key, () => resolve(key)));
  });
  const all = [
    run('a', LOAD_PRIORITY.common), run('b', LOAD_PRIORITY.common), run('c', LOAD_PRIORITY.common),
    run('d', LOAD_PRIORITY.common), run('e', LOAD_PRIORITY.ahead), run('f', LOAD_PRIORITY.shown),
  ];
  await settle();
  assert.deepEqual(started, ['a', 'b'], 'the limit holds');
  queue.raise('d', LOAD_PRIORITY.shown);
  queue.raise('f', LOAD_PRIORITY.common);
  for (const key of ['a', 'b', 'd', 'f', 'e', 'c']) { finish.get(key)!(); await settle(); }
  assert.deepEqual(started, ['a', 'b', 'd', 'f', 'e', 'c']);
  assert.deepEqual(await Promise.all(all), ['a', 'b', 'c', 'd', 'e', 'f']);
});

test('a failed task frees its place in the load queue', async () => {
  const queue = new LoadQueue(1);
  const failed = queue.run('a', 0, () => Promise.reject(new Error('gone')));
  const next = queue.run('b', 0, () => Promise.resolve('ok'));
  await assert.rejects(failed, /gone/);
  assert.equal(await next, 'ok');
});
