import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { MAX_SCENE_LABELS, labelIconRow, labelShown, labelText, playerLabelMode, truncatePlayerName, visibleLabels, LabelSlotPool } from '../../src/scene/labels.ts';
import { LabelRows, labelHeight } from '../../src/scene/labelRows.ts';
import { labelContentAt, labelContentInputs, labelSignature, sameLabelInputs } from '../../src/scene/labelContent.ts';
import type { LabelContent } from '../../src/scene/labelContent.ts';
import type { EntityVisual } from '../../src/scene/worldObjects.ts';
import type { InventoryContainer } from '../../src/replay/types.ts';
import type { LabelSettings } from '../../src/scene/labels.ts';

function visual(overrides: Partial<EntityVisual> = {}): EntityVisual {
  return {
    entity: '1:0', name: 'Wall', category: 'building', prefabId: 1, position: [0, 0, -10], clanId: null,
    selected: false, proxy: false, rendered: true, rawModel: null, renderKey: '1:0/visual:1',
    referenceProxy: false, placement: 'verified', ...overrides,
  };
}

// Test camera at the origin looking down -Z. The scene itself starts at [8, 6, 8].
function camera(): THREE.PerspectiveCamera {
  const camera = new THREE.PerspectiveCamera(60, 1, 0.1, 1000);
  camera.updateMatrixWorld();
  return camera;
}

test('visible labels gate on rendered, position, view frustum, and the keep predicate', () => {
  const rows = [
    visual({ entity: '1:0' }),
    visual({ entity: '2:0', rendered: false }),
    visual({ entity: '3:0', position: null }),
    visual({ entity: '4:0', position: [0, 0, 10] }),   // behind the camera
    visual({ entity: '5:0', position: [100, 0, -10] }), // outside the view cone
  ];
  const all = visibleLabels([new LabelRows().fill(rows)], camera(), () => true);
  assert.deepEqual(all.labels.map(entry => entry.row.entity), ['1:0']);
  assert.equal(all.overflow, false);

  const none = visibleLabels([new LabelRows().fill(rows)], camera(), () => false);
  assert.deepEqual(none.labels, []);
  assert.equal(none.overflow, false);
});

test('labels cap after the keep gate, so gated rows never inflate overflow', () => {
  const many = Array.from({ length: MAX_SCENE_LABELS + 20 }, (_, i) => visual({ entity: `${i}:0` }));
  const capped = visibleLabels([new LabelRows().fill(many)], camera(), () => true);
  assert.equal(capped.labels.length, MAX_SCENE_LABELS);
  assert.deepEqual(capped.labels.map(label => label.row.entity), many.slice(0, MAX_SCENE_LABELS).map(row => row.entity), 'rows at one spot keep their order');
  assert.equal(capped.overflow, true);

  const gated = visibleLabels([new LabelRows().fill(many)], camera(), () => false);
  assert.deepEqual(gated.labels, []);
  assert.equal(gated.overflow, false);
});

test('selected labels sort ahead of nearer labels', () => {
  const rows = [visual({ entity: '1:0', position: [0, 0, -5] }), visual({ entity: '2:0', position: [0, 0, -20], selected: true })];
  const { labels } = visibleLabels([new LabelRows().fill(rows)], camera(), () => true);
  assert.deepEqual(labels.map(entry => entry.row.entity), ['2:0', '1:0']);
});

test('a big base picks the same labels as sorting every row', () => {
  let seed = 7;
  const random = (): number => (seed = (seed * 16807) % 2147483647) / 2147483647;
  for (const order of [0, 1, -1]) {
    // Whole metres make many rows share a distance.
    const rows = Array.from({ length: 6000 }, (_, i) => visual({
      entity: `${i}:0`, selected: random() < 0.001,
      position: [0, -labelHeight('building'), -Math.ceil(random() * 400)],
    }));
    if (order) rows.sort((a, b) => order * (a.position![2] - b.position![2]));
    const keep = (row: EntityVisual): boolean => !row.entity.endsWith('3:0');
    const expected = rows.filter(keep).map((row, index) => ({ row, index }))
      .sort((a, b) => Number(b.row.selected) - Number(a.row.selected) || b.row.position![2] - a.row.position![2] || a.index - b.index);
    const { labels, overflow } = visibleLabels([new LabelRows().fill(rows)], camera(), keep);
    assert.equal(overflow, true);
    assert.deepEqual(labels.map(label => label.row.entity), expected.slice(0, MAX_SCENE_LABELS).map(({ row }) => row.entity));
  }
});

