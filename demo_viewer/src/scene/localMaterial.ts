import * as THREE from 'three';
import { applyAlphaRule } from './materialAlpha.ts';
import { BLOCKS, type LocalTexture, type Look, type TextureUse, type UvTransform } from './localFiles.ts';

// The game's Standard shaders in terms of the viewer's material. One program draws
// nearly all of them: channel swizzles are uniforms, and an absent map is a small
// constant texture. The game lights metal with reflections of its sky. The viewer
// has no reflection map, so the hemisphere light stands in for one.

/** Extensions that the block formats need. */
const EXTENSIONS = ['WEBGL_compressed_texture_s3tc', 'WEBGL_compressed_texture_s3tc_srgb', 'EXT_texture_compression_rgtc', 'EXT_texture_compression_bptc'] as const;

/** True when this graphics card draws the game's textures as they are. */
export function supportsLocalTextures(renderer: THREE.WebGLRenderer): boolean {
  return EXTENSIONS.every(name => renderer.extensions.has(name));
}

const FORMATS: Readonly<Record<LocalTexture['format'], THREE.CompressedPixelFormat>> = {
  [BLOCKS.BC1]: THREE.RGBA_S3TC_DXT1_Format,
  [BLOCKS.BC4]: THREE.RED_RGTC1_Format,
  [BLOCKS.BC5]: THREE.RED_GREEN_RGTC2_Format,
  [BLOCKS.BC7]: THREE.RGBA_BPTC_Format,
  [BLOCKS.RGBA8]: THREE.RGBAFormat as unknown as THREE.CompressedPixelFormat,
};

/** A texture whose blocks go to the graphics card unchanged. */
export function localTexture({ format, srgb, mips }: LocalTexture): THREE.CompressedTexture {
  const texture = new THREE.CompressedTexture([...mips], mips[0].width, mips[0].height, FORMATS[format]);
  texture.wrapS = texture.wrapT = THREE.RepeatWrapping;
  texture.magFilter = THREE.LinearFilter;
  texture.minFilter = mips.length > 1 ? THREE.LinearMipmapLinearFilter : THREE.LinearFilter;
  texture.colorSpace = srgb ? THREE.SRGBColorSpace : THREE.NoColorSpace;
  texture.needsUpdate = true;
  return texture;
}

/** The same image with its own coordinates. It shares the texture on the card. */
function placed(texture: THREE.Texture, uv: UvTransform): THREE.Texture {
  const copy = texture.clone();
  copy.repeat.set(uv[0], uv[1]);
  copy.offset.set(uv[2], uv[3]);
  // `needsUpdate` would send the shared image to the card again.
  copy.version = texture.version;
  return copy;
}

function constantTexture(value: number): THREE.DataTexture {
  const texture = new THREE.DataTexture(new Uint8Array(4).fill(value), 1, 1);
  texture.needsUpdate = true;
  return texture;
}

/** A flat normal in the block format of the game's normal maps, so that the real
 * map can replace it without another program. */
function flatNormal(): THREE.CompressedTexture {
  const texture = localTexture({ format: BLOCKS.BC5, srgb: false, mips: [{ width: 4, height: 4, data: new Uint8Array(16).fill(128, 0, 2).fill(128, 8, 10) }] });
  return texture;
}

const WHITE = constantTexture(255);
const BLACK = constantTexture(0);
const FLAT = flatNormal();

/** Matrix and constant that turn a sampled value into the wanted channels. */
function swizzle(channels: string): { matrix: THREE.Matrix4; constant: THREE.Vector4 } {
  const matrix = new Array<number>(16).fill(0);
  const constant = [0, 0, 0, 0];
  for (let to = 0; to < 4; to++) {
    const from = 'rgba'.indexOf(channels[to]);
    if (from >= 0) matrix[from * 4 + to] = 1;
    else constant[to] = Number(channels[to]);
  }
  return { matrix: new THREE.Matrix4().fromArray(matrix), constant: new THREE.Vector4().fromArray(constant) };
}

const VERTEX_PARS = /* glsl */`
uniform vec4 lookUv;
varying vec2 vLookUv;
#if LOOK_LAYERS > 0
  attribute vec4 paint;
  varying vec2 vPlainUv;
  varying vec2 vSecondUv;
  varying vec4 vPaint;
#endif
void main() {
  vLookUv = uv * lookUv.xy + lookUv.zw;
  #if LOOK_LAYERS > 0
    vPlainUv = uv;
    vPaint = paint;
    #ifdef USE_UV1
      vSecondUv = uv1;
    #else
      vSecondUv = uv;
    #endif
  #endif
`;

