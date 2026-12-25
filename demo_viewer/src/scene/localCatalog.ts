import type { AssetBinding, AssetCatalog, ModelAsset } from './assets.ts';

/** What the launcher says about the models of an installed game. The tables have
 * the same meaning as those of the downloaded catalog. */
export interface LocalCatalog extends Pick<AssetCatalog, 'version' | 'gradeTokens' | 'skinTokens' | 'bindings' | 'prefabs'> {
  readonly stamp: string;
  /** Lowercase model names. */
  readonly models: readonly string[];
}

const MODEL_NAME = /^assets\/[a-z0-9_ .,'\-/()&+]{1,500}\.glb$/;
const MODEL_EXTENSION = '.glb';

/** Reject a local catalog whose own fields have the wrong shape. The merged
 * catalog is checked as a whole. */
export function checkLocalCatalog(value: unknown): LocalCatalog {
  const data = value as Partial<LocalCatalog> | null;
  if (typeof data !== 'object' || data === null || data.version !== 1 || typeof data.stamp !== 'string' || data.stamp.length > 128 ||
      !Array.isArray(data.models) || !data.models.every(name => typeof name === 'string' && MODEL_NAME.test(name)) ||
      !data.bindings || !data.prefabs || !data.gradeTokens || !data.skinTokens) throw new Error('invalid local catalog');
  return data as LocalCatalog;
}

/** Join both sources. A model that both have keeps the name of the downloaded one
 * and loads from the game, with the downloaded file as its reserve. Where the two
 * sources name different models for a prefab, the game's choice counts. */
export function mergeCatalogs(downloaded: AssetCatalog | undefined, local: LocalCatalog, revision: string): AssetCatalog {
  const models: Record<string, ModelAsset> = { ...downloaded?.models };
  const names = new Map<string, string>();
  for (const key of Object.keys(models)) names.set(key.toLowerCase(), key);
  for (const name of local.models) {
    const key = names.get(name) ?? name;
    names.set(name, key);
    const path = name.slice(0, -MODEL_EXTENSION.length);
    models[key] = Object.hasOwn(models, key)
      ? { ...models[key], local: path }
      : { url: '', bytes: 0, sha256: '', correction: 'none', local: path };
  }
  const bindings: Record<string, AssetBinding> = { ...downloaded?.bindings };
  for (const [key, binding] of Object.entries(local.bindings)) {
    const model = names.get(binding.model);
    const skirt = binding.skirt === undefined ? undefined : names.get(binding.skirt);
    if (model === undefined) continue;
    // The reserve of a model that only the game has: what the downloaded set shows.
    const other = Object.hasOwn(bindings, key) ? models[bindings[key].model] : undefined;
    if (models[model].url === '' && other?.url) {
      const { url, bytes, sha256, correction } = other;
      models[model] = { ...models[model], url, bytes, sha256, correction };
    }
    bindings[key] = { ...binding, model, ...(skirt !== undefined && { skirt }) };
  }
  return {
    version: 1,
    revision: downloaded?.revision ?? local.stamp,
    prefabRevision: downloaded?.prefabRevision ?? local.stamp,
    source: downloaded?.source ?? { url: '', revision },
    gradeTokens: { ...downloaded?.gradeTokens, ...local.gradeTokens },
    skinTokens: { ...downloaded?.skinTokens, ...local.skinTokens },
    models,
    bindings,
    prefabs: { ...downloaded?.prefabs, ...local.prefabs },
  };
}
