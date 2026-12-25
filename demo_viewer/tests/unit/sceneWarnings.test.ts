import assert from 'node:assert/strict';
import { test } from 'node:test';
import { SceneWarnings } from '../../src/scene/sceneWarnings.ts';

test('warning totals follow the entities that report them', () => {
  const warnings = new SceneWarnings();
  const list = () => warnings.build([], new Map()).map(({ code, entity, message, count }) => [code, entity, message, count]);
  warnings.push('1:0', 'model', 'missing');
  assert.deepEqual(list(), [['model', '1:0', 'missing', 1]]);
  warnings.push('2:0', 'model', 'missing');
  warnings.push('2:0', 'skin', 'missing');
  assert.deepEqual(list(), [['model', null, 'missing', 2], ['skin', '2:0', 'missing', 1]]);
  warnings.clearEntity('1:0');
  assert.deepEqual(list(), [['model', '2:0', 'missing', 1], ['skin', '2:0', 'missing', 1]], 'the remaining entity is named again');
  warnings.clearEntity('1:0');
  warnings.clearEntity('2:0');
  assert.deepEqual(list(), []);
  warnings.push('3:0', 'model', 'missing');
  warnings.clear();
  assert.deepEqual(list(), []);
});

test('one warning of an entity can be taken back', () => {
  const warnings = new SceneWarnings();
  const list = () => warnings.build([], new Map()).map(({ code, entity, count }) => [code, entity, count]);
  warnings.push('1:0', 'loading', 'wait');
  warnings.push('1:0', 'door', 'shut');
  warnings.push('2:0', 'loading', 'wait');
  warnings.remove('1:0', 'loading', 'wait');
  warnings.remove('1:0', 'loading', 'wait');
  warnings.remove('3:0', 'loading', 'wait');
  assert.deepEqual(list(), [['loading', '2:0', 1], ['door', '1:0', 1]]);
  warnings.remove('2:0', 'loading', 'wait');
  warnings.clearEntity('2:0');
  assert.deepEqual(list(), [['door', '1:0', 1]]);
});
