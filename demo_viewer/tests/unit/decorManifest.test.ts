import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readFile } from 'node:fs/promises';
import { validateManifest } from '../../src/replay/manifestValidation.ts';
import type { Manifest } from '../../src/replay/types.ts';

const fixture = JSON.parse(await readFile(new URL('../../../crates/core/tests/fixtures/conformance.json', import.meta.url), 'utf8'));

test('manifest decor is required and validated', () => {
  const clean = structuredClone(fixture.manifest) as Manifest;
  clean.decor = [];
  validateManifest(clean);
  const missing = structuredClone(fixture.manifest) as Partial<Manifest>;
  delete missing.decor;
  assert.throws(() => validateManifest(missing), /Missing field: decor/);
  const good = structuredClone(fixture.manifest) as Manifest;
  good.decor = [{ prefabId: 1, position: [0, 0, 0], rotation: [0, 0, 0], scale: [1, 1, 1] }];
  validateManifest(good);
  const badDecor: [Manifest['decor'], RegExp][] = [
    [[{ prefabId: -1, position: [0, 0, 0], rotation: [0, 0, 0], scale: [1, 1, 1] }], /Invalid integer: -1/],
    [[{ prefabId: 1, position: [0, 0], rotation: [0, 0, 0], scale: [1, 1, 1] } as unknown as Manifest['decor'][number]], /Invalid vector/],
    [[{ prefabId: 1, position: [0, 0, 0], rotation: [0, 0, 0], scale: [1, 1, 1], extra: 1 } as unknown as Manifest['decor'][number]], /Unknown object field/],
  ];
  for (const [decor, error] of badDecor) {
    const bad = structuredClone(fixture.manifest) as Manifest;
    bad.decor = decor;
    assert.throws(() => validateManifest(bad), error);
  }
});
