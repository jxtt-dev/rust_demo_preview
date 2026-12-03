import type * as React from 'react';
import { useEffect, useRef } from 'react';
import { useUiState } from '../state/store.ts';
import { useUi } from '../state/uiContext.ts';
import { clanColorCss, realClanId, timeLabel } from '../utils.ts';
import { UNKNOWN_NAME } from '../state/players.ts';
import type { ActivityEvent } from '../replay/types.ts';
import { EmptyState, Panel } from './ui.tsx';

/** Top-right performance / entity counters. The store holds the precomputed
 * counts, so a render does no scene scan. */
export function StatsPanel(): React.JSX.Element {
  const fps = useUiState(s => s.fps);
  const frameMs = useUiState(s => s.frameMs);
  const entityCount = useUiState(s => s.entityCount);
  const buildingCount = useUiState(s => s.buildingCount);
  const playerCount = useUiState(s => s.playerCount);
  return (
    <section className="panel panel-stats">
      <div className="panel-body">
        <div className="metrics">
          <div className="metric">
            <b>{fps}</b>
            {' FPS '}
            <span>{frameMs}</span>
          </div>
          <div className="metric stat-cols">
            <span className="stat-col">
              ENTS: <b>{entityCount}</b>
            </span>
            <span className="stat-col">
              BUILD: <b>{buildingCount}</b>
            </span>
            <span className="stat-col">
              PLAYERS: <b>{playerCount}</b>
            </span>
          </div>
        </div>
      </div>
    </section>
  );
}

const ACTIVITY_TEXT: Record<ActivityEvent['kind'], string> = {
  died: 'died',
  disconnected: 'disconnected',
  left: 'left the recorded scene',
};

/** Player activity feed (deaths, disconnects, departures) plus the full
 * activity-log export. Auto-scrolls to the newest row on content change.
 * Subscribes to the content-stable activity slice, so it re-renders only when a
 * new activity row actually arrives, never on presentation ticks that left the
 * feed unchanged. */
export function ActivityPanel(): React.JSX.Element {
  const ctx = useUi();
  const activity = useUiState(s => s.activity);
  const activityTouched = useUiState(s => s.activityTouched);
  const exportActivityBusy = useUiState(s => s.exportActivityBusy);
  const exportActivityUnavailable = useUiState(s => s.exportActivityUnavailable);
  const log = useRef<HTMLDivElement>(null);
  const lastSeq = activity.at(-1)?.seq ?? -1;

  useEffect(() => {
    const el = log.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [lastSeq, activity.length]);

  const disabled = exportActivityUnavailable || exportActivityBusy;

  return (
    <Panel variant="panel" modifier="panel-activity" title="Activity">
        <div className="activity-log" role="log" aria-label="Player activity: deaths, disconnects, and departures" ref={log}>
          {!activityTouched ? (
            <div />
          ) : activity.length === 0 ? (
            <EmptyState className="activity-row muted">No activity recorded.</EmptyState>
          ) : activity.map(row => {
            const clanKey = realClanId(row.clanId);
            const who = row.name ?? row.steamId ?? UNKNOWN_NAME;
            return (
              <div className="activity-row" key={row.seq}>
                <span className="ts">{`[${timeLabel(row.tMs)}]`}</span>
                <span className="clan-swatch" style={{ background: clanColorCss(clanKey) }} aria-hidden="true" />
                {clanKey ? (
                  <>
                    <span className="clan">{`ID ${clanKey}`}</span>
                    <span className="dash">-</span>
                  </>
                ) : null}
                <span className="who">{who}</span>
                <span className={`act ${row.kind}`}>{ACTIVITY_TEXT[row.kind]}</span>
              </div>
            );
          })}
        </div>
        <div className="export-row">
          <button type="button" className="btn" disabled={disabled} onClick={() => ctx.onActivityExport?.()}>
            Export full activity log
          </button>
          <span className="activity-spinner" role="status" aria-label="Exporting activity log" hidden={!exportActivityBusy} />
        </div>
    </Panel>
  );
}
