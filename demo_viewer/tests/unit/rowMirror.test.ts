import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ReplayArchive } from '../../src/replay/archive.ts';
import { ReplayEngine } from '../../src/replay/engine.ts';
import { RowMirror } from '../../src/replay/rowMirror.ts';
import type { EntityState, Snapshot } from '../../src/replay/types.ts';
import { archiveBlob } from './conformance.ts';

test('a chain of seeks and advances rebuilds every snapshot on the other side', async () => {
  const archive = await ReplayArchive.open(await archiveBlob()), engine = new ReplayEngine(archive);
  const worker = new RowMirror(), client = new RowMirror();
  const first = await engine.seek(0);
  worker.reset(first.entities);
  client.reset(structuredClone(first.entities));
  for (const target of [400, 31_000, 100, 30_000, 0, 1000]) {
    const snapshot = await engine.seek(target);
    const rebuilt = client.snapshot(structuredClone(worker.changeTo(snapshot)));
    assert.deepEqual(rebuilt, snapshot, `state at ${target}`);
    const delta = await engine.advance(Math.min(31_000, target + 300));
    worker.apply(delta);
    client.apply(structuredClone(delta));
  }
  await archive.close();
});

test('only rows with another value are sent', () => {
  const row = (entity: string, group: number): EntityState => ({ entity, components: { network: { prefabId: 1, group } } });
  const mirror = new RowMirror();
  mirror.reset([row('1:0', 1), row('2:0', 1), row('3:0', 1)]);
  const state = (entities: EntityState[]): Snapshot => ({ tMs: 5, afterSeq: 6, entities, chat: [], endpoints: [], activity: [] });
  const delta = mirror.changeTo(state([row('1:0', 1), row('2:0', 2), row('4:0', 1)]));
  assert.deepEqual(delta.changed.map(item => item.entity), ['2:0', '4:0']);
  assert.deepEqual(delta.removed, ['3:0']);
  const same = mirror.changeTo(state([row('1:0', 1), row('2:0', 2), row('4:0', 1)]));
  assert.deepEqual([same.changed, same.removed, same.order], [[], [], undefined]);
  const turned = mirror.changeTo(state([row('4:0', 1), row('1:0', 1), row('2:0', 2)]));
  assert.deepEqual([turned.changed, turned.order], [[], ['4:0', '1:0', '2:0']]);
});
