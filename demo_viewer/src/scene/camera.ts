import * as THREE from 'three';

const MOVE_KEYS = new Set(['KeyW', 'KeyA', 'KeyS', 'KeyD', 'ShiftLeft', 'ShiftRight', 'ControlLeft', 'ControlRight']);
const JUMP_DISTANCE = 2;
/** Default fly speed in metres per second and default vertical field of view in
 * degrees. The Camera panel shows the same defaults. */
export const DEFAULT_CAMERA_SPEED = 25;
export const DEFAULT_CAMERA_FOV = 60;

/** Look rotation in radians per dragged pixel in free-fly and orbit mode. */
const FLY_LOOK_SENSITIVITY = 0.0032;
const ORBIT_LOOK_SENSITIVITY = 0.005;
/** Orbit zoom distance bounds in metres. */
const ORBIT_MIN_DISTANCE = 1.5;
const ORBIT_MAX_DISTANCE = 60;
/** Pitch clamp: stay just short of straight up or straight down, where the yaw
 * axis is undefined and the view flips. */
const FLY_PITCH_LIMIT = Math.PI / 2 - 0.01;
const ORBIT_PITCH_LIMIT = Math.PI / 2 - 0.02;

/** Pose 2 m behind the target along the given view orientation, looking at
 * the target. Deterministic and side-effect free; unit-tested. */
export function jumpPose(
  orientation: THREE.Quaternion,
  target: [number, number, number],
): { position: [number, number, number]; quaternion: THREE.Quaternion } {
  if (!target.every(Number.isFinite)) throw new RangeError('jump target must be finite');
  const forward = new THREE.Vector3(0, 0, -1).applyQuaternion(orientation);
  const position = new THREE.Vector3().fromArray(target).addScaledVector(forward, -JUMP_DISTANCE);
  const quaternion = new THREE.Quaternion().setFromRotationMatrix(
    new THREE.Matrix4().lookAt(position, new THREE.Vector3().fromArray(target), new THREE.Vector3(0, 1, 0)),
  );
  return { position: [position.x, position.y, position.z], quaternion };
}

/** Independent fly controls. Call update while paused as well as during playback.
 * Drag with either mouse button to look. WASD flies; Shift rises; Ctrl descends.
 * The scene owns framing/lookAt, viewport aspect, and terrain controls.
 */
export class FlyCamera {
  readonly camera = new THREE.PerspectiveCamera(DEFAULT_CAMERA_FOV, 1, 0.1, 30_000);
  private readonly canvas: HTMLCanvasElement;
  private readonly isEditing: (target: unknown) => boolean;
  private readonly listeners = new AbortController();
  private readonly keys = new Set<string>();
  private readonly euler = new THREE.Euler(0, 0, 0, 'YXZ');
  private readonly move = new THREE.Vector3();
  private readonly forward = new THREE.Vector3();
  private readonly right = new THREE.Vector3();
  private pointer: number | null = null;
  private lastX = 0;
  private lastY = 0;
  private speedValue = DEFAULT_CAMERA_SPEED;
  private disposed = false;
  // Orbit (follow) mode: the camera circles the focus point at a distance;
  // drag adjusts yaw/pitch, the wheel zooms. Free-fly input is suspended.
  private orbitOn = false;
  private readonly orbitTarget = new THREE.Vector3(); // desired focus (player spot)
  private readonly orbitFocus = new THREE.Vector3();  // smoothed focus the rig tracks
  private readonly orbitOffset = new THREE.Vector3();
  private orbitYaw = 0;
  private orbitPitch = 0;
  private orbitDistance = 6;

