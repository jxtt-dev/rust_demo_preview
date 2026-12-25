import type { EntityLook } from '../replay/types.ts';
import { resolveAsset, type AssetBinding, type AssetCatalog } from './assets.ts';

function addModels(models: Set<string>, binding: AssetBinding): void {
  models.add(binding.model);
  if (binding.skirt) models.add(binding.skirt);
}

/** Models of the plain building parts, one per part and grade. Every base is made
 * of them, so they are worth loading before a replay asks for them. */
export function commonModels(catalog: AssetCatalog): string[] {
  const tokens = new Set(['default', ...Object.values(catalog.gradeTokens)]);
  const models = new Set<string>();
  for (const [key, binding] of Object.entries(catalog.bindings)) {
    const [prefabId, token] = key.split(':');
    if (catalog.prefabs[prefabId]?.category === 'building' && tokens.has(token)) addModels(models, binding);
  }
  return [...models];
}

/** Models that entities with these looks draw. */
export function modelsOf(catalog: AssetCatalog, looks: Iterable<EntityLook>): string[] {
  const models = new Set<string>();
  for (const [prefabId, grade, skinId] of looks) {
    const category = catalog.prefabs[prefabId]?.category;
    if (!category || category === 'excluded') continue;
    const binding = resolveAsset(catalog, prefabId, grade, skinId);
    if (binding) addModels(models, binding);
  }
  return [...models];
}
