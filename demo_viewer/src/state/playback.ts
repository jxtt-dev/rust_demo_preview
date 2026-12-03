// Playback state: the clock, its transition rules, and the in-flight request
// bookkeeping. It holds no DOM, worker, or selection state.

export type Phase = 'open' | 'loading' | 'ready' | 'playing' | 'paused' | 'seeking' | 'buffering' | 'ended' | 'error';
export type PendingKind = 'open' | 'seek' | 'advance' | null;

export const DEFAULT_SPEED = 1;

export const SPEED_PRESETS = [0.25, 0.5, 1, 2, 4, 10, 50, 100];

export class PlaybackState {
  phase: Phase = 'open';
  duration = 0;
  playing = false;
  pendingKind: PendingKind = null;
  pauseReason = '';
  anchorReplay = 0;
  anchorReal = 0;
  requestReal = 0;
  lastTarget = 0;
  speed = DEFAULT_SPEED;
  disposed = false;
  following = false;

  private readonly now: () => number;

  constructor(now: () => number = () => performance.now()) {
    this.now = now;
  }

  get pending(): boolean { return this.pendingKind !== null; }

  time(): number { return this.now(); }

  clampTarget(tMs: number): number {
    return Math.max(0, Math.min(this.duration, Math.round(tMs)));
  }

  /** Playback cursor at wall time `now`. */
  clockPosition(nowTime: number): number {
    return this.anchorReplay + (nowTime - this.anchorReal) * this.speed;
  }

  /** Whole-millisecond advance target. */
  clockTarget(nowTime: number): number {
    return Math.min(this.duration, Math.floor(this.clockPosition(nowTime)));
  }

  /** Anchor the play clock at a snapshot cursor. */
  anchorClock(tMs: number): void {
    this.anchorReplay = tMs;
    this.anchorReal = this.now();
  }

  beginRequest(kind: Exclude<PendingKind, null>, tMs: number): void {
    this.pendingKind = kind;
    this.requestReal = this.now();
    this.lastTarget = tMs;
  }

  /** Clear the pending request flags without publishing a reply. */
  settle(): void {
    this.pendingKind = null;
  }

  transition(next: Phase, reason = ''): boolean {
    if (next === 'playing' && this.phase === next && !reason) return false;
    this.phase = next;
    return true;
  }

  displayReason(next: Phase, reason: string): string {
    return reason || (next === 'paused' || next === 'ended' ? this.pauseReason : '');
  }

  clear(): void {
    this.playing = false;
    this.pendingKind = null;
    this.pauseReason = '';
    this.duration = 0;
    this.following = false;
  }
}