  constructor(canvas: HTMLCanvasElement, isEditing: (target: unknown) => boolean) {
    this.canvas = canvas;
    this.isEditing = isEditing;
    const signal = this.listeners.signal;
    canvas.addEventListener('contextmenu', event => event.preventDefault(), { signal });
    canvas.addEventListener('pointerdown', event => {
      if (event.button !== 0 && event.button !== 2) return;
      // Suppress native text selection/drag first: setPointerCapture below
      // can throw for a dead pointer, which must not skip this.
      event.preventDefault();
      this.pointer = event.pointerId;
      this.lastX = event.clientX;
      this.lastY = event.clientY;
      this.euler.setFromQuaternion(this.camera.quaternion, 'YXZ');
      try {
        canvas.setPointerCapture(event.pointerId);
      } catch (error) {
        // The pointer is already inactive. The drag still tracks over the canvas.
        console.warn('camera pointer capture unavailable', error);
      }
      // A click in the scene ends UI typing without changing the UI's tab order.
      if (this.isEditing(document.activeElement)) (document.activeElement as HTMLElement).blur();
    }, { signal });
    canvas.addEventListener('pointermove', event => {
      if (this.pointer !== event.pointerId) return;
      if (this.orbitOn) {
        this.orbitYaw -= (event.clientX - this.lastX) * ORBIT_LOOK_SENSITIVITY;
        this.orbitPitch = THREE.MathUtils.clamp(this.orbitPitch - (event.clientY - this.lastY) * ORBIT_LOOK_SENSITIVITY, -ORBIT_PITCH_LIMIT, ORBIT_PITCH_LIMIT);
        this.applyOrbit();
      } else {
        this.euler.y -= (event.clientX - this.lastX) * FLY_LOOK_SENSITIVITY;
        this.euler.x = THREE.MathUtils.clamp(this.euler.x - (event.clientY - this.lastY) * FLY_LOOK_SENSITIVITY, -FLY_PITCH_LIMIT, FLY_PITCH_LIMIT);
        this.camera.quaternion.setFromEuler(this.euler);
      }
      this.lastX = event.clientX;
      this.lastY = event.clientY;
    }, { signal });
    canvas.addEventListener('pointerup', this.stopPointer, { signal });
    canvas.addEventListener('pointercancel', this.stopPointer, { signal });
    canvas.addEventListener('lostpointercapture', this.stopPointer, { signal });
    // Without pointer capture the pointerup can arrive outside the canvas. End
    // the drag on pointerleave so a lost capture cannot leave it stuck.
    canvas.addEventListener('pointerleave', this.stopPointer, { signal });
    canvas.addEventListener('wheel', event => {
      if (!this.orbitOn) return;
      event.preventDefault();
      this.orbitDistance = Math.min(ORBIT_MAX_DISTANCE, Math.max(ORBIT_MIN_DISTANCE, this.orbitDistance * Math.exp(event.deltaY * 0.001)));
      this.applyOrbit();
    }, { signal, passive: false });
    window.addEventListener('keydown', event => {
      if (this.isEditing(event.target) || this.isEditing(document.activeElement) || event.altKey || event.metaKey) return;
      // Ctrl and Meta belong to browser shortcuts for letter keys (Ctrl+W, Ctrl+S).
      const controlKey = event.code === 'ControlLeft' || event.code === 'ControlRight';
      if (event.ctrlKey && !controlKey) {
        // The held Ctrl belongs to a shortcut, not to descend.
        this.keys.delete('ControlLeft');
        this.keys.delete('ControlRight');
        return;
      }
      if (MOVE_KEYS.has(event.code)) {
        this.keys.add(event.code);
        event.preventDefault();
      }
    }, { signal });
    window.addEventListener('keyup', event => {
      this.keys.delete(event.code);
    }, { signal });
    window.addEventListener('blur', this.clearInput, { signal });
    document.addEventListener('focusin', event => {
      if (this.isEditing(event.target)) this.clearInput();
    }, { signal });
    document.addEventListener('visibilitychange', () => {
      if (document.hidden) this.clearInput();
    }, { signal });
  }

  get speed(): number { return this.speedValue; }

  set speed(value: number) {
    if (!Number.isFinite(value) || value < 0) throw new RangeError('camera speed must be finite and nonnegative');
    this.speedValue = value;
  }

  get fov(): number { return this.camera.fov; }

  set fov(value: number) {
    if (!Number.isFinite(value) || value <= 0 || value >= 180) throw new RangeError('camera fov must be finite and within (0, 180)');
    if (value === this.camera.fov) return;
    this.camera.fov = value;
    // The scene's resize handler owns the aspect ratio; only the fov changes here.
    this.camera.updateProjectionMatrix();
  }

  get position(): [number, number, number] {
    return this.camera.position.toArray();
  }

  setPosition(value: [number, number, number]): void {
    if (!value.every(Number.isFinite)) throw new RangeError('camera position must be finite');
    this.camera.position.fromArray(value);
  }

  /** Jump to 2 m from the target, keeping the current view direction. In
   * orbit mode the focus snaps to the target and the distance resets. */
  frameTarget(value: [number, number, number]): void {
    if (!value.every(Number.isFinite)) throw new RangeError('jump target must be finite');
    if (this.orbitOn) {
      this.orbitTarget.fromArray(value);
      this.orbitFocus.copy(this.orbitTarget);
      this.orbitDistance = JUMP_DISTANCE;
      this.applyOrbit();
      return;
    }
    const pose = jumpPose(this.camera.quaternion, value);
    this.camera.position.fromArray(pose.position);
    this.camera.quaternion.copy(pose.quaternion);
  }

