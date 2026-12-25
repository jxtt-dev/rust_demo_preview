import * as React from 'react';
import { useMemo, useState } from 'react';
import { update, useUiState } from '../state/store.ts';
import { useUi } from '../state/uiContext.ts';
import type { Manifest } from '../replay/types.ts';
import { UNKNOWN_NAME, latestName } from '../state/players.ts';
import { timeLabel } from '../utils.ts';
import { DefaultOpenDetails, EmptyState, Kv, KvRow, Panel } from './ui.tsx';
import { RosterSection } from './Roster.tsx';
import { PlayerInspector } from './PlayerInspector.tsx';
import { ViewSettings } from './ViewSettings.tsx';

// Demo section content: the Open button comes first, then file/duration/map
// metadata. Parser and scene warnings live in the Warnings section below Chat.

function RecorderRow(): React.JSX.Element | null {
  const ctx = useUi();
  const recorderId = useUiState(s => s.recorderId);
  const recorderName = useUiState(s => {
    if (!s.recorderId) return '';
    const observations = s.players?.players.find(player => player.steamId === s.recorderId)?.observations ?? [];
    return latestName(observations, s.currentMs) ?? s.recorderId;
  });
  const enabled = useUiState(s => s.recorderId !== null && s.snapshot !== null && s.active.has(s.recorderId));

  if (!recorderId) return null;
  return (
    <button
      type="button"
      className="recorder-btn"
      aria-label={`Open recorder ${recorderName} in the inspector`}
      disabled={!enabled}
      title="Open the recorder in the inspector"
      onClick={() => ctx.selectPlayerBySteamId(recorderId)}
    >
      {recorderName}
    </button>
  );
}

/** Terrain state that the reader must know about, or null for the real map.
 * The exporter marks a terrain that it rebuilt from the recording with a
 * coverage warning that starts with this text. */
function terrainNote(manifest: Manifest): string | null {
  if (manifest.terrain === null) return 'none (map not found)';
  const approximate = manifest.coverage.warnings.some(warning => warning.startsWith('Approximate terrain:'));
  return approximate ? 'approximate, rebuilt from the recording' : null;
}

export function DemoSection(): React.JSX.Element {
  const ctx = useUi();
  const manifest = useUiState(s => s.manifest);
  const fileName = useUiState(s => s.fileName);
  const recorderId = useUiState(s => s.recorderId);
  const duration = manifest ? timeLabel(manifest.durationMs) : '--:--';
  const mapInfo = useMemo(() => {
    if (!manifest) return 'unknown';
    const parts: string[] = [];
    const name = manifest.map.name;
    if (name) parts.push(name);
    const sizeValue = manifest.map.sizeMetres;
    if (sizeValue !== null && sizeValue !== undefined) parts.push(`${sizeValue} m`);
    const seed = manifest.map.seed;
    if (seed !== null && seed !== undefined) parts.push(`Seed: ${seed}`);
    return parts.join(' · ') || 'unknown';
  }, [manifest]);

  const coverage = manifest?.coverage ?? null;
  const terrain = manifest ? terrainNote(manifest) : null;

  return (
    <>
      <button type="button" className="btn" onClick={() => ctx.file.click()}>
        Open demo or replay
      </button>
      <Kv>
        <KvRow k="File">{fileName}</KvRow>
        <KvRow k="Duration">{duration}</KvRow>
        <KvRow k="Map Info">{mapInfo}</KvRow>
        {terrain ? <KvRow k="Terrain">{terrain}</KvRow> : null}
        {recorderId ? <KvRow k="Recorder"><RecorderRow /></KvRow> : null}
        {coverage ? <KvRow k="Gaps">{`${coverage.gaps.length}`}</KvRow> : null}
        {coverage ? <KvRow k="Unknown prefabs">{`${coverage.unknownPrefabIds.length}`}</KvRow> : null}
      </Kv>
    </>
  );
}

/** Chat sender button: enabled only while the identity has a live entity, so a
 * chat-only player cannot fire a selection that does nothing. */
function ChatSender({ steamId, who }: { steamId: string; who: string }): React.JSX.Element {
  const ctx = useUi();
  const selectable = useUiState(s => s.active.has(steamId));
  return (
    <button
      type="button"
      className="who recorder-btn"
      aria-label={`Select player ${who}`}
      title={selectable ? `Select player ${who}` : `${who} is not present in the scene`}
      disabled={!selectable}
      onClick={() => ctx.selectPlayerBySteamId(steamId)}
    >
      {`${who}:`}
    </button>
  );
}

