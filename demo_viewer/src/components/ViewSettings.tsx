import * as React from 'react';
import { useLayoutEffect, useRef } from 'react';
import { useUiState } from '../state/store.ts';
import { useUi } from '../state/uiContext.ts';
import { DISTANCE_DEFAULTS } from '../utils.ts';
import { Panel, ToggleRow, SliderNumberRow } from './ui.tsx';

// View settings: flat three-group layout. Every row is flat inside its group.
//
// Grouping:
// - Players & Overlays: player visibility, overlay, view lines, clan colors,
//   player labels, label distances.
// - Structures & Entities: buildings, doors, deployables, prefabs, far model
//   detail, bases before their rows arrive, entity labels, wires/pipes.
// - Terrain & Environment: terrain mesh/wireframe/texture + decor distance.

export function ViewSettings(): React.JSX.Element {
  const ctx = useUi();
  // Every toggle reads from the same object each render, so one subscription
  // per slice keeps the component correct.
  const view = useUiState(s => s.view);
  const playerLabels = useUiState(s => s.playerLabels);

  const fullLabelDistanceEl = useRef<HTMLInputElement>(null);
  const fullLabelDistanceValueEl = useRef<HTMLInputElement>(null);
  const labelDistanceEl = useRef<HTMLInputElement>(null);
  const labelDistanceValueEl = useRef<HTMLInputElement>(null);
  const decorDistanceEl = useRef<HTMLInputElement>(null);
  const decorDistanceValueEl = useRef<HTMLInputElement>(null);

  // Expose the distance inputs on the facade so createViewerApp input
  // listeners and ReplayUI.reset keep working. A layout effect runs before the
  // first paint, so the facade is complete before main.tsx wires the listeners.
  useLayoutEffect(() => { ctx.fullLabelDistance = fullLabelDistanceEl.current!; }, [ctx]);
  useLayoutEffect(() => { ctx.fullLabelDistanceValue = fullLabelDistanceValueEl.current!; }, [ctx]);
  useLayoutEffect(() => { ctx.labelDistance = labelDistanceEl.current!; }, [ctx]);
  useLayoutEffect(() => { ctx.labelDistanceValue = labelDistanceValueEl.current!; }, [ctx]);
  useLayoutEffect(() => { ctx.decorDistance = decorDistanceEl.current!; }, [ctx]);
  useLayoutEffect(() => { ctx.decorDistanceValue = decorDistanceValueEl.current!; }, [ctx]);

  // A hidden parent dims and disables its dependents via the disabled prop.
  const playersOff = !view.showPlayers;
  const labelsOff = !playerLabels.showPlayerLabels;
  const labelDependentsDisabled = playersOff || labelsOff;
  const terrainOff = !view.terrainMesh;

  return (
    <>
      <Panel variant="sub" title="Players & Overlays" defaultOpen>
        <ToggleRow checked={view.showPlayers} label="Show players" onChange={(checked) => ctx.setViewKey('showPlayers', checked)} />
        <ToggleRow checked={view.overlayPlayers} label="Overlay players" disabled={playersOff} onChange={(checked) => ctx.setViewKey('overlayPlayers', checked)} />
        <ToggleRow checked={view.viewLines} label="View angle lines" onChange={(checked) => ctx.setViewKey('viewLines', checked)} />
        <ToggleRow checked={view.clan} label="Enable clan colors" onChange={(checked) => ctx.setViewKey('clan', checked)} />
        <ToggleRow checked={playerLabels.showPlayerLabels} label="Show player labels" disabled={playersOff} onChange={(checked) => ctx.setPlayerLabelKey('showPlayerLabels', checked)} />
        <ToggleRow checked={playerLabels.playerGear} label="Show player gear" disabled={labelDependentsDisabled} onChange={(checked) => ctx.setPlayerLabelKey('playerGear', checked)} />
        <ToggleRow checked={playerLabels.playerBelt} label="Show player belt" disabled={labelDependentsDisabled} onChange={(checked) => ctx.setPlayerLabelKey('playerBelt', checked)} />
        <SliderNumberRow label="Full Label Distance" min={0} max={DISTANCE_DEFAULTS.max} step={1} defaultValue={DISTANCE_DEFAULTS.full} disabled={labelDependentsDisabled} rangeRef={fullLabelDistanceEl} numberRef={fullLabelDistanceValueEl} rangeLabel="Full label distance in metres" numberLabel="Full label distance value in metres" variant="distance" />
        <SliderNumberRow label="Label Distance" min={0} max={DISTANCE_DEFAULTS.max} step={1} defaultValue={DISTANCE_DEFAULTS.label} disabled={labelDependentsDisabled} rangeRef={labelDistanceEl} numberRef={labelDistanceValueEl} rangeLabel="Label distance in metres" numberLabel="Label distance value in metres" variant="distance" />
      </Panel>
      <Panel variant="sub" title="Structures & Entities" defaultOpen>
        <ToggleRow checked={view.showBuildings} label="Show buildings" onChange={(checked) => ctx.setViewKey('showBuildings', checked)} />
        <ToggleRow checked={view.showDoors} label="Show doors" onChange={(checked) => ctx.setViewKey('showDoors', checked)} />
        <ToggleRow checked={view.showDeployables} label="Show deployables" onChange={(checked) => ctx.setViewKey('showDeployables', checked)} />
        <ToggleRow checked={view.showPrefabs} label="Show prefabs" onChange={(checked) => ctx.setViewKey('showPrefabs', checked)} />
        <ToggleRow checked={view.smoothMovement} label="Smooth movement" onChange={(checked) => ctx.setViewKey('smoothMovement', checked)} />
        <ToggleRow checked={view.simplifyFar} label="Simplify far models" onChange={(checked) => ctx.setViewKey('simplifyFar', checked)} />
        <ToggleRow checked={view.earlyBases} label="Show bases from the start" onChange={(checked) => ctx.setViewKey('earlyBases', checked)} />
        <ToggleRow checked={view.labels} label="Entity labels" onChange={(checked) => ctx.setViewKey('labels', checked)} />
        <ToggleRow checked={view.showWiresPipes} label="Show wires and pipes" onChange={(checked) => ctx.setViewKey('showWiresPipes', checked)} />
      </Panel>
      <Panel variant="sub" title="Terrain & Environment" defaultOpen>
        <ToggleRow checked={view.terrainMesh} label="Terrain mesh" onChange={(checked) => ctx.setViewKey('terrainMesh', checked)} />
        <ToggleRow checked={view.terrainWireframe} label="Terrain wireframe" disabled={terrainOff} onChange={(checked) => ctx.setViewKey('terrainWireframe', checked)} />
        <ToggleRow checked={view.terrainTexture} label="Baked terrain texture" disabled={terrainOff} onChange={(checked) => ctx.setViewKey('terrainTexture', checked)} />
        <SliderNumberRow label="Decor Distance" min={0} max={DISTANCE_DEFAULTS.max} step={1} defaultValue={DISTANCE_DEFAULTS.decor} rangeRef={decorDistanceEl} numberRef={decorDistanceValueEl} rangeLabel="Decor render distance in metres" numberLabel="Decor render distance value in metres" variant="distance" />
      </Panel>
      <button type="button" className="btn" onClick={() => ctx.resetViewSettings()}>
        Reset to defaults
      </button>
    </>
  );
}
