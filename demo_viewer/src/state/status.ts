// Playback phase display policy shared by the facade.

import type { Phase } from './playback.ts';

const PHASE_MESSAGES: Record<Phase, string> = {
  open: 'Open a replay.', loading: 'Loading replay…', ready: 'Ready. Paused at 0.', playing: 'Playing',
  paused: 'Paused', seeking: 'Seeking…', buffering: 'Buffering…', ended: 'End of replay.', error: 'Could not open replay.',
};

/** Status line shown for a phase when the caller gives no reason. */
export function phaseMessage(phase: Phase): string { return PHASE_MESSAGES[phase]; }

/** True when the activity log cannot be exported in this phase. */
export function exportUnavailable(phase: Phase): boolean {
  return phase === 'open' || phase === 'loading' || phase === 'error';
}
