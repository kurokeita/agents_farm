import { inProgress, openThreads, useProject, waitingOnYou } from './pieces';
import { useFarm } from './store';
import { STAGES, type Entry, type Item, type State } from './data';

export const BAG: State[] = ['New', 'Needs-info', 'Ready-for-human', 'Ready-for-agent'];
export const FIELD: State[] = ['Triaging', 'Working', 'Drafted', 'Ready-for-merge'];
export const GROWTH: Partial<Record<State, string>> = { 'Triaging': '🌱', 'Working': '🌿', 'Drafted': '🌾', 'Ready-for-merge': '🧺' };
export const PLANT: Partial<Record<State, { to?: State; label: string }>> = {
  'New': { label: 'Plant…' },
  'Needs-info': { to: 'Triaging', label: 'Plant for triage' },
  'Ready-for-human': { label: 'Plant…' },
  'Ready-for-agent': { to: 'Working', label: 'Plant and start work' },
};

const LADDER = ['Triage', ...STAGES, 'Drafted', 'Ready-for-merge'];
const CROPS = ['🌱', '🌱', '🌱', '🌿', '🌿', '🪴', '🪴', '🌳', '🌳', '🌳', '🌻', '🌻', '🌾', '🧺'];
export function growth(item: Item, state: State): { crop: string; scale: number; step: number; of: number } {
  const at = state === 'Triaging' ? 0 : state === 'Working' ? Math.max(1, LADDER.indexOf(item.run?.stage ?? '')) : LADDER.indexOf(state);
  return { crop: CROPS[at], scale: 0.5 + (0.5 * at) / (LADDER.length - 1), step: at + 1, of: LADDER.length };
}

export function plotStatus(item: Item): { tone: 'warn' | 'go' | 'idle'; text: string } {
  if (waitingOnYou(item)) return { tone: 'warn', text: `Needs you · ${item.run!.last}` };
  if (item.run) return { tone: 'go', text: `${item.run.stage}${item.run.agents.length > 1 ? ` · ${item.run.agents.length} agents` : ''} · ${item.run.last}` };
  if (inProgress(item)) return { tone: 'idle', text: item.owner === 'you' ? 'No agent' : `No agent · ${item.owner}` };
  if (openThreads(item)) return { tone: 'idle', text: `${openThreads(item)} unresolved threads` };
  return { tone: 'idle', text: item.state === 'Drafted' ? 'Draft PR open' : 'Ready to merge' };
}

export function useFarmView() {
  const { items, inbox, params, setParam, flags, pending, move, setMoveAwaitingConfirm } = useFarm();
  const project = useProject();
  const stateOf = (it: Item): State => pending[it.id] ?? it.state;
  const shown: Item[] = items.filter((it: Item) => it.project === project && (!flags.hideOthers || it.owner === 'you'));
  const item: Item | undefined = items.find((it: Item) => it.id === params.item);
  return {
    stateOf,
    plant: (seed: Item) => PLANT[seed.state]?.to ? move(seed.id, PLANT[seed.state]!.to) : setMoveAwaitingConfirm({ id: seed.id, to: 'Triaging', startsRun: true, choose: true }),
    seeds: (state: State) => shown.filter((it) => stateOf(it) === state),
    seedCount: shown.filter((it) => BAG.includes(stateOf(it))).length,
    plots: (state: State) => shown.filter((it) => stateOf(it) === state),
    allPlots: FIELD.flatMap((state) => shown.filter((it) => stateOf(it) === state)),
    merged: shown.filter((it) => stateOf(it) === 'Done'),
    item,
    open: (id?: string) => setParam('item', id),
    inbox: inbox as Entry[],
    itemInbox: (inbox as Entry[]).filter((e) => e.item === item?.id),
  };
}
