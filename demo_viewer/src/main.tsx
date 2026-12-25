/// <reference types="vite/client" />
import './styles.css';
import { createRoot } from 'react-dom/client';
import { flushSync } from 'react-dom';
import { App } from './components/App.tsx';
import { getSnapshot } from './state/store.ts';
import { isEditingTarget } from './state/shortcuts.ts';
import { ReplayUI } from './state/replayUi.ts';
import { ReplayScene } from './scene/replayScene.ts';
import { ReplayClient } from './replay/replayClient.ts';
import { ViewerController, type ViewSurface } from './state/controller.ts';
import { PlaybackState, SPEED_PRESETS, DEFAULT_SPEED } from './state/playback.ts';
import { bindCamera, bindDecorDistance, bindGlobal, bindLabelDistances, bindPlayback, bindUi, bindViewToggles } from './bindings.ts';
import { createDownloadHost } from './utils.ts';
import { createExportWorkerTransport } from './replay/logExport.ts';

interface ViewerApp {
  readonly controller: ViewerController;
  readonly ui: ReplayUI;
  readonly scene: ReplayScene;
  /** Tear the app down (safe to call more than once). */
  dispose(): void;
}

function createViewerApp(root: HTMLElement): ViewerApp {
  const lifetime = new AbortController();

  const reactRoot = createRoot(root);
  const ui = new ReplayUI(() => reactRoot.unmount());
  flushSync(() => {
    reactRoot.render(<App ui={ui} />);
  });
  let scene: ReplayScene;
  try {
    scene = new ReplayScene(ui.canvas, isEditingTarget);
  } catch (error) {
    ui.setPhase('error', `WebGL could not start: ${String(error)}`);
    throw error;
  }
  // Mounted-entity short names come from the scene's loaded asset catalog.
  ui.setPrefabName(prefabId => scene.prefabName(prefabId));
  ui.setSceneVisuals(() => scene.entities);

  // Playback benchmark mode (?benchmark=1&speed=10&autoplay=1).
  const benchmarkParams = new URLSearchParams(location.search);
  const benchmark = benchmarkParams.has('benchmark');
  const requestedSpeed = Number(benchmarkParams.get('speed') ?? 10);
  const benchmarkSpeed = SPEED_PRESETS.includes(requestedSpeed) ? requestedSpeed : DEFAULT_SPEED;
  const benchmarkAutoplay = benchmarkParams.get('autoplay') === '1';
  if (benchmark) ui.speed.value = String(benchmarkSpeed);

  const controller = new ViewerController({
    state: new PlaybackState(),
    view: makeView(ui),
    scene,
    clientFactory: () => new ReplayClient(),
    exportWorkerFactory: createExportWorkerTransport,
    download: createDownloadHost(),
    defer: (callback, ms) => {
      const timer = window.setTimeout(() => {
        if (!lifetime.signal.aborted) callback();
      }, ms);
      lifetime.signal.addEventListener('abort', () => window.clearTimeout(timer), { once: true });
    },
    benchmark,
    benchmarkSpeed,
    benchmarkAutoplay,
  });

  bindUi(ui, controller, scene, lifetime.signal);
  bindPlayback(ui, controller, lifetime.signal);
  bindViewToggles(ui, scene);
  bindCamera(ui, scene, lifetime.signal);
  bindLabelDistances(ui, scene, lifetime.signal);
  bindDecorDistance(ui, scene, lifetime.signal);

  let disposed = false;
  const dispose = (): void => {
    if (disposed) return;
    disposed = true;
    // The controller disposes the scene it owns.
    controller.dispose();
    ui.dispose();
    lifetime.abort();
  };

  bindGlobal(ui, controller, scene, lifetime.signal, dispose);

  // Frame loop: vsync-capped rAF driver, canceled on teardown.
  let raf = 0;
  const loop = (now: number): void => {
    if (disposed || controller.state.disposed) return;
    controller.frame(now);
    raf = requestAnimationFrame(loop);
  };
  raf = requestAnimationFrame(loop);

  lifetime.signal.addEventListener('abort', () => {
    if (raf !== 0) cancelAnimationFrame(raf);
  });

  // The launcher's Watch button opens the viewer with ?demo=<file name>.
  const watched = new URLSearchParams(location.search).get('demo');
  if (watched) controller.openFile({ name: watched, demo: watched });

  // The welcome card shows a failed asset catalog before any replay is open.
  void scene.catalogLoad.then(message => {
    if (message === null || controller.state.disposed || controller.state.phase !== 'open') return;
    ui.setPhase('open', message);
  });

  return { controller, ui, scene, dispose };
}

/** Adapt the concrete ReplayUI facade to the controller's ViewSurface. */
function makeView(ui: ReplayUI): ViewSurface {
  return {
    setPhase: (phase, reason) => ui.setPhase(phase, reason),
    setPlayIcon: (playing) => { ui.play.textContent = playing ? '❚❚' : '▶'; },
    setLogStatus: (message) => ui.setLogStatus(message),
    setActivityExportBusy: (busy) => ui.setActivityExportBusy(busy),
    reset: () => ui.reset(),
    setSpeed: (value) => { ui.speed.value = String(value); },
    show: (snapshot, duration) => ui.show(snapshot, duration),
    showFps: (fps) => ui.showFps(fps),
    showCamera: (position) => ui.showCamera(position),
    setWarnings: (messages) => ui.setWarnings(messages),
    setManifest: (manifest, fileName) => ui.setManifest(manifest, fileName),
    setPlayers: (players) => ui.setPlayers(players),
    selectedEntity: () => ui.selectedEntity(),
    timeMode: () => getSnapshot().timeMode,
  };
}

const root = document.querySelector<HTMLElement>('#app');
if (!root) throw new Error('Missing #app element');
createViewerApp(root);
