import * as THREE from 'three';

/** Correct placement of one node in the model's root frame, or null for a helper the game does not draw. */
type NodeFix = THREE.Matrix4 | null;

/** Path of the downloaded model set the fixes were made for. Another revision or
 * another source may place these nodes correctly, so its models stay as they are. */
export const FIXED_SET = 'models/494242bdeae9/';

/** Worn models are exported in the units of their rig. This is the scale that the
 * rig's bind matrix removes. */
const RIG_UNITS = new THREE.Matrix4().makeScale(0.00194, 0.00194, 0.00194);

/** Skinned nodes whose exported transform differs from the pose the game shows.
 * Each entry was found by comparing all models with the bounds of the same prefab
 * in the installed game, and moves the node to those bounds. The list is explicit
 * because the exported rigs do not say which of them are wrong. */
const NODE_FIXES: readonly (readonly [model: RegExp, node: string, fix: NodeFix])[] = [
  // 100 times too large: 120 m instead of 2.1 m.
  [/\/Bikes\/pedaltrike\.glb$/, 'trike_body_lod0', new THREE.Matrix4()],
  // 500 times too large: 91 m instead of 0.18 m.
  [/\/Summer_DLC\/Sunglasses\/(skins0[23]\/)?sunglasses(0[23]\.\w+)?\.glb$/, 'Sunglasses_LOD0', RIG_UNITS],
  // The rig's root turns the lift by a quarter.
  [/\/electrical\.modularcarlift\.deployed\.glb$/, 'LOD0', new THREE.Matrix4().makeRotationY(Math.PI / 2)],
  // The barrel rests on its own bone, raised by 5.8 degrees.
  [/\/Cannon\/cannon\.(deployed|land\.static)\.glb$/, 'barrel_lod0', new THREE.Matrix4().set(
    1, 0, 0, 0,
    0, 0.99483, 0.10156, 0.72804,
    0, -0.10156, 0.99483, 0.37793,
    0, 0, 0, 1)],
  // A 21 m plane that marks where snow falls.
  [/\/snow_machine\/Models\/snowmachine\.glb$/, 'snow_area', null],
];

const _local = new THREE.Matrix4();

/** Move the nodes that a model exports in the wrong place. Call it before the
 * model's bounds are measured. */
export function applyModelFixes(root: THREE.Object3D, modelUrl: string): void {
  if (!modelUrl.startsWith(FIXED_SET)) return;
  for (const [model, name, fix] of NODE_FIXES) {
    if (!model.test(modelUrl)) continue;
    const node = root.getObjectByName(name);
    if (!node) continue;
    if (!fix) { node.removeFromParent(); continue; }
    root.updateMatrixWorld(true);
    _local.copy(node.parent!.matrixWorld).invert().multiply(root.matrixWorld).multiply(fix)
      .decompose(node.position, node.quaternion, node.scale);
  }
}
