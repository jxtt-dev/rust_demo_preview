import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { validateAssetCatalog } from '../../src/scene/assets.ts';
import type { AssetCatalog } from '../../src/scene/assets.ts';

// The Rust writer test keeps this fixture identical to its own output.
const fixture = new URL('../fixtures/catalog.json', import.meta.url);

test('the Rust catalog fixture passes the viewer validator', () => {
  const catalog = JSON.parse(readFileSync(fixture, 'utf8')) as AssetCatalog;
  assert.doesNotThrow(() => validateAssetCatalog(catalog));
  const frozen = validateAssetCatalog(JSON.parse(readFileSync(fixture, 'utf8')) as AssetCatalog);
  assert.ok(Object.isFrozen(frozen), 'the validator freezes the catalog');
  assert.ok(Object.isFrozen(frozen.prefabs), 'the validator freezes the prefab table');
});
