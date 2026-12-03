import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { jumpPose } from '../../src/scene/camera.ts';

function forwardOf(quaternion: THREE.Quaternion): THREE.Vector3 {
  return new THREE.Vector3(0, 0, -1).applyQuaternion(quaternion);
}

test('jumpPose places the camera 2 m behind the target, facing it', () => {
  const pose = jumpPose(new THREE.Quaternion(), [5, 6, 7]);
  assert.deepEqual(pose.position, [5, 6, 9]);
  const forward = forwardOf(pose.quaternion);
  assert.ok(Math.abs(forward.x) < 1e-9 && Math.abs(forward.y) < 1e-9 && Math.abs(forward.z + 1) < 1e-9);
});

test('jumpPose preserves an arbitrary view direction', () => {
  const orientation = new THREE.Quaternion().setFromEuler(new THREE.Euler(-0.2, 0.7, 0, 'YXZ'));
  const target: [number, number, number] = [-3, 1, 4];
  const pose = jumpPose(orientation, target);
  const distance = new THREE.Vector3(...pose.position).distanceTo(new THREE.Vector3(...target));
  assert.ok(Math.abs(distance - 2) < 1e-9);
  assert.ok(forwardOf(orientation).dot(forwardOf(pose.quaternion)) > 1 - 1e-9);
});

test('jumpPose rejects a non-finite target', () => {
  assert.throws(() => jumpPose(new THREE.Quaternion(), [NaN, 0, 0]), RangeError);
});
