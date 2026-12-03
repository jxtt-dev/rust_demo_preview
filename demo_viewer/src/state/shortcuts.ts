/** Minimal keyboard event shape the shortcut handler needs. */
export interface PlaybackKey {
  readonly code: string;
  readonly shiftKey: boolean;
  readonly altKey: boolean;
  readonly metaKey: boolean;
  readonly ctrlKey: boolean;
  preventDefault(): void;
}

/** The playback bits shortcuts drive. */
export interface ShortcutTarget {
  hasSnapshot(): boolean;
  cursorMs(): number;
  durationMs(): number;
  togglePlay(): void;
  seek(tMs: number): void;
}

/** True when the keydown target is an editable field and shortcuts must be
 * ignored. The seek track is not editable: its own handler stops propagation. */
export function isEditingTarget(target: unknown): boolean {
  if (typeof HTMLElement === 'undefined') return false;
  return target instanceof HTMLElement &&
    (target.isContentEditable || target.closest('input, textarea, select, [role="textbox"]') !== null);
}

/** True when the keydown target handles this key itself, so the global playback
 * shortcut must not take it. An editable field owns every key. A button, link,
 * summary, or other activatable control owns only Space, its activation key;
 * the seek keys still work after a mouse click leaves focus on a button. */
export function targetOwnsKey(target: unknown, code: string): boolean {
  if (isEditingTarget(target)) return true;
  if (code !== 'Space' || typeof HTMLElement === 'undefined' || !(target instanceof HTMLElement)) return false;
  return target.closest('button, a[href], summary, [role="button"], [role="link"], [role="checkbox"], [role="switch"], [role="tab"], [role="menuitem"]') !== null;
}

const SEEK_KEYS = ['ArrowLeft', 'ArrowRight', 'Home', 'End'] as const;
type SeekKey = (typeof SEEK_KEYS)[number];

function isSeekKey(code: string): code is SeekKey {
  return (SEEK_KEYS as readonly string[]).includes(code);
}

/** Minimal key event of the focused seek track. */
export interface TrackKey extends PlaybackKey {
  stopPropagation(): void;
}

/** Run one seek key on the focused track. The track handles the key and stops
 * propagation, so the global shortcut does not seek a second time. */
export function trackSeekKey(e: TrackKey, cursorMs: number, durationMs: number, seek: (tMs: number) => void): boolean {
  const target = seekKeyTarget(e.code, cursorMs, durationMs, e.shiftKey);
  if (target === null) return false;
  e.preventDefault();
  e.stopPropagation();
  seek(target);
  return true;
}

/** Target time for a seek key, or null when the key is not a seek key. Arrow
 * keys step by 1 s, or 10 s with Shift. The result stays inside 0..durationMs. */
export function seekKeyTarget(code: string, currentMs: number, durationMs: number, shiftKey: boolean): number | null {
  if (!isSeekKey(code)) return null;
  const step = shiftKey ? 10_000 : 1_000;
  let target: number;
  switch (code) {
    case 'Home': target = 0; break;
    case 'End': target = durationMs; break;
    case 'ArrowLeft': target = currentMs - step; break;
    case 'ArrowRight': target = currentMs + step; break;
  }
  return Math.min(durationMs, Math.max(0, Math.round(target)));
}

export function playbackShortcut(e: PlaybackKey, unit: ShortcutTarget, editing: boolean): void {
  if (editing || e.altKey || e.metaKey || e.ctrlKey || !unit.hasSnapshot()) return;
  if (e.code === 'Space') {
    e.preventDefault();
    unit.togglePlay();
    return;
  }
  const target = seekKeyTarget(e.code, unit.cursorMs(), unit.durationMs(), e.shiftKey);
  if (target === null) return;
  e.preventDefault();
  unit.seek(target);
}
