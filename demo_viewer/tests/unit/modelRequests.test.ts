import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { AssetCatalog } from '../../src/scene/assets.ts';
import { commonModels, modelsOf } from '../../src/scene/modelRequests.ts';
import { catalog as base, model, npc, player, wall } from './sceneFixtures.ts';

const catalog: AssetCatalog = {
  ...base,
  models: { ...base.models, skirt: model },
  bindings: { ...base.bindings, [`${wall}:stone`]: { model: 'stone', match: 'template-match', skirt: 'skirt' }, [`${npc}:default`]: { model: 'wood', match: 'prefab-path' } },
};

test('common models are the plain building grades, without skins and other prefabs', () => {
  assert.deepEqual(commonModels(catalog), ['wood', 'stone', 'skirt']);
});

test('looks resolve to the models that their entities draw', () => {
  assert.deepEqual(modelsOf(catalog, [[wall, 1, '0'], [wall, 1, '0'], [wall, 2, '0'], [wall, 1, '10225']]), ['wood', 'stone', 'skirt', 'brutalist']);
  assert.deepEqual(modelsOf(catalog, [[npc, null, '0'], [player, null, '0'], [999, 1, '0']]), [], 'excluded, unbound and unknown prefabs have no model');
});
