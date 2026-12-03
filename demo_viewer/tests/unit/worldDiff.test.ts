import assert from 'node:assert/strict';
import { test } from 'node:test';
import { WorldDiff } from '../../src/scene/worldDiff.ts';
import type { AdvanceDelta, EntityState, Vec3 } from '../../src/replay/types.ts';
import { entity, snapshot, wall } from './sceneFixtures.ts';

function delta(changed: EntityState[] = [], removed: string[] = [], tMs = 0): AdvanceDelta {
  return { tMs, afterSeq: 1, changed, removed, chat: [], activity: [], endpoints: [] };
}

function moved(row: EntityState, position: Vec3): EntityState {
  const copy = structuredClone(row);
  copy.components.transform = { ...copy.components.transform!, position };
  return copy;
}

test('a delta resolves affected poses and reports parent dependants', () => {
  const diff = new WorldDiff(() => {}, () => false);
  const host = entity('1:0', wall, [10, 0, 0]);
  const child = entity('2:0', wall, [0.5, 0, 0]);
  child.components.transform!.space = 'parent-local';
  child.components.parent = { networkId: '1', entity: '1:0', bone: 0 };
  diff.reset(snapshot([host, child]));

  assert.equal(diff.pose('2:0')!.matrix.elements[12], 10.5);

  const state = diff.apply(delta([moved(host, [20, 0, 0])], [], 100));
  assert.equal(state.recompute.has('2:0'), true, 'the child reads the moved host');
  assert.equal(diff.pose('2:0')!.matrix.elements[12], 20.5);
});

test('a parent row that returns with the same key moves its kept children', () => {
  const diff = new WorldDiff(() => {}, () => false);
  const host = entity('1:0', wall, [10, 0, 0]);
  const child = entity('2:0', wall, [0.5, 0, 0]);
  child.components.transform!.space = 'parent-local';
  child.components.parent = { networkId: '1', entity: '1:0', bone: 0 };
  diff.reset(snapshot([host, child]));

  diff.apply(delta([], ['1:0']));
  const state = diff.apply(delta([entity('1:0', wall, [30, 0, 0])]));
  assert.equal(state.recompute.has('2:0'), true, 'the child follows the parent that returns');
  assert.equal(diff.pose('2:0')!.matrix.elements[12], 30.5);
});

test('removed rows leave the row and pose caches', () => {
  const diff = new WorldDiff(() => {}, () => false);
  diff.reset(snapshot([entity('1:0', wall, [1, 0, 0])]));
  diff.apply(delta([], ['1:0']));
  assert.equal(diff.has('1:0'), false);
  assert.equal(diff.pose('1:0'), undefined);
});
