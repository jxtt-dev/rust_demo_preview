import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  UNKNOWN_NAME, summarizeEntities, entityById, equipmentDescription, healthText, heldItemDescription,
  identityKind, isSteamId, latestName, playerStatus, rosterRows, selectedRoster,
} from '../../src/state/players.ts';
import type { Components, EntityState, PlayerCatalog, PlayerObservation, Snapshot } from '../../src/replay/types.ts';
import { fixture } from './conformance.ts';

function playerRow(entity: string, steamId: string | null, name: string | null, extras: Partial<Components> = {}): EntityState {
  return { entity, components: { network: { prefabId: null, group: null }, player: { steamId, name }, ...extras } };
}
function snapshotOf(entities: EntityState[]): Snapshot {
  return { tMs: 1000, afterSeq: 0, entities, chat: [], endpoints: [], activity: [] };
}
const observation = (entity: string | null, name: string | null): PlayerObservation => ({ tMs: 0, seq: 1, entity, name });

test('latestName resolves names at a point in time and stays null for none', () => {
  const observations = fixture.players.players[0].observations;
  assert.equal(latestName(observations, 0), 'Example Ω');
  assert.equal(latestName(observations, 999), 'Example Ω');
  assert.equal(latestName(observations, 1000), 'Example β');
  assert.equal(latestName(observations, 31000), 'Example β');
  assert.equal(latestName([], 0), null);
});

test('identityKind separates players, NPCs, and chat-only identities', () => {
  assert.equal(isSteamId('76561190000000001'), true);
  assert.equal(isSteamId('76561191111111111'), true);
  for (const id of ['5680', '5905', '', '7656119', '86561190000000001']) assert.equal(isSteamId(id), false);
  const observations = (entities: (string | null)[]): Parameters<typeof identityKind>[1] =>
    entities.map((entity, i) => ({ tMs: i, seq: i + 1, entity, name: i === 0 ? 'name' : null }));
  assert.equal(identityKind('76561190000000001', observations(['1001:0'])), 'player');
  assert.equal(identityKind('76561190000000001', observations([null, '1001:0'])), 'player');
  assert.equal(identityKind('76561190000000001', observations([null])), 'other');
  assert.equal(identityKind('76561190000000001', observations([null, null])), 'other');
  assert.equal(identityKind('5680', observations(['1002:0'])), 'npc');
  assert.equal(identityKind('3680', observations([null])), 'npc');
  assert.equal(identityKind('7656119', observations(['1002:0'])), 'npc');
});

const A = '76561190000000001';
const B = '76561190000000002';
const C = '76561190000000003';

test('summarizeEntities keys only rows that carry a known player steam id', () => {
  const plain: EntityState = { entity: '9:0', components: { network: { prefabId: 1, group: null } } };
  const { active } = summarizeEntities(snapshotOf([playerRow('2:0', B, 'Live'), playerRow('3:0', null, 'Pending'), plain]));
  assert.deepEqual([...active.keys()], [B]);
  assert.equal(active.get(B)!.entity, '2:0');
});

test('entityById finds a row in one snapshot and returns null for a miss or no snapshot', () => {
  const snapshot = snapshotOf([playerRow('1:0', A, 'Alice')]);
  assert.equal(entityById(snapshot, '1:0')?.entity, '1:0');
  assert.equal(entityById(snapshot, 'missing'), null);
  assert.equal(entityById(null, '1:0'), null);
});

test('a pending player joins the roster only after its steam id arrives', () => {
  const players: PlayerCatalog = { players: [{ steamId: A, observations: [observation('1:0', 'Alice')] }] };
  const pendingSnapshot = snapshotOf([playerRow('1:0', null, 'Alice')]);
  const { active: pendingActive } = summarizeEntities(pendingSnapshot);
  assert.equal(pendingActive.size, 0);
  const before = rosterRows(players, new Map(), pendingSnapshot, pendingActive);
  assert.deepEqual(before.map(row => [row.steamId, row.entity, row.absent]), [[A, null, true]]);

  const boundSnapshot = snapshotOf([playerRow('1:0', A, 'Alice')]);
  const { active: boundActive } = summarizeEntities(boundSnapshot);
  const after = rosterRows(players, new Map(), boundSnapshot, boundActive);
  assert.deepEqual(after.map(row => [row.steamId, row.entity, row.absent]), [[A, '1:0', false]]);
  assert.ok(!after.some(row => row.steamId === '0'));
  assert.ok(!before.some(row => row.steamId === '0'));
});

