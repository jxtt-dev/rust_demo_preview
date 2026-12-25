import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { endpointPosition, poseEndpoint, type PoseSample } from '../../src/replay/pose.ts';
import type { EntityState, PoseEndpoint, Transform, Vec3 } from '../../src/replay/types.ts';
import { WorldDiff } from '../../src/scene/worldDiff.ts';

const at = (x: number, changes: Partial<Transform> = {}): Transform => ({ position: [x, 0, 0], rotation: [0, 0, 0], space: 'unverified', positionSource: 'entity-position', rotationSource: 'entity-position', segment: 1, discontinuity: false, ...changes });
const sample = (tMs: number, transform: Transform): PoseSample => ({ tMs, transform });

test('a player in an unverified space moves between two samples', () => {
  const move = poseEndpoint('1:0', at(0), 100, sample(180, at(0.4)));
  assert.ok(move);
  assert.deepEqual([move.fromMs, move.toMs], [100, 180]);
  assert.equal(endpointPosition(move, 100)[0], 0);
  assert.equal(endpointPosition(move, 180)[0], 0.4);
  const middle = endpointPosition(move, 140)[0];
  assert.ok(middle > 0.1 && middle < 0.3, String(middle));
});

test('the speed does not jump at a recorded position, and no curve leaves the recorded range', () => {
  const samples = [0, 0.5, 0.8, 1.6, 1.6, 1.1].map((x, i) => sample(i * 80, at(x)));
  const moves: PoseEndpoint[] = [];
  for (let i = 0; i + 1 < samples.length; i++) {
    const move = poseEndpoint('1:0', samples[i].transform, samples[i].tMs, samples[i + 1], samples[i - 1], samples[i + 2]);
    if (move) moves.push(move);
  }
  for (const move of moves) {
    const [a, b] = [move.from.position![0]!, move.to.position![0]!];
    for (let t = move.fromMs; t <= move.toMs; t += 4) {
      const [x] = endpointPosition(move, t);
      assert.ok(x >= Math.min(a, b) - 1e-9 && x <= Math.max(a, b) + 1e-9, `${x} outside ${a}..${b}`);
    }
  }
  assert.deepEqual(moves[1].fromVelocity, moves[0].toVelocity);
  assert.deepEqual(moves[2].fromVelocity, moves[1].toVelocity);
});

test('a teleport and a respawn stay jumps', () => {
  assert.equal(poseEndpoint('1:0', at(0), 100, sample(180, at(60))), null);
  assert.equal(poseEndpoint('1:0', at(0), 0, sample(5000, at(10))), null, 'after a long pause');
  assert.equal(poseEndpoint('1:0', at(0), undefined, sample(180, at(0.4))), null, 'after a parent change');
  assert.equal(poseEndpoint('1:0', at(0), 100, sample(180, at(0.4, { discontinuity: true }))), null, 'marked jump');
});

test('a start after a pause is short, and a server pause in a run is crossed at running speed', () => {
  const start = poseEndpoint('1:0', at(0), 0, sample(5000, at(0.3)));
  assert.equal(start?.fromMs, 4900);
  const run = poseEndpoint('1:0', at(0.4), 80, sample(680, at(3.4)), sample(0, at(0)));
  assert.deepEqual([run?.fromMs, run?.toMs], [80, 680]);
});

test('a rocket moves from its spawn on', () => {
  const spawn = at(0, { positionSource: 'base-entity', rotationSource: 'base-entity', segment: 0 });
  assert.ok(poseEndpoint('1:0', spawn, 0, sample(60, at(2.4, { segment: 1, discontinuity: true }))));
});

test('poses behind the state follow the earlier movement', () => {
  const row = (x: number): EntityState => ({ entity: '1:0', components: { network: { prefabId: null, group: null }, transform: at(x) } });
  const move = (fromMs: number, a: number, b: number): PoseEndpoint => ({ entity: '1:0', fromMs, toMs: fromMs + 100, from: at(a), to: at(b) });
  const rest = { chat: [], activity: [], removed: [] }, diff = new WorldDiff(() => {}, () => false);
  const x = (): number => new THREE.Vector3().setFromMatrixPosition(diff.pose('1:0')!.matrix).x;
  diff.reset({ tMs: 50, afterSeq: 0, entities: [row(0)], endpoints: [move(0, 0, 1)], chat: [], activity: [] });
  assert.equal(x(), 0.5);
  diff.apply({ ...rest, tMs: 120, afterSeq: 1, changed: [row(1)], endpoints: [move(100, 1, 3)] }, undefined, 80);
  assert.ok(Math.abs(x() - 0.8) < 1e-9, 'the state is at 120 ms, the picture at 80 ms');
  diff.apply({ ...rest, tMs: 160, afterSeq: 1, changed: [], endpoints: [move(100, 1, 3)] }, undefined, 150);
  assert.equal(x(), 2);
  diff.apply({ ...rest, tMs: 260, afterSeq: 2, changed: [row(3)], endpoints: [] }, undefined, 190);
  assert.ok(Math.abs(x() - 2.8) < 1e-9);
  diff.apply({ ...rest, tMs: 280, afterSeq: 2, changed: [], endpoints: [] }, undefined, 240);
  assert.equal(x(), 3);
  assert.equal(diff.moving, false);
});

test('a new parent ends the movement in the old one', () => {
  const position: Vec3 = [5, 0, 0], diff = new WorldDiff(() => {}, () => false);
  const row = (parent: string | null): EntityState => ({ entity: '1:0', components: { network: { prefabId: null, group: null }, transform: { ...at(0), position }, ...(parent ? { parent: { networkId: '2', entity: parent, bone: null } } : {}) } });
  diff.reset({ tMs: 50, afterSeq: 0, entities: [row(null)], endpoints: [{ entity: '1:0', fromMs: 0, toMs: 100, from: at(0), to: at(1) }], chat: [], activity: [] });
  diff.apply({ tMs: 90, afterSeq: 1, changed: [row('2:0')], removed: [], endpoints: [], chat: [], activity: [] }, undefined, 60);
  assert.equal(new THREE.Vector3().setFromMatrixPosition(diff.pose('1:0')!.matrix).x, 5);
});

test('without smoothing every recorded position shows at once', () => {
  const row = (x: number): EntityState => ({ entity: '1:0', components: { network: { prefabId: null, group: null }, transform: at(x) } });
  const endpoints: PoseEndpoint[] = [{ entity: '1:0', fromMs: 0, toMs: 100, from: at(0), to: at(1) }], diff = new WorldDiff(() => {}, () => false);
  const x = (): number => new THREE.Vector3().setFromMatrixPosition(diff.pose('1:0')!.matrix).x;
  diff.reset({ tMs: 50, afterSeq: 0, entities: [row(0)], endpoints, chat: [], activity: [] });
  assert.equal(x(), 0.5);
  assert.equal(diff.setSmooth(false), true);
  diff.apply({ tMs: 50, afterSeq: 0, changed: [], removed: [], endpoints, chat: [], activity: [] });
  assert.equal(x(), 0);
  diff.apply({ tMs: 110, afterSeq: 1, changed: [row(1)], removed: [], endpoints: [], chat: [], activity: [] }, undefined, 80);
  assert.equal(x(), 1);
  diff.setSmooth(true);
  diff.apply({ tMs: 120, afterSeq: 1, changed: [], removed: [], endpoints: [{ entity: '1:0', fromMs: 100, toMs: 200, from: at(1), to: at(2) }], chat: [], activity: [] }, undefined, 150);
  assert.equal(x(), 1.5);
});
