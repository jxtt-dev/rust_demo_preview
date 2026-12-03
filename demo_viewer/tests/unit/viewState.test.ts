import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ViewState } from '../../src/scene/viewState.ts';

test('view state stores toggles and rebuilds the per-frame settings', () => {
  const views = new ViewState();
  const terrain = { visible: false, material: 'gray' as const, wireframe: true };
  let view = views.viewToggles(terrain);
  assert.equal(view.clan, true);
  assert.equal(view.terrainMesh, false);
  assert.equal(view.terrainWireframe, true);
  assert.equal(view.terrainTexture, false);

  views.setPlayersVisible(false);
  views.setLabelAnnotations(true);
  views.setPlayerGearVisible(true);
  views.setPlayerLabelDistances(500, 100);
  view = views.viewToggles(terrain);
  assert.equal(view.showPlayers, false);
  assert.equal(view.labels, true);
  assert.deepEqual(views.labelDistances, { full: 100, max: 100 });
  const settings = views.labelSettings();
  assert.equal(settings.annotations, true);
  assert.equal(settings.playerGearVisible, true);
  assert.equal(settings.playerFullLabelDistance, 100);

  views.reset();
  assert.equal(views.viewToggles(terrain).showPlayers, true);
  assert.equal(views.viewToggles(terrain).labels, false);
  assert.equal(views.labelSettings().playerGearVisible, false);
  assert.deepEqual(views.labelDistances, { full: 100, max: 500 });
});
