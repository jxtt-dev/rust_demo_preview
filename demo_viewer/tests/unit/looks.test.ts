import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ReplayArchive } from '../../src/replay/archive.ts';
import { LookCollector } from '../../src/replay/looks.ts';
import type { EntityLook } from '../../src/replay/types.ts';
import { archiveBlob } from './conformance.ts';

test('every look is sent once', () => {
  const sent: EntityLook[][] = [];
  const looks = new LookCollector(batch => sent.push(batch));
  looks.flush();
  looks.add({ network: { prefabId: 1 }, building: { grade: 2 } });
  looks.add({ network: { prefabId: 1 }, building: { grade: 2 }, skin: { id: '0' } });
  looks.add({ network: { prefabId: 1 }, building: { grade: 2 }, skin: { id: '7' } });
  looks.add({ network: { prefabId: null } });
  looks.add({});
  looks.flush();
  looks.add({ network: { prefabId: 1 }, building: { grade: 2 } });
  looks.flush();
  assert.deepEqual(sent, [[[1, 2, '0'], [1, 2, '7']]]);
});

test('an archive reports the looks of its rows while it decodes them', async () => {
  const archive = await ReplayArchive.open(await archiveBlob());
  try {
    const seen = new Set<string>();
    archive.looks = new LookCollector(batch => { for (const look of batch) seen.add(look.join()); });
    const wanted = new Set<string>();
    for (const index of archive.manifest.events) for (const event of await archive.events(index)) {
      if (event.kind === 'entity.spawn' && event.components.network?.prefabId != null) wanted.add([event.components.network.prefabId, event.components.building?.grade ?? null, event.components.skin?.id ?? '0'].join());
    }
    for (let id = 1; id < archive.manifest.checkpoints.length; id++) for (const row of (await archive.checkpoint(id)).changed) {
      if (row.components.network.prefabId !== null) wanted.add([row.components.network.prefabId, row.components.building?.grade ?? null, row.components.skin?.id ?? '0'].join());
    }
    assert.ok(wanted.size > 0);
    assert.deepEqual([...seen].sort(), [...wanted].sort());
  } finally {
    await archive.close();
  }
});
