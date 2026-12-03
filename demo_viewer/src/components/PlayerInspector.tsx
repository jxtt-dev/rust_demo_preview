import * as React from 'react';
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { getSnapshot, subscribe, useUiState, update, type UiState } from '../state/store.ts';
import { useUi } from '../state/uiContext.ts';
import { UNKNOWN_NAME, entityById, equipmentDescription, healthText, heldItemDescription, isSteamId, latestName } from '../state/players.ts';
import { NO_CLAN_KEY, clanColorCss, containerKey, itemImageUrl, orderedItems, realClanId } from '../utils.ts';
import { DefaultOpenDetails, Kv, KvRow, CopyIcon, CheckIcon } from './ui.tsx';
import type { Components, EntityState, InventoryContainer, InventoryItem } from '../replay/types.ts';

// Static module-scope selectors: stable identity, so useSyncExternalStore
// resubscribes never and bails out when the narrow slice is unchanged.
function selectSelectedSteamId(s: UiState): string | null { return s.selectedSteamId; }
function selectInspectedEntity(s: UiState): EntityState | null {
  const id = s.selectedSteamId;
  return id === null ? null : s.active.get(id) ?? null;
}
function selectInspectedPresent(s: UiState): boolean { return selectInspectedEntity(s) !== null; }
function selectInspectedName(s: UiState): string | null {
  const id = s.selectedSteamId;
  if (id === null) return null;
  const liveName = s.active.get(id)?.components.player?.name ?? null;
  if (liveName !== null) return liveName;
  const observations = s.players?.players.find(player => player.steamId === id)?.observations;
  if (!observations) return UNKNOWN_NAME;
  return latestName(observations, s.currentMs) ?? UNKNOWN_NAME;
}
function selectRecorderId(s: UiState): string | null { return s.recorderId; }
function selectPrefabName(s: UiState): (prefabId: number) => string | null { return s.prefabName; }
function selectFollowing(s: UiState): boolean { return s.following; }
function selectInspectorMainOpen(s: UiState): boolean { return s.inspectorMainOpen; }

function showTooltip(cx: number, cy: number, name: string, short: string, id: string): void {
  update(s => {
    s.tip = { cx, cy, name, short, id };
  });
}

function hideTooltip(): void {
  update(s => { s.tip = null; });
}

/** React must own image removal so later inventory updates can replace it safely. */
function ItemIcon({ shortname }: { shortname: string }): React.JSX.Element | null {
  const [failed, setFailed] = useState(false);
  return failed ? null : (
    <img className="item-icon" loading="lazy" decoding="async" alt=""
      src={itemImageUrl(shortname)} onError={() => setFailed(true)} />
  );
}

/** One inventory slot. Memoized on item refs: the parent passes value-stable
 * container refs (see useStableContainer), so slots bail out when the entity
 * moved but its inventory did not change. */
const SlotBox = React.memo(function SlotBox({ item, heldItem }: {
  item: InventoryItem;
  heldItem: InventoryItem | null;
}): React.JSX.Element {
  const name = item.displayName ?? item.shortname ?? 'Unknown item';
  const isHeld = heldItem !== null && item.uid === heldItem.uid;
  const letter = (Array.from(item.displayName ?? item.shortname ?? '?')[0] ?? '?').toUpperCase();
  const itemId = item.itemId === null ? 'unknown' : String(item.itemId);
  const tip = (cx: number, cy: number): void => showTooltip(cx, cy, name, item.shortname ?? '', itemId);
  return (
    <div
      className={isHeld ? 'slot-box held' : 'slot-box'}
      role="img"
      aria-label={`${name} (item id ${itemId})`}
      onMouseEnter={(event) => tip(event.clientX, event.clientY)}
      onMouseLeave={hideTooltip}
    >
      <span className="ch">{letter}</span>
      {item.shortname ? (
        <ItemIcon key={item.uid ?? item.shortname} shortname={item.shortname} />
      ) : null}
      {item.amount !== null && item.amount !== undefined && item.amount > 1 ? (
        <span className="qty">{`x${item.amount}`}</span>
      ) : null}
    </div>
  );
});

function copySteamId(steamId: string): void {
  void navigator.clipboard?.writeText(steamId).catch(error => console.warn('clipboard write failed', error));
}

/** Value-stable inventory container: keeps the previous box while its content
 * key is unchanged, so entity patches that only move the player do not
 * invalidate the memoized inventory grids below. */
function useStableContainer(box: InventoryContainer | null): InventoryContainer | null {
  const key = containerKey(box);
  // containerKey covers every InventoryContainer field, so an equal key means
  // equal content; the memo must return the old reference for stable grids.
  // eslint-disable-next-line react-hooks/exhaustive-deps -- containerKey covers every InventoryContainer field
  return useMemo(() => box, [key]);
}

/** Live entity by id without subscribing to the whole snapshot: the getter
 * depends on the id, so unrelated ticks keep returning the same entity ref and
 * bail out. */