const FRAGMENT_PARS = /* glsl */`
varying vec2 vLookUv;
uniform mat4 mapMatrix;
uniform vec4 mapConstant;
uniform sampler2D occlusionMap;
uniform vec4 occlusionChannel;
uniform float occlusionStrength;
uniform sampler2D surfaceMap;
uniform mat4 surfaceMatrix;
uniform vec4 surfaceConstant;
uniform float surfaceSmoothness;
uniform float specularWorkflow;
uniform sampler2D emissionMap;
uniform mat4 emissionMatrix;
uniform vec4 emissionConstant;
vec4 lookSwizzle( const in vec4 value, const in mat4 channels, const in vec4 constant ) {
  return channels * value + constant;
}
#if LOOK_LAYERS > 0
  varying vec2 vPlainUv;
  varying vec2 vSecondUv;
  varying vec4 vPaint;
  void paintLayer( inout vec3 surface, const in float painted, const in sampler2D map, const in vec4 mapUv, const in vec4 color, const in sampler2D mask, const in vec4 maskUv, const in vec4 blend ) {
    vec2 at = mix( vPlainUv, vSecondUv, blend.x ) * maskUv.xy + maskUv.zw;
    float amount = texture2D( mask, at ).r;
    amount = mix( amount, 1.0 - amount, blend.y );
    amount = clamp( pow( max( amount * painted * blend.z, 0.0 ), blend.w ), 0.0, 1.0 );
    surface = mix( surface, texture2D( map, mix( vPlainUv, vSecondUv, color.w ) * mapUv.xy + mapUv.zw ).rgb * color.rgb, amount );
  }
#endif
void main() {
`;

const MAP_FRAGMENT = /* glsl */`
diffuseColor *= lookSwizzle( texture2D( map, vMapUv ), mapMatrix, mapConstant );
LOOK_PAINT
vec4 lookSurface = lookSwizzle( texture2D( surfaceMap, vLookUv ), surfaceMatrix, surfaceConstant );
`;

const LIGHTS_PHYSICAL = /* glsl */`
#include <lights_physical_fragment>
{
  vec3 reflected = mix( mix( vec3( 0.04 ), diffuseColor.rgb, lookSurface.r ), lookSurface.rgb, specularWorkflow );
  float strongest = max( reflected.r, max( reflected.g, reflected.b ) );
  material.specularColor = material.specularColorBlended = reflected;
  material.diffuseContribution = diffuseColor.rgb * mix( 1.0 - lookSurface.r, 1.0 - strongest, specularWorkflow );
}
`;

const LIGHTS_MAPS = /* glsl */`
#include <lights_fragment_maps>
#if NUM_HEMI_LIGHTS > 0
  radiance += 0.5 * RECIPROCAL_PI * getHemisphereLightIrradiance( hemisphereLights[ 0 ], reflect( - geometryViewDir, geometryNormal ) );
#endif
`;

const OCCLUSION = /* glsl */`
{
  float occlusion = mix( 1.0, dot( texture2D( occlusionMap, vLookUv ), occlusionChannel ), occlusionStrength );
  reflectedLight.indirectDiffuse *= occlusion;
  reflectedLight.indirectSpecular *= occlusion;
}
`;

const EMISSION = /* glsl */`
totalEmissiveRadiance *= lookSwizzle( texture2D( emissionMap, vLookUv ), emissionMatrix, emissionConstant ).rgb;
`;

/** A material and the textures it still waits for. */
export interface LocalMaterial {
  readonly material: THREE.MeshStandardMaterial;
  /** Textures that the first picture needs. */
  readonly base: readonly TextureUse[];
  /** Textures that only refine the picture. */
  readonly details: readonly TextureUse[];
  /** Hand over a loaded texture. */
  set(use: TextureUse, texture: THREE.Texture): void;
}

const linearRgb = (color: THREE.Color, rgb: readonly number[]): THREE.Color => color.setRGB(rgb[0], rgb[1], rgb[2], THREE.LinearSRGBColorSpace);

