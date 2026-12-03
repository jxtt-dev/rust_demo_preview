import assert from 'node:assert/strict';
import { test } from 'node:test';
import { DRACO_DECODER_CONFIG } from '../../src/scene/assets.ts';

test('the viewer uses the bundled glTF Draco decoder set', () => {
  const { js, wasm } = DRACO_DECODER_CONFIG;
  assert.match(js, /\/libs\/draco\/gltf\/draco_wasm_wrapper\.js$/);
  assert.match(wasm, /\/libs\/draco\/gltf\/draco_decoder\.wasm$/);
  assert.doesNotMatch(js, /\/libs\/draco\/draco_decoder\.js$/);
});