test('tracked label rows follow added, moved, selected, and removed rows', () => {
  const live = new Map<string, EntityVisual>();
  const add = (entity: string, z: number): void => { live.set(entity, visual({ entity, position: [0, 0, z] })); };
  for (let i = 0; i < 200; i++) add(`${i}:0`, -10 - i / 10);
  const tracked = new LabelRows().fill(live.values()).track();
  const seen = (rows: LabelRows): string[] => visibleLabels([rows], camera(), () => true).labels.map(label => label.row.entity);
  const check = (): void => assert.deepEqual(seen(tracked), seen(new LabelRows().fill(live.values())));
  const change = (entity: string, values: Partial<EntityVisual>): void => { tracked.put(Object.assign(live.get(entity)!, values)); };
  check();
  change('150:0', { position: [0, 0, -4] });
  change('7:0', { selected: true });
  change('8:0', { position: null });
  change('9:0', { rendered: false });
  check();
  for (let i = 20; i < 60; i++) { live.delete(`${i}:0`); tracked.drop(`${i}:0`); }
  add('20:0', -12);
  tracked.put(live.get('20:0')!);
  check();
  assert.equal(tracked.sparse, false);
  for (let i = 60; i < 150; i++) tracked.drop(`${i}:0`);
  assert.equal(tracked.sparse, true);
});

test('a gated row never pays for the view-frustum test', () => {
  const rows = [visual({ entity: '1:0', position: [0, 0, 10] })];
  let keepCalls = 0;
  const result = visibleLabels([new LabelRows().fill(rows)], camera(), () => {
    keepCalls++;
    return false;
  });
  assert.equal(keepCalls, 1, 'the keep predicate runs before the projection');
  assert.deepEqual(result.labels, []);
});

test('label text decorates proxy and placement only under annotations', () => {
  assert.equal(labelText(visual({ proxy: true, referenceProxy: true, rawModel: '7', placement: 'unverified-world' }), false), 'Wall');
  assert.equal(labelText(visual({ referenceProxy: true, rawModel: '7', placement: 'derived-parent' }), true), '[derived placement] [reference model=7] Wall');
  assert.equal(labelText(visual({ proxy: true, placement: 'verified' }), true), '[proxy] Wall');
  assert.equal(labelText(visual({ placement: 'verified' }), true), 'Wall');
});

test('annotations widen which categories draw', () => {
  assert.equal(labelShown(visual({ category: 'player' }), false), true);
  assert.equal(labelShown(visual({ category: 'building' }), false), false);
  assert.equal(labelShown(visual({ category: 'building' }), true), true);
});

test('player label bands switch full, distant, then none', () => {
  assert.equal(playerLabelMode(50, 100, 500), 'full');
  assert.equal(playerLabelMode(100, 100, 500), 'full');
  assert.equal(playerLabelMode(101, 100, 500), 'distant');
  assert.equal(playerLabelMode(500, 100, 500), 'distant');
  assert.equal(playerLabelMode(501, 100, 500), 'none');
});

test('a distance-band change invalidates the label content cache', () => {
  const settings: LabelSettings = {
    annotations: false, playerLabelsVisible: true,
    playerFullLabelDistance: 100, playerLabelDistance: 500,
    playerGearVisible: false, playerBeltVisible: false,
  };
  const row = visual({ category: 'player', name: 'Player' });
  const near = labelContentInputs(row, 100, false, undefined, settings);
  const far = labelContentInputs(row, 200, false, undefined, settings);
  assert.equal(near.mode, 'full');
  assert.equal(far.mode, 'distant');
  assert.equal(sameLabelInputs(near, far), false, 'the distance band is a cache input');
  assert.equal(labelContentAt(row, 100, false, undefined, settings)?.kind, 'full');
  assert.equal(labelContentAt(row, 200, false, undefined, settings)?.kind, 'distant');
});

test('player names truncate to twenty code points plus an ellipsis', () => {
  assert.equal(truncatePlayerName('short'), 'short');
  assert.equal(truncatePlayerName('a'.repeat(20)), 'a'.repeat(20));
  assert.equal(truncatePlayerName('a'.repeat(21)), `${'a'.repeat(20)}…`);
  assert.equal(Array.from(truncatePlayerName('😀'.repeat(25))).length, 21);
});