/** Recorded chat content for the info panel: filter, log, and export button. */
function ChatContent(): React.JSX.Element {
  const ctx = useUi();
  const phase = useUiState(s => s.phase);
  const manifest = useUiState(s => s.manifest);
  const chat = useUiState(s => s.chat);
  const [filter, setFilter] = useState('');
  const unavailable = phase === 'open' || phase === 'loading' || phase === 'error';
  const seekDisabled = phase === 'open' || phase === 'loading';
  const query = filter.trim().toLowerCase();
  const visible = query.length === 0 ? chat : chat.filter(message => {
    const who = message.sender.name ?? message.sender.steamId ?? UNKNOWN_NAME;
    return who.toLowerCase().includes(query)
      || message.text.toLowerCase().includes(query)
      || (message.sender.steamId ?? '').toLowerCase().includes(query);
  });
  return (
    <>
      <input
        type="search"
        aria-label="Filter chat"
        placeholder="Filter by name, text, or Steam ID…"
        value={filter}
        onChange={event => setFilter(event.target.value)}
      />
      <div className="chat-log" role="log" aria-label="Recorded chat">
        {visible.length === 0 ? (
          <EmptyState className="chat-row muted">{chat.length === 0 ? 'No chat recorded.' : 'No chat matches the filter.'}</EmptyState>
        ) : visible.map(message => {
          const who = message.sender.name ?? message.sender.steamId ?? UNKNOWN_NAME;
          const label = timeLabel(message.tMs);
          const steamId = message.sender.steamId;
          return (
            <div className="chat-row" key={message.seq}>
              <button
                type="button"
                className="ts recorder-btn"
                aria-label={`Seek to ${label}`}
                title={`Seek to ${label}`}
                disabled={seekDisabled}
                onClick={() => ctx.onSeekTo?.(message.tMs)}
              >
                {`[${label}]`}
              </button>
              {steamId ? (
                <ChatSender steamId={steamId} who={who} />
              ) : (
                <span className="who">{`${who}:`}</span>
              )}
              <span className="msg">{message.text}</span>
            </div>
          );
        })}
      </div>
      <div className="export-row">
        <button type="button" className="btn" disabled={unavailable || !manifest} onClick={() => ctx.onExport?.()}>
          Export full chat log
        </button>
      </div>
    </>
  );
}

/** Chat section for the info panel. It subscribes to the content-stable chat
 * slice, so it re-renders only when a new chat row actually arrives, never on
 * presentation ticks that left the feed unchanged. */
export function ChatSection(): React.JSX.Element {
  return (
    <Panel title="Chat">
      <ChatContent />
    </Panel>
  );
}

/** Parser and scene warnings, rendered under Chat in the info panel. */
export function WarningsSection(): React.JSX.Element {
  const manifest = useUiState(s => s.manifest);
  const warnings = useUiState(s => s.warnings);
  const unsupported = manifest?.coverage.unsupportedFields ?? [];
  const logRows: string[] = useMemo(
    () => [...(manifest?.coverage.warnings ?? []), ...warnings],
    [manifest, warnings],
  );
  return (
    <Panel title="Warnings">
      <div role="log" aria-label="Warnings">
        {logRows.length === 0 ? (
          <EmptyState>No warnings.</EmptyState>
        ) : logRows.map((message, index) => (
          <div className="log-row" key={`${message}:${index}`}>
            <span className="wtag">[warn]</span>
            <span>{message}</span>
          </div>
        ))}
      </div>
      {unsupported.length > 0 ? (
        <details>
          <summary>{`Unsupported fields · ${unsupported.length}`}</summary>
          <div className="log-row"><span>{unsupported.join(', ')}</span></div>
        </details>
      ) : null}
    </Panel>
  );
}

// Left info panel: single scroll column with stacked collapsible sections.
// All section contents stay mounted so the facade refs owned by ViewSettings
// (view toggles/distances) exist from the first mount for createViewerApp bindings.

export function InfoPanel(): React.JSX.Element {
  const infoCollapsed = useUiState(s => s.infoCollapsed);

  return (
    <>
      <button
        type="button"
        className={infoCollapsed ? 'info-tab' : 'info-tab open'}
        aria-label="Toggle info panel"
        aria-expanded={!infoCollapsed}
        aria-controls="info-panel"
        onClick={() => update(s => {
          s.infoCollapsed = !s.infoCollapsed;
          if (s.infoCollapsed) s.tip = null;
        })}
      />
      <section id="info-panel" className={infoCollapsed ? 'panel panel-info collapsed' : 'panel panel-info'} aria-labelledby="info-heading" inert={infoCollapsed}>
        <div className="panel-heading" id="info-heading">Info Panel</div>
        <div className="panel-body">
          <DefaultOpenDetails className="section" defaultOpen>
            <summary>Demo</summary>
            <div className="section-body">
              <DemoSection />
            </div>
          </DefaultOpenDetails>

          <DefaultOpenDetails className="section">
            <summary>View</summary>
            <div className="section-body">
              <ViewSettings />
            </div>
          </DefaultOpenDetails>

          <DefaultOpenDetails className="section" defaultOpen>
            <summary>Players</summary>
            <div className="section-body">
              <RosterSection />
            </div>
          </DefaultOpenDetails>

          <PlayerInspector />

          <ChatSection />

          <WarningsSection />
        </div>
      </section>
    </>
  );
}
