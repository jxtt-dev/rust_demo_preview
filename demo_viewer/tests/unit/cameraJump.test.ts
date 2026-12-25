import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as THREE from 'three';
import { FlyCamera, jumpPose } from '../../src/scene/camera.ts';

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

/** Run with the few DOM objects the camera needs. `focus` sets the focused control. */
function withCamera(run: (camera: FlyCamera, dom: { focus(control: object | null): void; key(code: string): void }) => void): void {
  const before = { window: globalThis.window, document: globalThis.document };
  const page = Object.assign(new EventTarget(), { activeElement: null as object | null, hidden: false });
  const host = new EventTarget();
  Object.assign(globalThis, { window: host, document: page });
  const camera = new FlyCamera(new EventTarget() as HTMLCanvasElement, target => target !== null && target !== host);
  try {
    run(camera, {
      focus(control) { page.activeElement = control; },
      key(code) { host.dispatchEvent(Object.assign(new Event('keydown', { cancelable: true }), { code })); },
    });
  } finally {
    camera.dispose();
    Object.assign(globalThis, before);
  }
}

test('following continues while a control has focus', () => {
  withCamera((camera, dom) => {
    camera.setPosition([0, 0, 10]);
    camera.setOrbitTarget([0, 0, 0]);
    dom.focus({});
    camera.setOrbitTarget([100, 0, 0]);
    for (let i = 0; i < 200; i++) camera.update(0.05);
    assert.ok(Math.abs(camera.position[0] - 100) < 1e-3, `the camera follows to 100 m, got ${camera.position[0]}`);
  });
});

test('typing in a focused control does not fly the camera', () => {
  withCamera((camera, dom) => {
    dom.key('KeyW');
    camera.update(0.1);
    const flown = camera.position;
    assert.ok(flown[2] < -1, 'W flies forward without a focused control');
    dom.focus({});
    dom.key('KeyD');
    camera.update(0.1);
    assert.deepEqual(camera.position, flown);
  });
});
