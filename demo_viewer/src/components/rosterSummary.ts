import type { RosterGroups } from '../state/players.ts';
import { NO_CLAN_KEY } from '../utils.ts';

/** One count with its noun in the singular or the plural form. */
function countLabel(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? '' : 's'}`;
}

/** Roster summary line: real clan groups only, and every identity row. */
export function rosterSummary(groups: RosterGroups): string {
  let players = groups.npcs.length + groups.others.length;
  for (const rows of groups.clans.values()) players += rows.length;
  const clans = groups.keys.filter(key => key !== NO_CLAN_KEY).length;
  return `${countLabel(clans, 'clan')} · ${countLabel(players, 'player')}`;
}
