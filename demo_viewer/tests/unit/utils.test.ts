import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  CLAN_PALETTE, DISTANCE_DEFAULTS, NO_CLAN_COLOR, NO_CLAN_ID, NO_CLAN_KEY, ROSTER_FOCUS_NONE,
  clanColorCss, clanColorHex, containerKey, formatMs, formatVec3, itemImageUrl, itemKey,
  orderedItems, parseCoordinate, realClanId, sameValue, timeLabel,
} from '../../src/utils.ts';
import type { InventoryContainer, InventoryItem } from '../../src/replay/types.ts';

const item = (overrides: Partial<InventoryItem> = {}): InventoryItem =>
  ({ uid: '1', itemId: 7, slot: 0, amount: 1, skinId: null, shortname: null, displayName: null, ...overrides });

test('time and vector formatting', () => {
  assert.equal(formatVec3([1.005, -2, 3.5]), 'x 1.00 · y -2.00 · z 3.50');
  assert.equal(timeLabel(501_000), '8:21');
  assert.equal(timeLabel(0), '0:00');
  assert.equal(formatMs(12_345, 'seconds'), '12s');
  assert.equal(formatMs(501_000, 'mmss'), '8:21');
});

test('parseCoordinate leaves blank fields unset', () => {
  assert.ok(Number.isNaN(parseCoordinate('')));
  assert.ok(Number.isNaN(parseCoordinate('   ')));
  assert.ok(Number.isNaN(parseCoordinate('abc')));
  assert.equal(parseCoordinate(' 1.5 '), 1.5);
  assert.equal(parseCoordinate('-2'), -2);
  assert.equal(parseCoordinate('1e3'), 1000);
});

test('clan ids separate real clans from the no-clan sentinel', () => {
  assert.equal(realClanId(null), null);
  assert.equal(realClanId(undefined), null);
  assert.equal(realClanId(NO_CLAN_ID), null);
  assert.equal(realClanId(''), null);
  assert.equal(realClanId('42'), '42');
  assert.equal(NO_CLAN_ID, '0');
  assert.equal(ROSTER_FOCUS_NONE, '__none__');
  assert.equal(clanColorHex(null), NO_CLAN_COLOR);
  assert.equal(clanColorHex(NO_CLAN_ID), NO_CLAN_COLOR);
  assert.equal(NO_CLAN_KEY, '—');
  assert.ok((CLAN_PALETTE as readonly number[]).includes(clanColorHex('42')));
  assert.match(clanColorCss('42'), /^#[0-9a-f]{6}$/);
  assert.equal(clanColorCss(null), `#${NO_CLAN_COLOR.toString(16).padStart(6, '0')}`);
});

test('distance defaults share one source', () => {
  assert.deepEqual(DISTANCE_DEFAULTS, { full: 100, label: 500, decor: 800, max: 2000 });
});

test('orderedItems places recorded slots first and fills the gaps', () => {
  const box: InventoryContainer = { uid: '1', slots: 3, items: [item({ uid: 'a', slot: 2 }), item({ uid: 'b', slot: 0 }), item({ uid: 'c', slot: 9 })] };
  const placed = orderedItems(box, 3);
  assert.deepEqual(placed.map(entry => entry?.uid ?? null), ['b', 'c', 'a']);
  assert.deepEqual(orderedItems(null, 2), [null, null]);
  // Two items claim one slot: the first takes it and the second finds no free slot.
  const crowded = orderedItems({ uid: '1', slots: 1, items: [item({ uid: 'a', slot: 0 }), item({ uid: 'b', slot: 0 })] }, 1);
  assert.deepEqual(crowded.map(entry => entry?.uid ?? null), ['a']);
  for (const size of [-1, 0.5, Number.MAX_SAFE_INTEGER + 2]) assert.throws(() => orderedItems(box, size), RangeError);
});

test('item and container keys are content-derived and cannot collide on text', () => {
  assert.equal(itemKey(item({ uid: null })), '[null,7,0,1,null,null,null]');
  assert.notEqual(itemKey(item({ shortname: 'a|b' })), itemKey(item({ shortname: 'a', displayName: 'b' })));
  const box: InventoryContainer = { uid: '1', slots: 2, items: [item({ uid: 'a', slot: 0 })] };
  assert.notEqual(containerKey(box), containerKey({ ...box, items: [item({ uid: 'a', slot: 0, amount: 2 })] }));
  assert.equal(containerKey(null), 'absent');
});

test('item image URLs are encoded', () => {
  assert.equal(itemImageUrl('ammo.rifle'), 'https://cdn.carbonmod.gg/items/ammo.rifle.png');
  assert.equal(itemImageUrl('a/b'), 'https://cdn.carbonmod.gg/items/a%2Fb.png');
});

test('sameValue compares plain data by content', () => {
  const row = { a: [1, null, { b: 'x' }], c: undefined };
  assert.ok(sameValue(row, structuredClone(row)));
  for (const other of [{ a: [1, null, { b: 'y' }], c: undefined }, { a: [1, null], c: undefined }, { a: row.a }, { ...row, d: 1 }, { a: row.a, d: undefined }, { a: { 0: 1 }, c: undefined }, null, 1]) {
    assert.equal(sameValue(row, other), false);
    assert.equal(sameValue(other, row), false);
  }
  assert.equal(sameValue([], {}), false);
});
