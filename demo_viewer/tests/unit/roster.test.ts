import assert from 'node:assert/strict';
import { test } from 'node:test';
import { buildRoster, rosterGroupOpens, rosterOpenTrigger } from '../../src/state/players.ts';
import type { PlayerCatalog, Snapshot, EntityState, Components } from '../../src/replay/types.ts';
import { NO_CLAN_KEY } from '../../src/utils.ts';
import { rosterSummary } from '../../src/components/rosterSummary.ts';

test('a search opens every group that holds a match', () => {
  const base = { requested: false, hasQuery: false, focused: true, isFocus: false, noClan: true };
  assert.equal(rosterGroupOpens(base), false);
  assert.equal(rosterGroupOpens({ ...base, hasQuery: true }), true);
  assert.equal(rosterGroupOpens({ ...base, hasQuery: true, noClan: false }), true);
  assert.equal(rosterGroupOpens({ ...base, requested: true }), true);
});

test('the demo focus opens only the focused clan', () => {
  const base = { requested: false, hasQuery: false, focused: true, isFocus: false, noClan: true };
  assert.equal(rosterGroupOpens({ ...base, isFocus: true }), true);
  assert.equal(rosterGroupOpens({ ...base, isFocus: false, noClan: false }), false);
  assert.equal(rosterGroupOpens({ ...base, focused: false, noClan: false }), true);
});

test('the open trigger changes with the query, so a search re-opens without a remount', () => {
  assert.equal(rosterOpenTrigger(0, ''), '0|');
  assert.notEqual(rosterOpenTrigger(0, ''), rosterOpenTrigger(0, 'a'));
  assert.notEqual(rosterOpenTrigger(0, ''), rosterOpenTrigger(1, ''));
});

function playerRow(entity: string, steamId: string | null, name: string | null, extras: Partial<Components> = {}): EntityState {
  return { entity, components: { network: { prefabId: null, group: null }, player: { steamId, name }, ...extras } };
}

const A = '76561190000000001';
const B = '76561190000000002';
const C = '76561190000000003';
const D = '76561190000000004';
const F = '76561190000000005';

function rosterFixture(): { players: PlayerCatalog; snapshot: Snapshot } {
  const entities = [
    playerRow('1:0', A, 'Alice', { affiliation: { clanId: '42', teamId: null }, combat: { state: 0, health: 40, maxHealth: 100, maxHealthOverride: null } }),
    playerRow('2:0', B, 'Zed', { affiliation: { clanId: '7', teamId: null } }),
    playerRow('3:0', C, 'bob', { affiliation: { clanId: '7', teamId: null } }),
    playerRow('4:0', F, 'NoClanGuy'),
    playerRow('5:0', '5680', 'Scientist'),
  ];
  const players: PlayerCatalog = { players: [
    { steamId: A, observations: [{ tMs: 0, seq: 1, entity: '1:0', name: 'Alice' }] },
    { steamId: B, observations: [{ tMs: 0, seq: 2, entity: '2:0', name: 'Zed' }] },
    { steamId: C, observations: [{ tMs: 0, seq: 3, entity: '3:0', name: 'bob' }] },
    { steamId: D, observations: [{ tMs: 0, seq: 4, entity: null, name: 'Dave' }] },
    { steamId: F, observations: [{ tMs: 0, seq: 5, entity: '4:0', name: 'NoClanGuy' }] },
  ] };
  return { players, snapshot: { tMs: 1000, afterSeq: 0, entities, chat: [], endpoints: [], activity: [] } };
}

test('buildRoster splits clans, NPCs, chat-only identities, and the no-clan group', () => {
  const { players, snapshot } = rosterFixture();
  const active = new Map(snapshot.entities.filter(row => row.components.player?.steamId).map(row => [row.components.player!.steamId!, row]));
  const groups = buildRoster(players, new Map(), snapshot, active, '');
  assert.deepEqual(groups.keys, ['7', '42', NO_CLAN_KEY]);
  assert.deepEqual(groups.clans.get('7')!.map(row => row.name), ['bob', 'Zed']);
  assert.equal(groups.clans.get('42')![0].statusText, 'wounded');
  assert.deepEqual(groups.npcs.map(row => row.name), ['Scientist']);
  assert.deepEqual(groups.others.map(row => row.name), ['Dave']);
});

test('buildRoster filters every group by name or Steam ID', () => {
  const { players, snapshot } = rosterFixture();
  const active = new Map(snapshot.entities.filter(row => row.components.player?.steamId).map(row => [row.components.player!.steamId!, row]));
  assert.deepEqual(buildRoster(players, new Map(), snapshot, active, 'bob').keys, ['7']);
  assert.deepEqual(buildRoster(players, new Map(), snapshot, active, 'dave').others.map(row => row.name), ['Dave']);
  assert.deepEqual(buildRoster(players, new Map(), snapshot, active, D).others.map(row => row.steamId), [D]);
  assert.deepEqual(buildRoster(players, new Map(), snapshot, active, 'alice').keys, ['42']);
});

test('buildRoster yields no rows without a snapshot', () => {
  const { players } = rosterFixture();
  assert.deepEqual(buildRoster(players, new Map(), null, new Map(), ''), { keys: [], clans: new Map(), npcs: [], others: [] });
});

test('rosterSummary counts real clans and uses singular and plural forms', () => {
  const { players, snapshot } = rosterFixture();
  const active = new Map(snapshot.entities.filter(row => row.components.player?.steamId).map(row => [row.components.player!.steamId!, row]));
  assert.equal(rosterSummary(buildRoster(players, new Map(), snapshot, active, '')), '2 clans · 6 players');
  assert.equal(rosterSummary(buildRoster(players, new Map(), snapshot, active, 'alice')), '1 clan · 1 player');
  assert.equal(rosterSummary(buildRoster(players, new Map(), snapshot, active, 'noclanguy')), '0 clans · 1 player');
});