test('anchor heights clear each category model, and unknown categories fall back', () => {
  assert.ok(labelHeight('player') > labelHeight('building'));
  assert.equal(labelHeight('unknown'), labelHeight('building'));
});

function container(items: InventoryContainer['items']): InventoryContainer {
  return { uid: '1', slots: 6, items };
}

test('icon rows keep slot order, mark the held item, and preserve empty belt slots', () => {
  const box = container([
    { uid: 'a', itemId: 1, slot: 0, amount: 1, skinId: null, shortname: 'rifle', displayName: 'Rifle' },
    { uid: 'b', itemId: 2, slot: 2, amount: 5, skinId: null, shortname: 'ammo', displayName: null },
  ]);
  const sparse = labelIconRow(box, 6, 'b');
  assert.deepEqual(sparse.map(icon => icon.shortname), ['rifle', 'ammo']);
  assert.deepEqual(sparse.map(icon => icon.held), [false, true]);

  const full = labelIconRow(box, 6, 'b', true);
  assert.equal(full.length, 6);
  assert.equal(full[0].shortname, 'rifle');
  assert.equal(full[2].shortname, 'ammo');
  assert.equal(full[1].shortname, null);
  assert.equal(labelIconRow(null, 3, null, true).length, 3);
});

test('the repaint signature covers the icon display name', () => {
  const content: LabelContent = {
    kind: 'full', text: 'Player', swatch: null, selected: false,
    rows: [[{ shortname: 'rifle', displayName: 'Rifle', uid: '1', held: false }]],
  };
  const renamed: LabelContent = {
    ...content,
    rows: [[{ shortname: 'rifle', displayName: 'Gun', uid: '1', held: false }]],
  };
  assert.notEqual(labelSignature(content), labelSignature(renamed));
});

test('label slots stay stable and bounded', () => {
  const created: number[] = [];
  const destroyed: number[] = [];
  let next = 0;
  const pool = new LabelSlotPool<number>(() => {
    const id = next++;
    created.push(id);
    return id;
  }, id => destroyed.push(id), 2);
  const a = pool.get('A');
  const b = pool.get('B');
  const c = pool.get('C');
  assert.deepEqual(pool.beginFrame(new Set(['A', 'B', 'C'])), []);
  assert.equal(pool.get('C'), c);
  assert.equal(pool.get('A'), a);
  assert.equal(pool.get('B'), b);
  assert.deepEqual(pool.beginFrame(new Set(['C', 'A', 'B'])), []);
  assert.equal(created.length, 3);

  const released = pool.beginFrame(new Set(['C']));
  assert.deepEqual([...released].sort((x, y) => x - y), [a, b].sort((x, y) => x - y));
  assert.equal(pool.get('C'), c);
  const d = pool.get('D');
  assert.ok([a, b].includes(d));
  assert.equal(pool.size, 3);
  assert.equal(created.length, 3);

  const churn = pool.beginFrame(new Set(['E', 'F', 'G']));
  assert.equal(churn.length, 2);
  pool.get('E');
  pool.get('F');
  pool.get('G');
  assert.equal(pool.size, 3, 'a released slot above the free limit is not pooled');
  assert.equal(destroyed.length, 1, 'the slot above the free limit is released');
  assert.equal(created.length, 4);
});

test('the default slot pool keeps every scene-label slot free', () => {
  const destroyed: number[] = [];
  const pool = new LabelSlotPool<number>(() => 0, id => destroyed.push(id));
  const active = new Set(Array.from({ length: MAX_SCENE_LABELS }, (_, i) => `${i}:0`));
  for (const key of active) pool.get(key);
  const released = pool.beginFrame(new Set());
  assert.equal(released.length, MAX_SCENE_LABELS);
  assert.equal(destroyed.length, 0, 'a full label set is kept for the next pan');
  assert.equal(pool.size, MAX_SCENE_LABELS);
});

test('labels of several layers compete by distance', () => {
  const near = new LabelRows().fill([visual({ entity: 'near', position: [0, 0, -5] })]);
  const far = new LabelRows().fill([visual({ entity: 'far', position: [0, 0, -9] }), visual({ entity: 'nearest', position: [0, 0, -3] })]);
  assert.deepEqual(visibleLabels([near, far], camera(), () => true).labels.map(label => label.row.entity), ['nearest', 'near', 'far']);
});
