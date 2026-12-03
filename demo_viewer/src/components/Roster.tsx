import type * as React from 'react';
import { useEffect, useState, useCallback, useMemo, memo } from 'react';
import { clanGroup, useUiState, update } from '../state/store.ts';
import { useUi } from '../state/uiContext.ts';
import {
  buildRoster, rosterGroupOpens, rosterOpenTrigger, type RosterGroups, type RosterRowView,
} from '../state/players.ts';
import { NO_CLAN_KEY, clanColorCss } from '../utils.ts';
import { DefaultOpenDetails, EmptyState } from './ui.tsx';
import { rosterSummary } from './rosterSummary.ts';

/** Grouped clan roster. Group <details> elements keep a stable key, so a user
 * collapse survives a re-render. `openOn` carries the current search and the
 * label-click tick, so either one re-applies the open rule without a remount. */

function clanLabel(key: string): string {
  return key === NO_CLAN_KEY ? 'No Clan ID' : `Clan ID ${key}`;
}

/** One roster button. Memoized on primitive props so the 250ms
 * snapshot/active ticks do not reconcile 100-300 buttons when nothing changed. */
const PlayerButton = memo(function PlayerButton({ steamId, name, absent, selected, isRecorder, statusText, statusCls, onSelect }: {
  steamId: string;
  name: string;
  absent: boolean;
  selected: boolean;
  isRecorder: boolean;
  statusText: string | null;
  statusCls: string | null;
  onSelect: (steamId: string) => void;
}): React.JSX.Element {
  return (
    <button
      type="button"
      className={selected ? 'player selected' : 'player'}
      data-steam-id={steamId}
      disabled={absent}
      aria-pressed={selected}
      onClick={() => onSelect(steamId)}
    >
      <span className="name">{name}</span>
      {isRecorder ? <span className="rec">REC</span> : null}
      {statusText ? <span className={`status ${statusCls ?? ''}`}>{statusText}</span> : null}
    </button>
  );
});

function RosterGroup({ group, rows, title, defaultOpen, trigger, selectedSteamId, recorderId, onSelect }: {
  group: string;
  rows: readonly RosterRowView[];
  title: React.ReactNode;
  defaultOpen: boolean;
  trigger: string;
  selectedSteamId: string | null;
  recorderId: string | null;
  onSelect: (steamId: string) => void;
}): React.JSX.Element {
  return (
    <DefaultOpenDetails className="sub" openOn={trigger} defaultOpen={defaultOpen} data-group={group}>
      <summary>{title}</summary>
      {rows.map(row => (
        <PlayerButton
          key={row.steamId}
          steamId={row.steamId}
          name={row.name}
          absent={row.absent}
          selected={row.steamId === selectedSteamId}
          isRecorder={row.steamId === recorderId}
          statusText={row.statusText}
          statusCls={row.statusCls}
          onSelect={onSelect}
        />
      ))}
    </DefaultOpenDetails>
  );
}