function useEntityById(entityId: string | null): EntityState | null {
  const get = useCallback((): EntityState | null => {
    if (entityId === null) return null;
    return entityById(getSnapshot().snapshot, entityId);
  }, [entityId]);
  return useSyncExternalStore(subscribe, get, get);
}

/** Mounted line: owns the only snapshot read in the inspector (a single
 * entity lookup when mounted), so the rest of the panel never subscribes to
 * the per-tick snapshot. Memoized on the equipment component ref. */
const MountedValue = React.memo(function MountedValue({ equipment, prefabName }: {
  equipment: Components['equipment'] | undefined;
  prefabName: (prefabId: number) => string | null;
}): React.JSX.Element {
  const row = useEntityById(equipment?.mountedEntity ?? null);
  const prefabId = row?.components.network.prefabId;
  const name = prefabId === null || prefabId === undefined ? null : prefabName(prefabId);
  return <>{equipmentDescription(equipment, name)}</>;
});

/** Rarely-changing rows (identity/clan). Memoized on primitives so health or
 * inventory ticks that replace the entity do not re-render this block. */
const InspectorStaticRows = React.memo(function InspectorStaticRows({ name, steamId, entityId, clanId }: {
  name: string;
  steamId: string;
  entityId: string | null;
  clanId: string | null;
}): React.JSX.Element {
  const clan = realClanId(clanId);
  const clanLabel = clanId === null ? 'unknown' : clan ?? NO_CLAN_KEY;
  // NPC rows carry a small server id, so only a SteamID64 becomes a profile link.
  const isSteam = isSteamId(steamId);
  const idLabel = isSteam ? 'Steam ID' : 'NPC ID';
  // Copy-button feedback: swap the copy glyph for a check for 0.5 s.
  const [copied, setCopied] = useState(false);
  const copyTimer = useRef<number | null>(null);
  useEffect(() => () => {
    if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
  }, []);
  const onCopy = (): void => {
    copySteamId(steamId);
    setCopied(true);
    if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
    copyTimer.current = window.setTimeout(() => setCopied(false), 500);
  };
  return (
    <>
      <KvRow k="Player">{name}</KvRow>
      <KvRow k={idLabel}>
        {isSteam ? (
          <a className="steam-link" href={`https://steamcommunity.com/profiles/${encodeURIComponent(steamId)}`} target="_blank" rel="noreferrer">{steamId}</a>
        ) : steamId}
        <button type="button" className="copy-btn" aria-label={`Copy ${idLabel}`} title={`Copy ${idLabel}`} onClick={onCopy}>
          {copied ? <CheckIcon size={12} /> : <CopyIcon />}
        </button>
      </KvRow>
      <KvRow k="Entity ID">{entityId ?? '—'}</KvRow>
      <span className="k">Clan</span>
      <span className="v clan-val">
        <span className="clan-swatch" style={{ background: clanColorCss(clan) }} />
        <span>{clanLabel}</span>
      </span>
    </>
  );
});

/** Frequently-changing rows (health/mounted/held). Memoized on primitives so
 * the static rows above skip their diff when only these change. */
const InspectorLiveRows = React.memo(function InspectorLiveRows({ healthLine, heldLine, equipment, prefabName }: {
  healthLine: string;
  heldLine: string;
  equipment: Components['equipment'] | undefined;
  prefabName: (prefabId: number) => string | null;
}): React.JSX.Element {
  return (
    <>
      <KvRow k="Health">{healthLine}</KvRow>
      <KvRow k="Mounted"><MountedValue equipment={equipment} prefabName={prefabName} /></KvRow>
      <KvRow k="Held">{heldLine}</KvRow>
    </>
  );
});

const InventoryGrid = React.memo(function InventoryGrid({ box, size, heldItem, numbered }: {
  box: InventoryContainer | null;
  size: number;
  heldItem: InventoryItem | null;
  numbered?: boolean;
}): React.JSX.Element {
  const placed = useMemo(() => orderedItems(box, size), [box, size]);
  return (
    <>
      {placed.map((item, index) => (
        <div className="slot" key={item?.uid ?? index}>
          {item ? <SlotBox item={item} heldItem={heldItem} /> : <div className="slot-box empty" />}
          {numbered ? <span className="slot-n">{index + 1}</span> : null}
        </div>
      ))}
    </>
  );
});

