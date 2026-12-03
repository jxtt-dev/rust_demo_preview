import type * as React from 'react';
import { useEffect, useLayoutEffect, useRef } from 'react';
import { getSnapshot, update, useUiState } from '../state/store.ts';
import { useUi } from '../state/uiContext.ts';
import { formatMs } from '../utils.ts';
import { DEFAULT_SPEED, SPEED_PRESETS } from '../state/playback.ts';
import { trackSeekKey } from '../state/shortcuts.ts';

/** Seek track inset and playhead width in CSS pixels. The values must match
 * `.track-bar` (left/right inset) and `.track-playhead` (width) in styles.css. */
const TRACK_INSET_PX = 6;
const PLAYHEAD_PX = 12;

/** Track fill and playhead offsets. The playhead is centered on the fill end. */
function trackGeometry(durationMs: number, tMs: number): { pct: string; px: string } {
  const fraction = durationMs > 0 ? Math.min(1, Math.max(0, tMs / durationMs)) : 0;
  return {
    pct: `${(fraction * 100).toFixed(3)}%`,
    px: `${(fraction * PLAYHEAD_PX).toFixed(2)}px`,
  };
}

/** Bottom playback bar: play/pause, click-to-edit clock, the seek track, and the
 * speed select (main binds the change event). `barRef` lets App measure the bar
 * against the Help/Hide row. */
