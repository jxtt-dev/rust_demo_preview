import assert from 'node:assert/strict';
import { test } from 'node:test';
import { pickReplayFile, type FilePickerHost } from '../../src/replay/pickFile.ts';

function counter(): { fallback: () => void; calls: () => number } {
  let count = 0;
  return { fallback: () => { count += 1; }, calls: () => count };
}

function rejecting(error: unknown): FilePickerHost {
  return { showOpenFilePicker: () => Promise.reject(error) };
}

test('a browser without the picker uses the fallback', async () => {
  const { fallback, calls } = counter();
  assert.equal(await pickReplayFile(fallback, {}), null);
  assert.equal(calls(), 1);
});

test('a picked file is returned with the remembered-folder id', async () => {
  const { fallback, calls } = counter();
  const file = new File(['x'], 'a.rustreplay');
  let id = '';
  const host: FilePickerHost = {
    showOpenFilePicker: options => {
      id = options.id;
      return Promise.resolve([{ getFile: () => Promise.resolve(file) }]);
    },
  };
  assert.equal(await pickReplayFile(fallback, host), file);
  assert.equal(id, 'rustreplay');
  assert.equal(calls(), 0);
});

test('a cancelled picker does nothing', async () => {
  const { fallback, calls } = counter();
  assert.equal(await pickReplayFile(fallback, rejecting(new DOMException('cancel', 'AbortError'))), null);
  assert.equal(calls(), 0);
});

test('a picker failure uses the fallback', async () => {
  const { fallback, calls } = counter();
  assert.equal(await pickReplayFile(fallback, rejecting(new DOMException('blocked', 'SecurityError'))), null);
  assert.equal(await pickReplayFile(fallback, rejecting(new TypeError('broken'))), null);
  assert.equal(calls(), 2);
});

test('a getFile failure uses the fallback', async () => {
  const { fallback, calls } = counter();
  const host: FilePickerHost = {
    showOpenFilePicker: () => Promise.resolve([{ getFile: () => Promise.reject(new DOMException('gone', 'NotFoundError')) }]),
  };
  assert.equal(await pickReplayFile(fallback, host), null);
  assert.equal(calls(), 1);
});
