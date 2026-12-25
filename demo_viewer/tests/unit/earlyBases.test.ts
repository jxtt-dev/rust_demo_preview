import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { EarlyBaseFinder, EARLY_LIMIT_MS, ID_MARGIN, readEarlyBases, type EarlySource } from '../../src/replay/earlyBases.ts';
import { ReplayArchive } from '../../src/replay/archive.ts';
import type { Components, EarlyEntity, ReplayEvent, SpawnEvent, TimelineEntryIndex } from '../../src/replay/types.ts';
import { EarlyBases, isFixedPart } from '../../src/scene/earlyBases.ts';
import { ViewState } from '../../src/scene/viewState.ts';
import type { AssetCatalog } from '../../src/scene/assets.ts';
import { archiveBlob } from './conformance.ts';
import { Assets, catalog as base, entity, player, tick, wall } from './sceneFixtures.ts';

const NEWEST = 1_000_000;
const OLD = NEWEST - ID_MARGIN;
const source = { record: 0, offset: 0, rawType: 0, subEvent: 0 };
let seq = 0;

function spawn(id: number, tMs: number, extra: Partial<Components> = {}, generation = 0): SpawnEvent {
  const row = entity(`${id}:${generation}`);
  return { kind: 'entity.spawn', tMs, seq: ++seq, source, entity: row.entity, components: { ...row.components, combat: { state: 0, health: 100, maxHealth: null, maxHealthOverride: null }, ...extra } };
}

/** The first moment of a recording: one entity with the newest ID. */
const opening = (): ReplayEvent[] => [spawn(NEWEST, 0, { player: { steamId: '1', name: null } })];
/** Read events and return the objects that they complete. */
function add(finder: EarlyBaseFinder, events: readonly ReplayEvent[]): EarlyEntity[] {
  for (const event of events) finder.read(event);
  return finder.take();
}
const names = (rows: readonly { entity: string }[]): string[] => rows.map(row => row.entity);

test('only fixed objects with an old ID and one lifetime are early', () => {
  const finder = new EarlyBaseFinder();
  const parent = { networkId: '5', entity: '5:0', bone: 0 };
  const rows = add(finder, [
    ...opening(),
    spawn(OLD, 1000),
    spawn(OLD + 1, 1000),
    spawn(10, 1000, {}, 1),
    spawn(11, 1000, { parent }),
    spawn(12, 1000, { combat: undefined }),
    spawn(13, 1000, { transform: undefined }),
    spawn(14, 1000),
    { kind: 'entity.patch', tMs: 1100, seq: ++seq, source, entity: '14:0', set: { transform: entity().components.transform! }, clear: [] },
    spawn(15, 1200, { inventory: { main: null, belt: null, wear: null } }),
    spawn(16, 2500),
  ]);
  assert.deepEqual(names(rows), [`${OLD}:0`, '15:0'], 'the second interval has not ended');
  assert.deepEqual(Object.keys(rows[1].components).sort(), ['building', 'network', 'skin', 'transform'], 'only what the picture needs');
  assert.equal(rows[1].tMs, 1200);
});

test('the phase ends with the first quiet interval or at the limit', () => {
  const busy = (from: number, count: number): ReplayEvent[] => Array.from({ length: count }, (_, i) => spawn(100 + from + i, from));
  const finder = new EarlyBaseFinder();
  let rows = add(finder, [...opening(), ...busy(500, 20), ...busy(2500, 2), ...busy(4500, 1), ...busy(6500, 20)]);
  assert.equal(rows.length, 22, 'one object after twenty is the end, and later objects came into range');
  assert.ok(finder.done);
  assert.deepEqual(add(finder, busy(8500, 5)), []);

  const steady = new EarlyBaseFinder();
  rows = add(steady, opening());
  for (let t = 1000; t < EARLY_LIMIT_MS + 20_000; t += 1000) rows.push(...add(steady, [spawn(1000 + t, t)]));
  assert.ok(steady.done && rows.every(row => row.tMs < EARLY_LIMIT_MS));
  assert.equal(rows.at(-1)?.tMs, EARLY_LIMIT_MS - 1000);
});

test('the start of a growing recording is read as it arrives', async () => {
  const chunks = [[...opening(), spawn(1, 500)], [spawn(2, 3000)]];
  const events: TimelineEntryIndex[] = [];
  const grow = (): void => {
    const rows = chunks[events.length];
    if (rows) events.push({ path: String(events.length), bytes: 0, records: rows.length, firstTMs: rows[0].tMs, lastTMs: rows.at(-1)!.tMs, firstSeq: rows[0].seq, lastSeq: rows.at(-1)!.seq } as TimelineEntryIndex);
  };
  const waits: number[] = [];
  const recording: EarlySource = {
    manifest: { durationMs: 5000, events },
    scan: (index, reader) => { chunks[Number(index.path)].forEach(event => reader.read(event)); return Promise.resolve(); },
    waitFor: tMs => { waits.push(tMs); grow(); return Promise.resolve(); },
  };
  const sent: string[][] = [];
  await readEarlyBases(recording, rows => sent.push(names(rows)), () => true);
  assert.deepEqual(sent, [['1:0'], ['2:0']]);
  assert.ok(waits.length <= 4 && waits.every(tMs => tMs <= 5000), 'waiting ends with the recording');

  events.length = 0;
  sent.length = 0;
  let open = true;
  await readEarlyBases({ ...recording, scan: () => { open = false; return Promise.resolve(); } }, rows => sent.push(names(rows)), () => open);
  assert.deepEqual(sent, [], 'a closed recording sends nothing');
});

