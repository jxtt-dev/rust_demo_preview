import assert from 'node:assert/strict';
import { test } from 'node:test';
import { getSnapshot, initialUiState, subscribe, update, type UiState } from '../../src/state/store.ts';
import { ReplayUI } from '../../src/state/replayUi.ts';
import type { EntityState, Manifest, PlayerCatalog, Snapshot } from '../../src/replay/types.ts';

const A = '76561190000000001';
const B = '76561190000000002';

const manifest = { demo: { name: 'demo', recorderId: null }, durationMs: 1000 } as unknown as Manifest;
const players: PlayerCatalog = { players: [
  { steamId: A, observations: [{ tMs: 0, seq: 1, entity: null, name: 'Alice' }] },
  { steamId: B, observations: [{ tMs: 0, seq: 1, entity: '2:0', name: 'Bob' }] },
] };
const row = (entity: string, steamId: string, name: string, clanId: string | null): EntityState =>
  ({ entity, components: { network: { prefabId: null, group: null }, player: { steamId, name }, ...(clanId ? { affiliation: { clanId, teamId: null } } : {}) } });
const snapshot: Snapshot = { tMs: 0, afterSeq: 0, entities: [row('2:0', B, 'Bob', '42')], chat: [], endpoints: [], activity: [] };

const resetState = (): void => { update(state => { Object.assign(state, initialUiState()); }); };

test('update publishes once per top-level field change and honours unsubscribe', () => {
  resetState();
  const seen: UiState[] = [];
  const stop = subscribe(() => seen.push(getSnapshot()));
  update(s => { s.statusMessage = 'x'; });
  assert.equal(seen.length, 1);
  update(s => { s.statusMessage = 'x'; });
  assert.equal(seen.length, 1, 'an identical value must not publish');
  update(s => { s.statusMessage = 'y'; });
  assert.equal(seen.length, 2);
  stop();
  update(s => { s.statusMessage = 'z'; });
  assert.equal(seen.length, 2, 'an unsubscribed listener must not receive updates');
});

test('facade status, manifest, and warning fields', () => {
  const ui = new ReplayUI();
  ui.setManifest(manifest, 'clip');
  let s = getSnapshot();
  assert.equal(s.fileName, 'clip.rustreplay');
  assert.equal(s.durationMs, 1000);
  assert.deepEqual(s.warnings, []);
  assert.equal(s.exportActivityUnavailable, true, 'the open phase keeps export unavailable');

  ui.setPhase('ready');
  s = getSnapshot();
  assert.equal(s.phase, 'ready');
  assert.equal(s.statusMessage, 'Ready. Paused at 0.');

  ui.setLogStatus('Exported 3 chat records.');
  s = getSnapshot();
  assert.equal(s.statusMessage, 'Exported 3 chat records.');
  assert.equal(s.statusPhase, null);

  ui.setWarnings(['a', 'b']);
  assert.deepEqual(getSnapshot().warnings, ['a', 'b']);

  ui.showFps(59.6);
  s = getSnapshot();
  assert.equal(s.fps, 60);
  assert.equal(s.frameMs, '(16.8ms)');

  assert.doesNotThrow(() => ui.showCamera([1, 2, 3]));
});

test('facade selection and follow tracking', () => {
  const ui = new ReplayUI();
  const follows: boolean[] = [];
  const selected: (string | null)[] = [];
  ui.onFollowToggle = enabled => { follows.push(enabled); };
  ui.onSelect = entity => { selected.push(entity); };
  ui.setManifest(manifest);
  ui.setPlayers(players);
  ui.show(snapshot, 1000);

  ui.selectPlayerBySteamId(B);
  let s = getSnapshot();
  assert.equal(s.selectedSteamId, B);
  assert.equal(s.inspectorSteamId, B);
  assert.equal(s.selectionTick, 1);
  assert.equal(ui.selectedEntity(), '2:0');
  assert.deepEqual(selected, ['2:0']);

  ui.selectEntity('2:0');
  assert.equal(getSnapshot().selectedSteamId, B);
  assert.equal(getSnapshot().openGroup, 'clan:42');

  ui.setFollowing(true, 'Bob');
  s = getSnapshot();
  assert.equal(s.following, true);
  assert.equal(s.followName, 'Bob');
  assert.deepEqual(follows, [true]);
  ui.show(snapshot, 1000);
  assert.equal(getSnapshot().followWaiting, false);
  ui.show({ ...snapshot, entities: [] }, 1000);
  assert.equal(getSnapshot().followWaiting, true, 'an absent followed player is a waiting state');
  ui.show(snapshot, 1000);
  assert.equal(getSnapshot().followWaiting, false, 'a respawn clears the waiting state');
  ui.setFollowing(false);
  assert.equal(getSnapshot().followName, '');
  assert.equal(getSnapshot().followWaiting, false);
  assert.deepEqual(follows, [true, false]);

  ui.selectPlayerBySteamId('');
  assert.equal(getSnapshot().selectedSteamId, B, 'an empty steam id is ignored');
});

test('facade view toggles notify the view-change callback', () => {
  const ui = new ReplayUI();
  const changes: { showPlayers: boolean; playerGear: boolean }[] = [];
  ui.onViewChange = (view, labels) => { changes.push({ showPlayers: view.showPlayers, playerGear: labels.playerGear }); };
  ui.setViewKey('showPlayers', false);
  assert.equal(getSnapshot().view.showPlayers, false);
  ui.setPlayerLabelKey('playerGear', true);
  assert.equal(getSnapshot().playerLabels.playerGear, true);
  assert.deepEqual(changes, [{ showPlayers: false, playerGear: false }, { showPlayers: false, playerGear: true }]);
});

test('a new facade resets the store and dispose is idempotent', () => {
  const ui = new ReplayUI();
  ui.setPhase('ended');
  ui.setLogStatus('done');
  assert.equal(getSnapshot().phase, 'ended');

  let disposals = 0;
  const fresh = new ReplayUI(() => { disposals++; });
  const s = getSnapshot();
  assert.equal(s.phase, 'open');
  assert.equal(s.statusMessage, '');
  assert.equal(s.fps, '—');
  fresh.dispose();
  fresh.dispose();
  assert.equal(disposals, 1);
});
