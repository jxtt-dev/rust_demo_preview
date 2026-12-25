import * as THREE from 'three';
import { MATERIAL_ALPHA, MODEL_ALPHA } from './materialAlphaData.ts';

/** How a material treats the alpha channel of its texture. */
export interface AlphaRule {
  /** `mask` cuts holes, `blend` mixes with the background, and `hidden` marks a
   * layer that has no surface colour of its own. Absent means opaque. */
  readonly mode?: 'mask' | 'blend' | 'hidden';
  /** Mask: lowest alpha that is solid. */
  readonly cutoff?: number;
  /** Mask: solid area per unit of mean alpha, for textures with soft alpha. */
  readonly coverage?: number;
  /** Blend: opacity on top of the texture alpha. */
  readonly opacity?: number;
  /** A thin layer that lies on another surface. */
  readonly decal?: boolean;
  readonly doubleSided?: boolean;
}

/** Exporters append this to the game's material name. */
const EXPORT_SUFFIX = '_export';
/** Decals draw before other blended surfaces, such as the glass in front of them. */
const DECAL_ORDER = -1;

/** The alpha rule for a material of one model, or undefined for a plain opaque one. */
export function alphaRule(material: string, modelUrl: string): AlphaRule | undefined {
  const name = material.endsWith(EXPORT_SUFFIX) ? material.slice(0, -EXPORT_SUFFIX.length) : material;
  for (const [model, rules] of Object.entries(MODEL_ALPHA)) {
    if (modelUrl.endsWith(model) && Object.hasOwn(rules, name)) return rules[name];
  }
  return Object.hasOwn(MATERIAL_ALPHA, name) ? MATERIAL_ALPHA[name] : undefined;
}

// A cutout drawn with alpha to coverage. Near the camera the edge at the cutoff is
// one pixel wide. Far away a texel covers less than a pixel and the filtered alpha
// is the solid share of that pixel, so a fence thins out instead of vanishing.
const MASK_FRAGMENT = /* glsl */`
#if defined( USE_ALPHATEST ) && defined( ALPHA_TO_COVERAGE )
  float maskEdge = clamp( ( diffuseColor.a - alphaTest ) / max( fwidth( diffuseColor.a ), 1e-4 ) + 0.5, 0.0, 1.0 );
  #ifdef USE_MAP
    vec2 maskSize = vec2( textureSize( map, 0 ) );
    vec2 maskDx = dFdx( vMapUv ) * maskSize;
    vec2 maskDy = dFdy( vMapUv ) * maskSize;
    float maskLod = 0.5 * log2( max( max( dot( maskDx, maskDx ), dot( maskDy, maskDy ) ), 1e-8 ) );
    maskEdge = mix( maskEdge, min( diffuseColor.a * alphaCoverage, 1.0 ), smoothstep( 0.5, 2.0, maskLod ) );
  #endif
  diffuseColor.a = maskEdge;
  if ( diffuseColor.a < 0.004 ) discard;
#else
  #include <alphatest_fragment>
#endif
`;

/** Apply a rule to a freshly loaded material that the exporter wrote as opaque. */
export function applyAlphaRule(material: THREE.Material, rule: AlphaRule): void {
  // A model that already declares its alpha mode keeps it.
  if (material.transparent || material.alphaTest > 0) return;
  material.userData.alpha = rule;
  if (rule.doubleSided) material.side = THREE.DoubleSide;
  if (rule.mode === 'hidden') {
    material.visible = false;
  } else if (rule.mode === 'mask') {
    // A cutoff of 1 still has to pass fully solid texels.
    material.alphaTest = Math.min(rule.cutoff ?? 0.5, 0.98);
    material.alphaToCoverage = true;
    const alphaCoverage = { value: rule.coverage ?? 1 };
    material.onBeforeCompile = shader => {
      shader.uniforms.alphaCoverage = alphaCoverage;
      shader.fragmentShader = `uniform float alphaCoverage;\n${shader.fragmentShader.replace('#include <alphatest_fragment>', MASK_FRAGMENT)}`;
    };
    material.customProgramCacheKey = () => 'mask-coverage';
  } else if (rule.mode === 'blend') {
    material.transparent = true;
    material.depthWrite = false;
    // Two-sided glass in two passes would recompile its material every frame.
    material.forceSinglePass = true;
    if (rule.opacity !== undefined) material.opacity = rule.opacity;
    if (rule.decal) {
      material.polygonOffset = true;
      material.polygonOffsetFactor = -1;
      material.polygonOffsetUnits = -1;
      material.userData.renderOrder = DECAL_ORDER;
    }
  }
}

/** Give every material of a loaded model its transparency settings. */
export function applyModelAlpha(root: THREE.Object3D, modelUrl: string): void {
  const seen = new Set<THREE.Material>();
  root.traverse(object => {
    if (!(object instanceof THREE.Mesh)) return;
    const materials: THREE.Material[] = Array.isArray(object.material) ? object.material : [object.material];
    for (const material of materials) {
      if (seen.has(material)) continue;
      seen.add(material);
      const rule = alphaRule(material.name, modelUrl);
      if (rule) applyAlphaRule(material, rule);
    }
  });
}