/** Build the viewer's material for a material of the game. */
export function localMaterial(look: Look): LocalMaterial {
  const material = new THREE.MeshStandardMaterial({ name: look.name, side: look.doubleSided ? THREE.DoubleSide : THREE.FrontSide, vertexColors: look.vertexColors });
  linearRgb(material.color, look.color);
  linearRgb(material.emissive, look.emission);
  material.map = placed(WHITE, look.uv);
  material.normalMap = placed(FLAT, look.uv);
  material.normalScale.setScalar(look.normalScale);
  if (look.mode === 'mask') applyAlphaRule(material, { mode: 'mask', cutoff: look.cutoff });
  else if (look.mode === 'blend') applyAlphaRule(material, { mode: 'blend', opacity: look.color[3], decal: look.decal });

  const { map, normalMap, occlusionMap, surfaceMap, emissionMap, layers } = look;
  const setters = new Map<TextureUse, (texture: THREE.Texture) => void>();
  const uniforms: Record<string, THREE.IUniform> = {
    lookUv: { value: new THREE.Vector4().fromArray(look.uv) },
    occlusionStrength: { value: occlusionMap ? look.occlusionStrength : 0 },
    surfaceSmoothness: { value: look.smoothness },
    specularWorkflow: { value: look.specularWorkflow ? 1 : 0 },
  };
  const own = (name: string, use: TextureUse | null, placeholder: THREE.Texture): void => {
    const uniform = uniforms[name] = { value: placeholder };
    if (use) setters.set(use, texture => { uniform.value = texture; });
  };
  const channels = (name: string, own: string, constant?: readonly number[]): void => {
    const { matrix, constant: fixed } = swizzle(own);
    uniforms[`${name}Matrix`] = { value: matrix };
    uniforms[`${name}Constant`] = { value: constant ? fixed.fromArray(constant) : fixed };
  };

  if (map) setters.set(map, texture => { material.map!.dispose(); material.map = placed(texture, look.uv); });
  channels('map', map?.channels ?? '1111');
  if (normalMap) setters.set(normalMap, texture => { material.normalMap!.dispose(); material.normalMap = placed(texture, look.uv); });
  own('occlusionMap', occlusionMap, WHITE);
  // Occlusion is in green. A texture with one channel holds it in red.
  uniforms.occlusionChannel = { value: occlusionMap?.channels[1] === 'r' ? new THREE.Vector4(1, 0, 0, 0) : new THREE.Vector4(0, 1, 0, 0) };
  own('surfaceMap', surfaceMap, BLACK);
  if (surfaceMap) channels('surface', surfaceMap.channels);
  else channels('surface', '0000', look.specularWorkflow ? [...look.specular, 1] : [look.metalness, 0, 0, 1]);
  own('emissionMap', emissionMap, BLACK);
  channels('emission', emissionMap?.channels ?? '1111');
  let samplers = '';
  let paint = '';
  layers.forEach((layer, i) => {
    own(`layerMap${i}`, layer.map, WHITE);
    own(`layerMask${i}`, layer.mask, WHITE);
    uniforms[`layerUv${i}`] = { value: new THREE.Vector4().fromArray(layer.uv) };
    uniforms[`layerColor${i}`] = { value: new THREE.Vector4(layer.color[0], layer.color[1], layer.color[2], layer.mapSecond ? 1 : 0) };
    uniforms[`layerMaskUv${i}`] = { value: new THREE.Vector4().fromArray(layer.maskUv) };
    uniforms[`layerBlend${i}`] = { value: new THREE.Vector4(layer.maskSecond ? 1 : 0, layer.invert ? 1 : 0, layer.factor, layer.falloff) };
    samplers += `uniform sampler2D layerMap${i}, layerMask${i}; uniform vec4 layerUv${i}, layerMaskUv${i}, layerBlend${i}; uniform vec4 layerColor${i};\n`;
    paint += `paintLayer( diffuseColor.rgb, vPaint.${'rgba'[layer.vertex]}, layerMap${i}, layerUv${i}, layerColor${i}, layerMask${i}, layerMaskUv${i}, layerBlend${i} );\n`;
  });

  material.defines = {
    ...material.defines,
    LOOK_LAYERS: layers.length,
    ...(layers.some(layer => layer.maskSecond || layer.mapSecond) && { USE_UV1: '' }),
  };
  const cutout = look.mode === 'mask' ? material.onBeforeCompile.bind(material) : undefined;
  material.onBeforeCompile = (shader, renderer) => {
    cutout?.(shader, renderer);
    Object.assign(shader.uniforms, uniforms);
    shader.vertexShader = shader.vertexShader.replace('void main() {', VERTEX_PARS);
    shader.fragmentShader = shader.fragmentShader
      .replace('void main() {', samplers + FRAGMENT_PARS)
      .replace('#include <map_fragment>', MAP_FRAGMENT.replace('LOOK_PAINT', paint))
      .replace('#include <roughnessmap_fragment>', 'float roughnessFactor = 1.0 - lookSurface.a * surfaceSmoothness;')
      .replace('#include <metalnessmap_fragment>', 'float metalnessFactor = 0.0;')
      .replace('#include <emissivemap_fragment>', EMISSION)
      .replace('#include <lights_physical_fragment>', LIGHTS_PHYSICAL)
      .replace('#include <lights_fragment_maps>', LIGHTS_MAPS)
      .replace('#include <aomap_fragment>', OCCLUSION);
  };
  material.customProgramCacheKey = () => `local-${look.mode}-${layers.map(layer => layer.vertex).join('')}`;

  const present = (uses: readonly (TextureUse | null)[]): TextureUse[] => uses.filter(use => use !== null);
  return {
    material,
    base: present([map, ...layers.flatMap(layer => [layer.map, layer.mask])]),
    details: present([normalMap, surfaceMap, occlusionMap, emissionMap]),
    set: (use, texture) => { setters.get(use)?.(texture); },
  };
}

/** Free a material and its copies of shared textures. */
export function disposeLocalMaterial({ material }: LocalMaterial): void {
  material.map?.dispose();
  material.normalMap?.dispose();
  material.dispose();
}
