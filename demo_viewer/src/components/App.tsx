import * as React from 'react';
import { Fragment, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { update, useUiState } from '../state/store.ts';
import { pickReplayFile } from '../replay/pickFile.ts';
import { phaseMessage } from '../state/status.ts';
import { UiContext } from '../state/uiContext.ts';
import type { ReplayUI } from '../state/replayUi.ts';
import { InfoPanel } from './InfoPanel.tsx';
import { ActivityPanel, StatsPanel } from './HudPanels.tsx';
import { CameraPanel } from './CameraPanel.tsx';
import { Playbar } from './Playbar.tsx';
import { InventoryTip } from './ui.tsx';

/** One help menu section. In row `keys`, '+' (press together) and '/' (either key) show as separators. */
interface HelpSection {
  title: string;
  rows: [keys: string[], action: string][];
}

const HELP_SECTIONS: HelpSection[] = [
  {
    title: 'Playback',
    rows: [
      [['Space'], 'Play or pause'],
      [['←', '/', '→'], 'Back or forward 1 second'],
      [['Shift', '+', '←', '/', '→'], 'Back or forward 10 seconds'],
      [['Home', '/', 'End'], 'Go to the start or end'],
    ],
  },
  {
    title: 'Free camera',
    rows: [
      [['W', 'A', 'S', 'D'], 'Move'],
      [['Shift', '/', 'Ctrl'], 'Move up or down'],
      [['Mouse drag'], 'Look around'],
    ],
  },
  {
    title: 'Follow Mode',
    rows: [
      [['Mouse drag'], 'Orbit the player'],
      [['Mouse wheel'], 'Zoom in or out'],
    ],
  },
];

/** True while the playbar overlaps the Help/Hide row (moves it vertically). */
function useBottomStacked(playbarRef: React.RefObject<HTMLDivElement | null>, helpRowRef: React.RefObject<HTMLDivElement | null>): boolean {
  const [stacked, setStacked] = useState(false);
  useLayoutEffect(() => {
    const playbar = playbarRef.current;
    const helpRow = helpRowRef.current;
    if (!playbar || !helpRow) return;
    const check = (): void => {
      const play = playbar.getBoundingClientRect();
      const help = helpRow.getBoundingClientRect();
      setStacked(play.right > help.left + 0.5);
    };
    check();
    const observer = new ResizeObserver(check);
    observer.observe(playbar);
    observer.observe(helpRow);
    observer.observe(document.body);
    window.addEventListener('resize', check);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', check);
    };
  }, [playbarRef, helpRowRef]);
  return stacked;
}