test('rosterRows merges catalog identities with live entities', () => {
  const players: PlayerCatalog = { players: [
    { steamId: A, observations: [observation(null, 'Chatter')] },
    { steamId: B, observations: [observation('2:0', 'Earlier')] },
  ] };
  const { active } = summarizeEntities(snapshotOf([
    playerRow('2:0', B, 'Live', { affiliation: { clanId: '42', teamId: null }, combat: { state: 0, health: 40, maxHealth: 100, maxHealthOverride: null } }),
    playerRow('3:0', '5680', null),
    playerRow('4:0', C, 'Solo'),
  ]));
  const rows = rosterRows(players, new Map(), snapshotOf([...active.values()]), active);
  const byId = new Map(rows.map(row => [row.steamId, row]));

  assert.equal(rows.length, 4);
  assert.deepEqual(byId.get(A), { steamId: A, name: 'Chatter', entity: null, absent: true, clanId: null, kind: 'other' });
  assert.deepEqual(byId.get(B), { steamId: B, name: 'Live', entity: '2:0', absent: false, clanId: '42', kind: 'player' });
  assert.equal(byId.get('5680')!.name, UNKNOWN_NAME);
  assert.equal(byId.get('5680')!.kind, 'npc');
  assert.equal(byId.get(C)!.kind, 'player');
  assert.equal(byId.get(C)!.absent, false);

  assert.equal(rosterRows(null, new Map(), null, active).length, 0, 'no snapshot yields no rows');
  assert.equal(selectedRoster(rows, B)!.name, 'Live');
  assert.equal(selectedRoster(rows, null), null);
  assert.equal(selectedRoster(rows, 'unknown'), null);
});

test('a live entity decides the roster kind even when the catalog has no entity', () => {
  const players: PlayerCatalog = { players: [
    { steamId: A, observations: [observation(null, 'Chat only')] },
    { steamId: '5680', observations: [observation(null, null)] },
  ] };
  const { active } = summarizeEntities(snapshotOf([playerRow('1:0', A, 'Live'), playerRow('2:0', '5680', 'Scientist')]));
  const rows = rosterRows(players, new Map<string, 'other' | 'npc'>([[A, 'other'], ['5680', 'npc']]), snapshotOf([...active.values()]), active);
  const byId = new Map(rows.map(row => [row.steamId, row]));
  assert.equal(byId.get(A)!.kind, 'player');
  assert.equal(byId.get('5680')!.kind, 'npc');
});

test('playerStatus reports live, wounded, and absent states only', () => {
  const { active } = summarizeEntities(snapshotOf([
    playerRow('1:0', A, 'P', { combat: { state: 0, health: 80, maxHealth: 100, maxHealthOverride: null } }),
    playerRow('2:0', B, 'W', { combat: { state: 0, health: 49, maxHealth: 100, maxHealthOverride: null } }),
    playerRow('3:0', C, 'No health'),
  ]));
  const rows = rosterRows(null, new Map(), snapshotOf([...active.values()]), active);
  const byId = new Map(rows.map(row => [row.steamId, row]));
  assert.deepEqual(playerStatus(byId.get(A)!, active), { text: 'alive', cls: 'alive' });
  assert.deepEqual(playerStatus(byId.get(B)!, active), { text: 'wounded', cls: 'wounded' });
  assert.deepEqual(playerStatus({ ...byId.get(A)!, absent: true }, active), { text: 'absent', cls: 'absent' });
  assert.deepEqual(playerStatus({ ...byId.get(A)!, kind: 'other' }, active), { text: '—', cls: 'absent' });
  assert.equal(playerStatus({ ...byId.get(A)!, kind: 'npc' }, active), null);
  assert.equal(playerStatus(byId.get(C)!, active), null, 'a live player without health has no status');
});

test('inspector description helpers format held items, mounts, and health', () => {
  const inventory: Components['inventory'] = { main: null, wear: null, belt: { uid: '9', slots: 1, items: [
    { uid: '10', itemId: 7, slot: 0, amount: 1, skinId: null, shortname: 'ammo.rifle', displayName: '5.56 Rifle Ammo' },
    { uid: '11', itemId: 8, slot: 1, amount: 1, skinId: null, shortname: null, displayName: null },
  ] } };
  assert.equal(heldItemDescription(null, inventory), 'none or unknown');
  assert.equal(heldItemDescription('10', inventory), '5.56 Rifle Ammo (ammo.rifle)');
  assert.equal(heldItemDescription('11', inventory), '8');
  assert.equal(heldItemDescription('99', inventory), '99');
  assert.equal(heldItemDescription('99', undefined), '99');

  assert.equal(equipmentDescription(undefined, null), 'absent');
  assert.equal(equipmentDescription({ mountedId: null, mountedEntity: null, underwear: null, respawnId: null }, null), 'not mounted');
  assert.equal(equipmentDescription({ mountedId: '5', mountedEntity: '5:0', underwear: null, respawnId: null }, 'Horse'), 'mounted entity Horse (5:0)');
  assert.equal(equipmentDescription({ mountedId: '5', mountedEntity: '5:0', underwear: null, respawnId: null }, null), 'mounted entity 5:0');

  assert.equal(healthText(null, null), 'unknown');
  assert.equal(healthText(50, null), '50.00');
  assert.equal(healthText(50, 100), '50.00 / 100.00');
  assert.equal(healthText(50, 0), '50.00');
});
