import type { ReplayUI } from './state/replayUi.ts';
import type { ReplayScene } from './scene/replayScene.ts';
import type { ViewerController } from './state/controller.ts';
import { targetOwnsKey } from './state/shortcuts.ts';

// Event wiring between the DOM controls, the controller, and the scene. DOM
// listeners are tied to an AbortSignal, so one abort removes all of them. The
// remaining bindings assign callbacks on the facade, which teardown discards.

export function bindUi(ui: ReplayUI, controller: ViewerController, scene: ReplayScene, signal: AbortSignal): void {
  ui.file.addEventListener('change', () => {
    const file = ui.file.files?.[0];
    if (!file) return;
    controller.openFile(file);
    ui.file.value = '';
  }, { signal });
  // A dropped file opens like a picked one; the page must not navigate to it.
  window.addEventListener('dragover', event => {
    if (event.dataTransfer?.types.includes('Files')) event.preventDefault();
  }, { signal });
  window.addEventListener('drop', event => {
    const file = event.dataTransfer?.files[0];
    if (!file) return;
    event.preventDefault();
    controller.openFile(file);
  }, { signal });
  ui.onOpenFile = file => controller.openFile(file);
  ui.onSeekTo = target => controller.seek(target);
  ui.onCameraPosition = position => scene.controls.setPosition(position);
  ui.onFollowToggle = enabled => controller.onFollowToggle(enabled);
  ui.onSelect = entity => controller.onSelect(entity);
  ui.onExport = () => controller.log.exportChat();
  ui.onActivityExport = () => controller.log.exportActivity();
}

export function bindPlayback(ui: ReplayUI, controller: ViewerController, signal: AbortSignal): void {
  ui.play.addEventListener('click', () => controller.togglePlay(), { signal });
  ui.speed.addEventListener('change', () => controller.onSpeedChange(Number(ui.speed.value)), { signal });
}

export function bindViewToggles(ui: ReplayUI, scene: ReplayScene): void {
  ui.onViewChange = (view, playerLabels) => scene.applyViewToggles(view, playerLabels);
}

export function bindCamera(ui: ReplayUI, scene: ReplayScene, signal: AbortSignal): void {
  // Range slider and number box mirror each other. The box is only rewritten on
  // change/blur, so a partially typed value is not clamped mid-entry.
  const bind = (slider: HTMLInputElement, numberBox: HTMLInputElement, apply: (value: number) => void): void => {
    const low = Number(slider.min), high = Number(slider.max);
    const clamp = (value: number): number => Math.min(Math.max(Math.round(value), low), high);
    const commit = (value: number, syncBox: boolean): void => {
      const clamped = clamp(value);
      slider.value = String(clamped);
      if (syncBox) numberBox.value = String(clamped);
      apply(clamped);
    };
    slider.addEventListener('input', () => commit(slider.valueAsNumber, true), { signal });
    numberBox.addEventListener('input', () => {
      if (Number.isFinite(numberBox.valueAsNumber)) commit(numberBox.valueAsNumber, false);
    }, { signal });
    numberBox.addEventListener('change', () => {
      const value = numberBox.valueAsNumber;
      if (Number.isFinite(value)) commit(value, true);
      else numberBox.value = String(slider.valueAsNumber);
    }, { signal });
  };
  bind(ui.cameraSpeed, ui.cameraSpeedValue, value => { scene.controls.speed = value; });
  bind(ui.cameraFov, ui.cameraFovValue, value => { scene.controls.fov = value; });
}