function InspectorLive(): React.JSX.Element | null {
  const ctx = useUi();
  // Narrow subscriptions only: the entity ref is stable while the inspected
  // player is unchanged, so unrelated ticks and time updates bail out here.
  const entity = useUiState(selectInspectedEntity);
  const displayName = useUiState(selectInspectedName);
  const recorderId = useUiState(selectRecorderId);
  const prefabName = useUiState(selectPrefabName);
  const following = useUiState(selectFollowing);
  const inspectorMainOpen = useUiState(selectInspectorMainOpen);

  const c = entity?.components as Components | undefined;
  const steamId = entity?.components.player?.steamId ?? null;
  const selected = entity !== null && steamId !== null;

  const title = selected && displayName ? `PLAYER INFO · ${displayName}` : 'PLAYER INFO';
  const deselect = (): void => {
    update(s => { s.selectedSteamId = null; s.inspectorSteamId = null; });
    // The camera must stop following a player that is no longer selected.
    if (following) ctx.setFollowing(false);
    ctx.onSelect?.(null);
  };
  const follow = (
    <button
      type="button"
      className="btn btn-follow"
      aria-pressed={following}
      hidden={!selected}
      onClick={() => ctx.setFollowing(!following, displayName ?? undefined)}
    >
      {following ? 'UNFOLLOW' : 'FOLLOW'}
    </button>
  );
  const close = (
    <button
      type="button"
      className="btn"
      aria-label="Deselect player"
      title="Deselect player"
      onClick={deselect}
    >
      {'✕'}
    </button>
  );

  const clanId = c?.affiliation?.clanId ?? null;
  const isRecorder = selected && steamId === recorderId;
  const health = c?.combat?.health ?? c?.metabolism?.health ?? null;
  const maxHealth = c?.combat?.maxHealth ?? c?.combat?.maxHealthOverride ?? null;
  const healthLine = isRecorder ? healthText(health, maxHealth) : 'unknown';
  const equipment = c?.equipment;
  const held = c?.heldItem?.itemUid ?? c?.heldEntity?.itemUid ?? null;
  const heldLine = heldItemDescription(held, c?.inventory);

  // Value-stable boxes: a move-only patch keeps the previous ref, so the
  // memoized grids below skip their diff when inventory did not change.
  const mainBox = useStableContainer(c?.inventory?.main ?? null);
  const wearBox = useStableContainer(c?.inventory?.wear ?? null);
  const beltBox = useStableContainer(c?.inventory?.belt ?? null);
  const heldItem = held ? beltBox?.items.find(item => item.uid === held) ?? null : null;

  let mainGrid: React.ReactNode = null;
  let gearSlots: React.ReactNode = null;
  let beltSlots: React.ReactNode = null;
  if (selected && entity) {
    mainGrid = isRecorder
      ? <InventoryGrid box={mainBox} size={24} heldItem={null} />
      : <p className="inv-unknown">unknown</p>;
    gearSlots = <InventoryGrid box={wearBox} size={8} heldItem={null} />;
    beltSlots = <InventoryGrid box={beltBox} size={6} heldItem={heldItem} numbered />;
  }

  if (!selected || !steamId || !displayName) return null;

  return (
    <>
      <div className="inspector-header">
        <span className="inspector-title">{title}</span>
        <span className="inspector-actions">
          {follow}
          {close}
        </span>
      </div>
      <div className="section-body">
        <Kv>
          <InspectorStaticRows name={displayName} steamId={steamId} entityId={entity?.entity ?? null} clanId={clanId} />
          <InspectorLiveRows healthLine={healthLine} heldLine={heldLine} equipment={equipment} prefabName={prefabName} />
        </Kv>
      </div>
      {/* INVENTORY block: order stays MAIN, GEAR, BELT. */}
      <DefaultOpenDetails className="sub" defaultOpen>
        <summary>INVENTORY</summary>
        <details className="sub" open={inspectorMainOpen} onToggle={(event) => update(s => { s.inspectorMainOpen = event.currentTarget.open; })}>
          <summary>MAIN</summary>
          <div className="inv-grid main">
            {mainGrid}
          </div>
        </details>
        <DefaultOpenDetails className="sub" defaultOpen>
          <summary>GEAR</summary>
          <div className="inv-grid gear">
            {gearSlots}
          </div>
        </DefaultOpenDetails>
        <DefaultOpenDetails className="sub" defaultOpen>
          <summary>BELT</summary>
          <div className="inv-grid">
            {beltSlots}
          </div>
        </DefaultOpenDetails>
      </DefaultOpenDetails>
    </>
  );
}

// Cheap inspector shell: hidden when nothing is selected; otherwise a static
// card in the panel flow that scrolls into view on roster selection
// (block:'nearest' leaves the roster scroll alone when already visible).
export function PlayerInspector(): React.JSX.Element | null {
  const inspectorRef = useRef<HTMLElement>(null);
  // Subscribe only to the selection identity and the selected entity (never
  // the live snapshot itself), so the shell re-renders on selection changes or
  // when the selected player despawns, not on every frame.
  const selectedSteamId = useUiState(selectSelectedSteamId);
  const present = useUiState(selectInspectedPresent);
  const selectionTick = useUiState(s => s.selectionTick);
  // Mirror the roster-click behavior: bring the inspector into view in the
  // scrollable panel ('nearest' skips the scroll entirely when already visible).
  useEffect(() => {
    if (selectionTick === 0) return;
    inspectorRef.current?.scrollIntoView({ block: 'nearest' });
  }, [selectionTick]);
  // A stale selection (the player despawned) has no panel to close, so hide the
  // empty card. It returns when the player respawns.
  if (selectedSteamId === null || !present) return null;
  return (
    <section className="section" aria-label="Current player info" ref={inspectorRef}>
      <InspectorLive />
    </section>
  );
}