  /** Enter/leave orbit mode around a focus point (renderer space). The first
   * entry derives yaw/pitch/distance from the current camera offset, so the
   * camera does not jump to a fixed pose. Distances outside the orbit bounds
   * clamp, which moves the camera closer or further on entry. Call with a fresh
   * focus each frame to track. The rig eases toward the focus in update(), which
   * glides over stepwise replay positions instead of snapping between them. */
  setOrbitTarget(value: [number, number, number] | null): void {
    if (value === null) { this.orbitOn = false; return; }
    this.orbitTarget.fromArray(value);
    if (!this.orbitOn) {
      this.orbitOn = true;
      // Start at the focus: the rig must not glide in from the old position.
      this.orbitFocus.copy(this.orbitTarget);
      this.orbitOffset.copy(this.camera.position).sub(this.orbitTarget);
      const length = this.orbitOffset.length();
      this.orbitDistance = Math.min(ORBIT_MAX_DISTANCE, Math.max(ORBIT_MIN_DISTANCE, length));
      this.orbitYaw = Math.atan2(this.orbitOffset.x, this.orbitOffset.z);
      this.orbitPitch = THREE.MathUtils.clamp(Math.asin(Math.max(-1, Math.min(1, this.orbitOffset.y / Math.max(length, 1e-6)))), -ORBIT_PITCH_LIMIT, ORBIT_PITCH_LIMIT);
    }
    this.applyOrbit();
  }

  private applyOrbit(): void {
    const cosPitch = Math.cos(this.orbitPitch);
    this.camera.position.set(
      this.orbitFocus.x + this.orbitDistance * Math.sin(this.orbitYaw) * cosPitch,
      this.orbitFocus.y + this.orbitDistance * Math.sin(this.orbitPitch),
      this.orbitFocus.z + this.orbitDistance * Math.cos(this.orbitYaw) * cosPitch,
    );
    this.camera.lookAt(this.orbitFocus);
  }

  update(dtSeconds: number): void {
    if (!Number.isFinite(dtSeconds) || dtSeconds < 0) throw new RangeError('camera delta must be finite and nonnegative');
    if (this.disposed) return;
    // Following continues while a control has focus: only the fly keys belong to it.
    if (this.orbitOn) {
      // Ease the focus toward the target (~180 ms time constant). dt is
      // clamped upstream, so a tab-switch cannot cause a long glide. A longer
      // constant than the raw replay step blurs stepwise positions into a
      // smooth rig motion instead of snapping from one recorded point to the
      // next; drag/wheel still respond instantly (they adjust angles, not focus).
      this.orbitFocus.lerp(this.orbitTarget, 1 - Math.exp(-dtSeconds * 5.5));
      this.applyOrbit();
      return; // orbit input (drag/wheel) replaces fly movement
    }
    if (this.isEditing(document.activeElement)) return;
    this.forward.set(0, 0, -1).applyQuaternion(this.camera.quaternion);
    this.right.set(1, 0, 0).applyQuaternion(this.camera.quaternion);
    this.move.set(0, 0, 0);
    const rises = this.keys.has('ShiftLeft') || this.keys.has('ShiftRight');
    if (this.keys.has('KeyW')) this.move.add(this.forward);
    if (this.keys.has('KeyS')) this.move.sub(this.forward);
    if (this.keys.has('KeyD')) this.move.add(this.right);
    if (this.keys.has('KeyA')) this.move.sub(this.right);
    if (rises) this.move.y += 1;
    // Ctrl descends only alone: with a movement key it belongs to a browser shortcut.
    const lateral = this.move.x !== 0 || this.move.z !== 0;
    if (!rises && !lateral && (this.keys.has('ControlLeft') || this.keys.has('ControlRight'))) this.move.y -= 1;
    if (this.move.lengthSq()) this.camera.position.addScaledVector(this.move.normalize(), this.speedValue * Math.min(dtSeconds, 0.1));
  }

  private readonly stopPointer = (): void => {
    const pointer = this.pointer;
    this.pointer = null;
    if (pointer !== null && this.canvas.hasPointerCapture(pointer)) this.canvas.releasePointerCapture(pointer);
  };

  private readonly clearInput = (): void => {
    this.keys.clear();
    this.stopPointer();
  };

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.clearInput();
    this.listeners.abort();
  }
}