export function Roster({ groups }: { groups: RosterGroups }): React.JSX.Element {
  const ctx = useUi();
  const selectedSteamId = useUiState(s => s.selectedSteamId);
  const recorderId = useUiState(s => s.recorderId);
  const playerSearch = useUiState(s => s.playerSearch);
  const rosterFocusClan = useUiState(s => s.rosterFocusClan);
  const openGroup = useUiState(s => s.openGroup);
  const openGroupTick = useUiState(s => s.openGroupTick);
  // Shared callback so memoized rows can bail when only the filtered set grew.
  const onSelect = useCallback((steamId: string): void => {
    ctx.selectPlayerBySteamId(steamId);
  }, [ctx]);
  // A scene-label click requests a group expand: scroll it into view.
  useEffect(() => {
    if (openGroupTick === 0 || openGroup === null) return;
    document.querySelector(`#roster [data-group="${CSS.escape(openGroup)}"]`)?.scrollIntoView({ block: 'nearest' });
  }, [openGroup, openGroupTick]);
  const hasQuery = playerSearch.trim().length > 0;
  const focused = rosterFocusClan !== null;
  return (
    <>
      {groups.keys.map(key => {
        const rows = groups.clans.get(key);
        if (!rows) return null;
        const group = clanGroup(key);
        const requested = openGroup === group ? openGroupTick : 0;
        const title = (
          <>
            <span className="clan-swatch" style={{ background: clanColorCss(key === NO_CLAN_KEY ? null : key) }} aria-hidden="true" />
            <span>{`${clanLabel(key)} · ${rows.length}`}</span>
          </>
        );
        const defaultOpen = rosterGroupOpens({
          requested: requested > 0, hasQuery, focused, isFocus: key === rosterFocusClan, noClan: key === NO_CLAN_KEY,
        });
        return (
          <RosterGroup
            key={key}
            group={group}
            rows={rows}
            title={title}
            defaultOpen={defaultOpen}
            trigger={rosterOpenTrigger(requested, playerSearch)}
            selectedSteamId={selectedSteamId}
            recorderId={recorderId}
            onSelect={onSelect}
          />
        );
      })}
      {groups.npcs.length > 0 ? (
        <RosterGroup
          key="npcs"
          group="npcs"
          rows={groups.npcs}
          title={`NPCs · ${groups.npcs.length}`}
          defaultOpen={rosterGroupOpens({ requested: openGroup === 'npcs', hasQuery, focused: false, isFocus: false, noClan: true })}
          trigger={rosterOpenTrigger(openGroup === 'npcs' ? openGroupTick : 0, playerSearch)}
          selectedSteamId={selectedSteamId}
          recorderId={recorderId}
          onSelect={onSelect}
        />
      ) : null}
      {groups.others.length > 0 ? (
        <RosterGroup
          key="others"
          group="others"
          rows={groups.others}
          title={`OTHER · ${groups.others.length}`}
          defaultOpen={rosterGroupOpens({ requested: openGroup === 'others', hasQuery, focused: false, isFocus: false, noClan: true })}
          trigger={rosterOpenTrigger(openGroup === 'others' ? openGroupTick : 0, playerSearch)}
          selectedSteamId={selectedSteamId}
          recorderId={recorderId}
          onSelect={onSelect}
        />
      ) : null}
    </>
  );
}

/** Expand targets only real clans: the no-clan group, NPCS, and OTHER never
 * auto-expand. */
function isIdClan(el: Element): boolean {
  const group = el.getAttribute('data-group');
  return group !== null && group.startsWith('clan:') && group !== `clan:${NO_CLAN_KEY}`;
}

export function RosterSection(): React.JSX.Element {
  const playerSearch = useUiState(s => s.playerSearch);
  const players = useUiState(s => s.players);
  const kinds = useUiState(s => s.kinds);
  const snapshot = useUiState(s => s.snapshot);
  const active = useUiState(s => s.active);
  const query = playerSearch.trim().toLowerCase();
  const groups = useMemo(
    () => players ? buildRoster(players, kinds, snapshot, active, query) : null,
    [players, kinds, snapshot, active, query],
  );
  const [anyOpen, setAnyOpen] = useState(true);
  const hasIdClan = groups?.keys.some(key => key !== NO_CLAN_KEY) ?? false;
  // Changes only when the group set changes, not on every presentation tick.
  const groupKey = groups ? `${groups.keys.join('|')}:${groups.npcs.length}:${groups.others.length}` : '';
  // Collapse and expand the same set: the ID clan groups. Recompute the label
  // from the DOM after the action so a user toggle and a click cannot disagree.
  const collapseAll = (): void => {
    document.querySelectorAll('#roster details[data-group]').forEach(el => {
      if (!isIdClan(el)) return;
      if (anyOpen) el.removeAttribute('open');
      else el.setAttribute('open', '');
    });
    setAnyOpen(Array.from(document.querySelectorAll('#roster details[data-group][open]')).some(isIdClan));
  };
  useEffect(() => {
    const recompute = (): void => {
      setAnyOpen(Array.from(document.querySelectorAll('#roster details[data-group][open]')).some(isIdClan));
    };
    recompute();
    const roster = document.querySelector('#roster');
    roster?.addEventListener('toggle', recompute, true);
    return () => { roster?.removeEventListener('toggle', recompute, true); };
  }, [groupKey]);
  if (!groups) return <EmptyState>No players loaded.</EmptyState>;
  return (
    <>
      <input
        type="search"
        placeholder="Search players…"
        aria-label="Search players"
        value={playerSearch}
        onChange={(event) => update(s => { s.playerSearch = event.currentTarget.value; })}
      />
      <div className="roster-meta">
        <span className="muted">{rosterSummary(groups)}</span>
        <button type="button" className="btn" title={anyOpen ? 'Collapse all clans' : 'Expand all clans'} disabled={!hasIdClan} onClick={collapseAll}>
          {anyOpen ? 'Collapse all' : 'Expand all'}
        </button>
      </div>
      <div id="roster" role="region" aria-label="Player roster">
        <Roster groups={groups} />
      </div>
    </>
  );
}
