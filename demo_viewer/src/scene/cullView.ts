import * as THREE from 'three';

const _projection = new THREE.Matrix4();
const _frustum = new THREE.Frustum();

/** The camera values that decide which instances draw, and at which detail level.
 * It reads the camera pose, the lens, and the picture height only, never a frame-rate measurement, so the same view
 * always selects the same geometry. */
export class CullView {
  /** Six inward planes as x, y, z, w. */
  readonly planes = new Float64Array(24);
  x = 0;
  y = 0;
  z = 0;
  /** Size of one metre at a distance of one metre, in pixels. */
  pixels = 0;
  /** Largest deviation of a simplified model, in pixels. Zero draws full detail. */
  detailLimit = 0;
  /** Grows whenever the view changes. */
  version = 0;
  private readonly last = new Float64Array(16);

  /** Take the current camera pose, the picture height in pixels, and the detail
   * limit. Returns true when the view changed. */
  update(camera: THREE.PerspectiveCamera, height = 0, detailLimit = 0): boolean {
    camera.updateMatrixWorld();
    _projection.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse);
    const { last } = this;
    const elements = _projection.elements;
    let changed = this.version === 0;
    for (let i = 0; i < 16; i++) if (last[i] !== elements[i]) { last[i] = elements[i]; changed = true; }
    const pixels = height / 2 * camera.projectionMatrix.elements[5];
    if (pixels !== this.pixels || detailLimit !== this.detailLimit) {
      this.pixels = pixels;
      this.detailLimit = detailLimit;
      changed = true;
    }
    if (!changed) return false;
    this.version++;
    _frustum.setFromProjectionMatrix(_projection, camera.coordinateSystem);
    _frustum.planes.forEach((plane, i) => {
      this.planes[i * 4] = plane.normal.x;
      this.planes[i * 4 + 1] = plane.normal.y;
      this.planes[i * 4 + 2] = plane.normal.z;
      this.planes[i * 4 + 3] = plane.constant;
    });
    const position = camera.matrixWorld.elements;
    this.x = position[12];
    this.y = position[13];
    this.z = position[14];
    return true;
  }
}