const box = 77, item = 78, crate = 79;
const catalog: AssetCatalog = {
  ...base,
  prefabs: {
    ...base.prefabs,
    [box]: { name: 'box.wooden.large', path: 'assets/prefabs/deployable/large wood storage/box.wooden.large.prefab', category: 'deployable', kind: 'none' },
    [item]: { name: 'generic_world', path: 'assets/prefabs/misc/burlap sack/generic_world.prefab', category: 'deployable', kind: 'none' },
    [crate]: { name: 'codelockedhackablecrate', path: 'assets/prefabs/deployable/chinooklockedcrate/codelockedhackablecrate.prefab', category: 'deployable', kind: 'none' },
  },
};

test('dropped items, crates, players, and unknown prefabs are no part of a base', () => {
  assert.deepEqual([wall, box].map(id => isFixedPart(catalog, id)), [true, true]);
  assert.deepEqual([item, crate, player, 12345, null].map(id => isFixedPart(catalog, id)), [false, false, false, false, false]);
});

const early = (id: number, at: number, x = 0, prefab = wall): EarlyEntity => ({ ...entity(`${id}:0`, prefab, [x, 0, 0]), tMs: at * 1000, seq: at });
const camera = new THREE.Vector3(0, 0, 0);
const view = () => new ViewState().viewToggles({ visible: true, material: 'surface', wireframe: false });
const shown = (layer: EarlyBases): string[] => [...layer.entities].map(row => row.entity).sort();

test('an object leaves the layer when its row arrives, and a jump back returns it', () => {
  const group = new THREE.Group();
  const layer = new EarlyBases(group, catalog, new Assets(), view());
  layer.add([early(1, 10), early(2, 20), early(3, 30, 0, item)]);
  assert.equal(layer.step(camera), false, 'nothing shows before the first picture');
  layer.setCursor(0);
  assert.equal(layer.step(camera), true);
  assert.deepEqual(shown(layer), ['1:0', '2:0']);
  assert.equal([...layer.entities].find(row => row.entity === '1:0')?.name, 'wall (recorded from 0:10)');
  assert.equal(layer.step(camera), false);

  layer.setCursor(9);
  assert.deepEqual(shown(layer), ['1:0', '2:0']);
  layer.setCursor(10);
  assert.deepEqual(shown(layer), ['2:0']);
  layer.setCursor(20);
  assert.deepEqual(shown(layer), []);
  assert.equal(group.children.length, 0, 'an empty layer costs nothing');

  layer.setCursor(15);
  layer.step(camera);
  assert.deepEqual(shown(layer), ['2:0']);
  layer.setCursor(40);
  layer.add([early(4, 35), early(5, 50)]);
  layer.step(camera);
  assert.deepEqual(shown(layer), ['5:0'], 'a late report does not bring back what has arrived');
  layer.dispose();
  assert.equal(group.children.length, 0);
});

test('the setting and the view toggles act at once', async () => {
  const group = new THREE.Group();
  const layer = new EarlyBases(group, catalog, new Assets(), { ...view(), showBuildings: false });
  layer.add([early(1, 10), early(2, 10, 0, box)]);
  layer.setCursor(0);
  layer.step(camera);
  await tick();
  const drawn = (): number => group.children.reduce((sum, child) => sum + child.children.reduce((n, mesh) => n + ((mesh as THREE.InstancedMesh).count ?? 0), (child as THREE.InstancedMesh).count ?? 0), 0);
  const without = drawn();
  layer.setView(view());
  assert.ok(drawn() > without, 'buildings show again');
  layer.setView({ ...view(), earlyBases: false });
  assert.equal(group.children.length, 0);
  assert.equal(layer.step(camera), false);
  layer.setView(view());
  layer.step(camera);
  assert.deepEqual(shown(layer), ['1:0', '2:0']);
});

test('the nearest objects come first', () => {
  const layer = new EarlyBases(new THREE.Group(), catalog, new Assets(), view());
  const times = [0, 0, 100];
  const now = performance.now.bind(performance);
  // Native X is mirrored in the picture, so the camera at -1300 is next to x = 1200.
  layer.add(Array.from({ length: 1200 }, (_, i) => early(i + 1, 10, i)));
  layer.setCursor(0);
  performance.now = () => times.shift() ?? 1000;
  try { layer.step(new THREE.Vector3(-1300, 0, 0)); } finally { performance.now = now; }
  assert.deepEqual(shown(layer).map(key => parseInt(key, 10)).sort((a, b) => a - b), Array.from({ length: shown(layer).length }, (_, i) => 1201 - shown(layer).length + i));
  assert.ok(shown(layer).length < 1200, 'one frame places a part');
});

test('a scan of an archive gives the spawns and the watched patches', async () => {
  const archive = await ReplayArchive.open(await archiveBlob());
  try {
    for (const cached of [false, true]) for (const index of archive.manifest.events) {
      const seen: ReplayEvent[] = [];
      await archive.scan(index, { read: event => { seen.push(event); }, watches: () => true });
      const all = await archive.events(index);
      assert.deepEqual(seen, all, cached ? 'cached rows' : 'rows whose kind is not first');
    }
  } finally {
    await archive.close();
  }
});