export function Playbar({ barRef }: { barRef?: React.RefObject<HTMLDivElement | null> }): React.JSX.Element {
  const ctx = useUi();
  const phase = useUiState(s => s.phase);
  // The bar re-renders at most every 250 ms: the presented frame publishes
  // currentMs and paintMs (controller flushPresentation).
  const currentMs = useUiState(s => s.currentMs);
  const durationMs = useUiState(s => s.durationMs);
  const paintMs = useUiState(s => s.paintMs);
  const editingTime = useUiState(s => s.editingTime);
  const timeMode = useUiState(s => s.timeMode);
  const playEl = useRef<HTMLButtonElement>(null);
  const timeEl = useRef<HTMLButtonElement>(null);
  const speedEl = useRef<HTMLSelectElement>(null);
  const mmEl = useRef<HTMLInputElement>(null);
  const ssEl = useRef<HTMLInputElement>(null);
  const secEl = useRef<HTMLInputElement>(null);

  useLayoutEffect(() => { if (playEl.current) ctx.play = playEl.current; }, [ctx]);
  useLayoutEffect(() => { if (speedEl.current) ctx.speed = speedEl.current; }, [ctx]);

  const unavailable = phase === 'open' || phase === 'loading' || phase === 'error';
  const label = durationMs > 0
    ? `${formatMs(currentMs, timeMode)} / ${formatMs(durationMs, timeMode)}`
    : `${formatMs(currentMs, timeMode)} / --:--`;
  const geometry = trackGeometry(durationMs, paintMs ?? currentMs);

  // Focus and prefill the time segments when editing opens. currentMs is
  // deliberately not a dependency: the fields must not be overwritten while
  // the user types. The mode button is disabled while editing, so the inputs
  // cannot be replaced under the typed text.
  useEffect(() => {
    if (!editingTime) return;
    if (timeMode === 'seconds') {
      const sec = secEl.current;
      if (!sec) return;
      sec.value = String(Math.floor(currentMs / 1000));
      sec.focus();
      sec.select();
      return;
    }
    const mm = mmEl.current;
    const ss = ssEl.current;
    if (!mm || !ss) return;
    mm.value = String(Math.floor(currentMs / 60000));
    ss.value = String(Math.floor(currentMs / 1000) % 60).padStart(2, '0');
    mm.focus();
    mm.select();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- prefill only when the editor opens; typing must not reset it
  }, [editingTime, timeMode]);

  // Restore keyboard focus to the time button when the editor closes and focus
  // was dropped to the body (Enter/Escape hide the focused segment). An
  // outside click keeps its own focus target.
  const wasEditing = useRef(false);
  useLayoutEffect(() => {
    if (wasEditing.current && !editingTime && document.activeElement === document.body) timeEl.current?.focus();
    wasEditing.current = editingTime;
  }, [editingTime]);

  const openTimeEdit = (): void => {
    if (durationMs <= 0) return;
    update(s => { s.editingTime = true; });
  };

  const commitTimeEdit = (): void => {
    update(s => { s.editingTime = false; });
    const duration = getSnapshot().durationMs;
    if (timeMode === 'seconds') {
      const sec = secEl.current;
      if (!sec) return;
      const total = Number.parseInt(sec.value, 10);
      if (!Number.isFinite(total) || total < 0) return;
      const target = Math.min(duration, Math.max(0, total * 1000));
      update(s => { s.paintMs = target; });
      ctx.onSeekTo?.(target);
      return;
    }
    const mm = mmEl.current;
    const ss = ssEl.current;
    if (!mm || !ss) return;
    const minutes = Number.parseInt(mm.value, 10);
    const seconds = Number.parseInt(ss.value, 10);
    if (!Number.isFinite(minutes) || minutes < 0 || !Number.isFinite(seconds) || seconds < 0) return;
    // Seconds are clamped to the :SS column; minutes may exceed the total and
    // are clamped against the duration below.
    const target = Math.min(duration, Math.max(0, (minutes * 60 + Math.min(59, seconds)) * 1000));
    update(s => { s.paintMs = target; });
    ctx.onSeekTo?.(target);
  };

  const cancelTimeEdit = (): void => {
    update(s => { s.editingTime = false; });
  };

  const onTimeKeyDown = (event: React.KeyboardEvent<HTMLDivElement>): void => {
    if (event.key === 'Enter') { event.preventDefault(); commitTimeEdit(); return; }
    if (event.key === 'Escape') { event.preventDefault(); cancelTimeEdit(); return; }
    // typing "M:SS" flows: a colon in the minutes field advances to seconds
    if (event.key === ':' && event.target === mmEl.current) {
      event.preventDefault();
      const ss = ssEl.current;
      if (!ss) return;
      ss.focus();
      ss.select();
    }
  };

  const onTimeBlur = (event: React.FocusEvent<HTMLDivElement>): void => {
    if (!editingTime) return;
    // Tab between the two segments keeps editing open; leaving the control commits.
    if (event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget)) return;
    commitTimeEdit();
  };

  const onTrackClick = (event: React.MouseEvent<HTMLDivElement>): void => {
    const duration = getSnapshot().durationMs;
    if (duration <= 0) return;
    const rect = event.currentTarget.getBoundingClientRect();
    const fraction = Math.min(1, Math.max(0, (event.clientX - rect.left - TRACK_INSET_PX) / Math.max(1, rect.width - TRACK_INSET_PX * 2)));
    const target = Math.round(fraction * duration);
    update(s => { s.paintMs = target; });
    ctx.onSeekTo?.(target);
  };

  // The focused track owns its seek keys. The shared handler stops propagation,
  // so the global playback shortcut does not seek a second time.
  const onTrackKeyDown = (event: React.KeyboardEvent<HTMLDivElement>): void => {
    const snapshot = getSnapshot();
    if (snapshot.durationMs <= 0) return;
    const current = snapshot.paintMs ?? snapshot.currentMs;
    trackSeekKey(event, current, snapshot.durationMs, target => {
      update(s => { s.paintMs = target; });
      ctx.onSeekTo?.(target);
    });
  };

  const fillStyle = { width: geometry.pct };
  const playheadStyle = { left: `calc(${TRACK_INSET_PX}px + ${geometry.pct} - ${geometry.px})` };

  return (
    <div className="playbar" ref={barRef}>
      <button type="button" className="btn btn-primary btn-play" aria-label="Play / pause" disabled={unavailable} ref={playEl}>
        ▶
      </button>
      <button
        type="button"
        className="time"
        title="Click to edit time"
        disabled={unavailable}
        hidden={editingTime}
        onClick={openTimeEdit}
        ref={timeEl}
      >
        {label}
      </button>
      <button
        type="button"
        className="btn time-mode"
        title={timeMode === 'seconds' ? 'Switch to MM:SS' : 'Switch to seconds'}
        aria-label={timeMode === 'seconds' ? 'Switch to MM:SS' : 'Switch to seconds'}
        disabled={unavailable || editingTime}
        onClick={() => update(s => { s.timeMode = s.timeMode === 'seconds' ? 'mmss' : 'seconds'; })}
      >
        ◷
      </button>
      <div
        className="time-edit"
        role="group"
        aria-label={timeMode === 'seconds' ? 'Replay time (seconds)' : 'Replay time (MM:SS)'}
        hidden={!editingTime}
        onKeyDown={onTimeKeyDown}
        onBlur={onTimeBlur}
      >
        {timeMode === 'seconds' ? (
          <input type="text" className="time-edit-sec" inputMode="numeric" maxLength={6} autoComplete="off" aria-label="Seconds" ref={secEl} />
        ) : (
          <>
            <input type="text" className="time-edit-mm" inputMode="numeric" maxLength={3} autoComplete="off" aria-label="Minutes" ref={mmEl} />
            <span className="time-edit-colon">:</span>
            <input type="text" className="time-edit-ss" inputMode="numeric" maxLength={2} autoComplete="off" aria-label="Seconds" ref={ssEl} />
          </>
        )}
      </div>
      <div
        className="track"
        role="slider"
        tabIndex={0}
        title="Click to seek"
        aria-label="Seek"
        aria-valuemin={0}
        aria-valuemax={durationMs}
        aria-valuenow={Math.round(paintMs ?? currentMs)}
        aria-valuetext={label}
        onClick={onTrackClick}
        onKeyDown={onTrackKeyDown}
      >
        <div className="track-bar">
          <div className="track-fill" style={fillStyle} />
        </div>
        <div className="track-playhead" style={playheadStyle} />
      </div>
      <div className="speed-wrap">
        <select aria-label="Playback speed" disabled={unavailable} defaultValue={String(DEFAULT_SPEED)} ref={speedEl}>
          {SPEED_PRESETS.map(value => (
            <option key={value} value={value}>{`${value}x`}</option>
          ))}
        </select>
        <span className="caret">▾</span>
      </div>
    </div>
  );
}