export function App({ ui }: { ui: ReplayUI }): React.JSX.Element {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const fileRef = useRef<HTMLInputElement>(null);
  const playbarRef = useRef<HTMLDivElement>(null);
  const helpRowRef = useRef<HTMLDivElement>(null);
  const manifest = useUiState(s => s.manifest);
  const phase = useUiState(s => s.phase);
  const helpVisible = useUiState(s => s.helpVisible);
  const statusMessage = useUiState(s => s.statusMessage);
  const statusPhase = useUiState(s => s.statusPhase);
  const uiHidden = useUiState(s => s.uiHidden);
  const tip = useUiState(s => s.tip);
  // A layout effect completes the facade before main.tsx reads it.
  useLayoutEffect(() => {
    const canvas = canvasRef.current;
    const file = fileRef.current;
    if (!canvas || !file) return;
    ui.canvas = canvas;
    ui.file = file;
  }, [ui]);
  useEffect(() => {
    document.body.classList.toggle('ui-hidden', uiHidden);
    return () => { document.body.classList.remove('ui-hidden'); };
  }, [uiHidden]);

  // Warn before unload while a replay is loaded.
  const hasManifest = manifest !== null;
  useEffect(() => {
    if (!hasManifest) return;
    const onBeforeUnload = (event: BeforeUnloadEvent): void => {
      event.preventDefault();
    };
    window.addEventListener('beforeunload', onBeforeUnload);
    return () => window.removeEventListener('beforeunload', onBeforeUnload);
  }, [hasManifest]);

  const openFile = (): void => {
    void pickReplayFile(() => fileRef.current?.click()).then(file => {
      if (file) ui.onOpenFile?.(file);
    });
  };
  const showWelcome = !manifest;
  const isLoading = showWelcome && phase === 'loading';
  const isError = showWelcome && phase === 'error';
  // A status line that adds a reason beyond the phase default (for example the
  // asset-catalog warning). It must be visible on the welcome card.
  const extraStatus = statusMessage !== '' && statusMessage !== phaseMessage(phase);
  const bottomStacked = useBottomStacked(playbarRef, helpRowRef);

  // The welcome dialog unmounts with its OPEN button, so focus falls to the
  // body. Move it to the play button when it is enabled, otherwise to the
  // canvas, so the next Tab starts in the UI.
  const wasWelcome = useRef(showWelcome);
  useEffect(() => {
    if (wasWelcome.current && !showWelcome) {
      const target = ui.play.disabled ? canvasRef.current : ui.play;
      target?.focus();
    }
    wasWelcome.current = showWelcome;
  }, [showWelcome, ui]);

  return (
    <UiContext.Provider value={ui}>
      <div className={[
        uiHidden && 'ui-hidden',
        showWelcome && 'no-manifest',
        bottomStacked && 'stacked-bottom',
      ].filter(Boolean).join(' ')}>
        <div className="viewer-bg" inert={showWelcome}>
          <canvas id="scene" role="application" aria-label="Replay scene" tabIndex={showWelcome ? -1 : 0} ref={canvasRef} />
          <InfoPanel />
          <div className="right-rail">
            <StatsPanel />
            <ActivityPanel />
          </div>
          <div className="corner-stack">
            <CameraPanel />
          </div>
          <Playbar barRef={playbarRef} />
          <div className="panel-helpbtn" ref={helpRowRef}>
            <button type="button" className="btn" aria-expanded={helpVisible} aria-controls="help-pop" onClick={() => update(s => { s.helpVisible = !s.helpVisible; })}>
              Help
            </button>
            <button type="button" className="btn" onClick={() => update(s => {
              s.uiHidden = !s.uiHidden;
              // Hiding the UI also closes the Help popover and the inventory
              // tooltip, which would otherwise stay on screen over the scene.
              if (s.uiHidden) { s.helpVisible = false; s.tip = null; }
            })}>
              {uiHidden ? 'Show UI' : 'Hide UI'}
            </button>
          </div>
          <output id="status" className={showWelcome || statusMessage === '' ? 'status-line visually-hidden' : 'status-line'} role="status" data-phase={statusPhase ?? undefined}>
            {statusMessage}
          </output>
          <div className="top-credit">
            Rust Demo Preview | <a href="https://github.com/jxtt-dev" target="_blank" rel="noreferrer">github.com/jxtt-dev</a>
          </div>
          <HelpPop />
          <InventoryTip tip={tip} />
        </div>
        <input type="file" accept=".dem,.rustpack,.rustreplay" aria-label="Open replay" hidden ref={fileRef} />
        {showWelcome ? (
          <div className="welcome-overlay" role="dialog" aria-modal="true" aria-label="Open a replay">
            <div className="welcome-card">
              {isLoading ? (
                <>
                  <p>Loading replay…</p>
                  <div className="welcome-spinner" role="status" aria-label="Loading replay" />
                  {extraStatus ? <p className="welcome-status">{statusMessage}</p> : null}
                </>
              ) : (
                <>
                  <p>Open a .dem, .rustpack, or .rustreplay file, or drop it here</p>
                  {(isError || extraStatus) && statusMessage ? <p className="welcome-status">{statusMessage}</p> : null}
                  <button type="button" className="btn btn-primary" onClick={openFile} autoFocus>OPEN DEMO OR REPLAY</button>
                </>
              )}
            </div>
          </div>
        ) : null}
      </div>
    </UiContext.Provider>
  );
}

function HelpPop(): React.JSX.Element {
  const helpVisible = useUiState(s => s.helpVisible);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!helpVisible) return;
    const onDown = (event: PointerEvent): void => {
      const target = event.target;
      if (!(target instanceof Element)) return;
      if (ref.current?.contains(target)) return;
      if (target.closest('.panel-helpbtn')) return;
      update(s => { s.helpVisible = false; });
    };
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') update(s => { s.helpVisible = false; });
    };
    document.addEventListener('pointerdown', onDown);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('pointerdown', onDown);
      document.removeEventListener('keydown', onKey);
    };
  }, [helpVisible]);
  return (
    <div id="help-pop" className="help-pop" hidden={!helpVisible} ref={ref}>
      <button type="button" className="btn help-close" aria-label="Close help" onClick={() => update(s => { s.helpVisible = false; })}>
        X
      </button>
      <div className="help-grid">
        {HELP_SECTIONS.map(section => (
          <Fragment key={section.title}>
            <h3 className="help-title">{section.title}</h3>
            {section.rows.map(([keys, action]) => (
              <Fragment key={action}>
                <span className="help-keys">
                  {keys.map((key, index) => (key === '+' || key === '/'
                    ? <span key={index} className="help-sep">{key}</span>
                    : <kbd key={index}>{key}</kbd>))}
                </span>
                <span className="help-action">{action}</span>
              </Fragment>
            ))}
          </Fragment>
        ))}
      </div>
    </div>
  );
}
