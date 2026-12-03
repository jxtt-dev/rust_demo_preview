import assert from 'node:assert/strict';
import { test } from 'node:test';
import { isEditingTarget, playbackShortcut, seekKeyTarget, trackSeekKey } from '../../src/state/shortcuts.ts';
import type { PlaybackKey, ShortcutTarget } from '../../src/state/shortcuts.ts';

function key(code: string, extra: Partial<PlaybackKey> = {}): PlaybackKey {
  return { code, shiftKey: false, altKey: false, metaKey: false, ctrlKey: false, preventDefault: () => {}, ...extra };
}

function target(overrides: Partial<ShortcutTarget> = {}): ShortcutTarget & { seeks: number[]; toggles: number } {
  const seeks: number[] = [];
  const unit = {
    seeks,
    toggles: 0,
    hasSnapshot: () => true,
    cursorMs: () => 5_000,
    durationMs: () => 60_000,
    togglePlay: () => { unit.toggles++; },
    seek: (tMs: number) => { seeks.push(tMs); },
    ...overrides,
  };
  return unit;
}

test('seek keys step one second, ten with Shift, and clamp to the replay', () => {
  assert.equal(seekKeyTarget('ArrowLeft', 5_000, 60_000, false), 4_000);
  assert.equal(seekKeyTarget('ArrowRight', 5_000, 60_000, false), 6_000);
  assert.equal(seekKeyTarget('ArrowRight', 5_000, 60_000, true), 15_000);
  assert.equal(seekKeyTarget('ArrowLeft', 5_000, 60_000, true), 0);
  assert.equal(seekKeyTarget('Home', 5_000, 60_000, false), 0);
  assert.equal(seekKeyTarget('End', 5_000, 60_000, false), 60_000);
  assert.equal(seekKeyTarget('ArrowRight', 59_500, 60_000, false), 60_000);
  assert.equal(seekKeyTarget('KeyW', 5_000, 60_000, false), null);
  assert.equal(seekKeyTarget('Space', 5_000, 60_000, false), null);
});

test('the track and the global shortcut share one seek step', () => {
  // Both entry points call seekKeyTarget, so one key press maps to one target.
  const unit = target();
  playbackShortcut(key('ArrowRight', { shiftKey: true }), unit, false);
  assert.deepEqual(unit.seeks, [seekKeyTarget('ArrowRight', 5_000, 60_000, true)]);
  assert.equal(unit.seeks.length, 1, 'one key press seeks once');
});

test('the track handles a seek key once and stops the global shortcut', () => {
  const unit = target();
  let prevented = 0, stopped = 0;
  const event = {
    ...key('ArrowRight', { shiftKey: true }),
    preventDefault: () => { prevented++; },
    stopPropagation: () => { stopped++; },
  };
  // One dispatch path: the track first, then the global shortcut only when the
  // track did not handle the key.
  const dispatch = (): void => {
    if (trackSeekKey(event, 5_000, 60_000, unit.seek)) return;
    playbackShortcut(event, unit, false);
  };
  dispatch();
  assert.equal(prevented, 1);
  assert.equal(stopped, 1, 'the track stops propagation');
  assert.deepEqual(unit.seeks, [seekKeyTarget('ArrowRight', 5_000, 60_000, true)]);
  assert.equal(unit.seeks.length, 1, 'the global handler does not seek again');
});

test('Space toggles playback and modifiers or editors suppress it', () => {
  const unit = target();
  playbackShortcut(key('Space'), unit, false);
  assert.equal(unit.toggles, 1);
  playbackShortcut(key('Space'), unit, true);
  playbackShortcut(key('Space', { ctrlKey: true }), unit, false);
  const empty = target({ hasSnapshot: () => false });
  playbackShortcut(key('Space'), empty, false);
  assert.equal(unit.toggles, 1);
  assert.equal(empty.toggles, 0);
  assert.deepEqual(unit.seeks, []);
});

test('a non-seek key is ignored and does not preventDefault', () => {
  const unit = target();
  let prevented = 0;
  playbackShortcut({ ...key('KeyW'), preventDefault: () => { prevented++; } }, unit, false);
  assert.equal(prevented, 0);
  assert.deepEqual(unit.seeks, []);
});

test('the editing target check has no DOM and accepts any value', () => {
  assert.equal(isEditingTarget(null), false);
  assert.equal(isEditingTarget({}), false);
});