export function bindLabelDistances(ui: ReplayUI, scene: ReplayScene, signal: AbortSignal): void {
  // Keep sliders and editable values in sync with the scene's limits. The
  // label band must cover the full band: the edited control wins, and the other
  // band moves with it, so the scene never clamps the value silently.
  const commit = (full: number, label: number, changed: 'full' | 'label'): void => {
    const nextFull = changed === 'label' ? Math.min(full, label) : full;
    const nextLabel = changed === 'full' ? Math.max(label, full) : label;
    scene.setPlayerLabelDistances(nextFull, nextLabel);
    ui.fullLabelDistance.value = String(scene.labelDistances.full);
    ui.labelDistance.value = String(scene.labelDistances.max);
    ui.refreshLabelDistances();
  };
  ui.fullLabelDistance.addEventListener('input', () => commit(ui.fullLabelDistance.valueAsNumber, ui.labelDistance.valueAsNumber, 'full'), { signal });
  ui.labelDistance.addEventListener('input', () => commit(ui.fullLabelDistance.valueAsNumber, ui.labelDistance.valueAsNumber, 'label'), { signal });
  // Commit on Enter or blur; Escape restores the current distance before blur.
  const bindValue = (box: HTMLInputElement, other: HTMLInputElement, isFull: boolean): void => {
    const commitDistance = (): void => commit(
      isFull ? box.valueAsNumber : other.valueAsNumber,
      isFull ? other.valueAsNumber : box.valueAsNumber,
      isFull ? 'full' : 'label',
    );
    box.addEventListener('keydown', (event: KeyboardEvent) => {
      if (event.key === 'Escape') ui.refreshLabelDistances();
      if (event.key === 'Enter' || event.key === 'Escape') { event.preventDefault(); box.blur(); }
    }, { signal });
    box.addEventListener('blur', commitDistance, { signal });
  };
  bindValue(ui.fullLabelDistanceValue, ui.labelDistance, true);
  bindValue(ui.labelDistanceValue, ui.fullLabelDistance, false);
}

export function bindDecorDistance(ui: ReplayUI, scene: ReplayScene, signal: AbortSignal): void {
  // Slider and editable value mirror each other through the scene's limits.
  const commit = (value: number): void => {
    scene.setDecorDistance(value);
    ui.decorDistance.value = String(scene.decorRenderDistance);
    ui.refreshDecorDistance();
  };
  ui.decorDistance.addEventListener('input', () => commit(ui.decorDistance.valueAsNumber), { signal });
  // Enter commits the typed value; Escape restores it. Both leave the field, and
  // the blur commit applies the final value.
  ui.decorDistanceValue.addEventListener('blur', () => commit(ui.decorDistanceValue.valueAsNumber), { signal });
  ui.decorDistanceValue.addEventListener('keydown', (event: KeyboardEvent) => {
    if (event.key === 'Escape') ui.refreshDecorDistance();
    if (event.key === 'Enter' || event.key === 'Escape') {
      event.preventDefault();
      ui.decorDistanceValue.blur();
    }
  }, { signal });
}

export function bindGlobal(ui: ReplayUI, controller: ViewerController, scene: ReplayScene, signal: AbortSignal, dispose: () => void): void {
  // Scene click on a player label selects the player; camera drags ignored.
  let labelDownX = 0, labelDownY = 0, labelMoved = false;
  const onCanvasPointerDown = (event: PointerEvent): void => {
    labelDownX = event.clientX;
    labelDownY = event.clientY;
    labelMoved = false;
  };
  const onCanvasPointerMove = (event: PointerEvent): void => {
    if (Math.hypot(event.clientX - labelDownX, event.clientY - labelDownY) > 4) labelMoved = true;
  };
  const onCanvasClick = (event: MouseEvent): void => {
    if (labelMoved) return;
    const entity = scene.pickLabel(event.clientX, event.clientY);
    if (entity) ui.selectEntity(entity);
  };
  ui.canvas.addEventListener('pointerdown', onCanvasPointerDown, { signal });
  ui.canvas.addEventListener('pointermove', onCanvasPointerMove, { signal });
  ui.canvas.addEventListener('click', onCanvasClick, { signal });
  window.addEventListener('keydown', (event) => {
    controller.handleShortcutKey(event, targetOwnsKey(event.target, event.code));
  }, { signal });
  document.addEventListener('visibilitychange', () => controller.onVisibility(document.hidden), { signal });
  window.addEventListener('pagehide', dispose, { signal });
}
