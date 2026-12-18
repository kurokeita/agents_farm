// THROWAWAY PROTOTYPE. In-memory state; every "write" is a stub with a fake delay.
import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { ITEMS, INBOX, checkMove, type State } from './data';

const Ctx = createContext<any>(null);
export const useFarm = () => useContext(Ctx);

export function FarmProvider({ children }: { children: ReactNode }) {
  const [items, setItems] = useState(ITEMS);
  const [inbox, setInbox] = useState(INBOX);
  const [pending, setPending] = useState<Record<string, State>>({});
  const [moveAwaitingConfirm, setMoveAwaitingConfirm] = useState<any>(null);
  const [snack, setSnack] = useState('');
  const [flags, setFlags] = useState({ fail: false, reconnecting: false, stale: false, empty: false, hideOthers: false } as Record<string, any>);
  const [params, setParams] = useState<Record<string, string>>(() => Object.fromEntries(new URLSearchParams(location.search)));
  const [waiting, setWaiting] = useState<Record<string, State>>({});
  const max = flags.maxHands ?? 12;
  const starting = items.filter((it) => !it.run && (pending[it.id] === 'Triaging' || pending[it.id] === 'Working')).length;
  const busy = items.reduce((n, it) => n + (it.run?.agents.length ?? 0), 0) + starting;

  const setParam = (key: string, value?: string) => {
    const next = { ...params };
    if (value) next[key] = value; else delete next[key];
    history.replaceState(null, '', '?' + new URLSearchParams(next));
    setParams(next);
  };

  const commit = (id: string, to: State) => {
    const fail = flags.fail;
    setPending((p) => ({ ...p, [id]: to }));
    setTimeout(() => {
      setPending(({ [id]: _, ...rest }) => rest);
      if (fail) return setSnack(`Tracker write failed (HTTP 409). Item ${id} snapped back.`);
      setItems((all) => all.map((it) => it.id !== id ? it : {
        ...it, state: to,
        run: to === 'Triaging' || to === 'Working'
          ? { status: 'active', stage: to === 'Triaging' ? 'Triage' : 'Verify', agents: [to === 'Triaging' ? 'triage' : 'verify'], last: '1s' }
          : to === 'Drafted' || to === 'Ready-for-merge' ? it.run : undefined,
      }));
    }, 1200);
  };

  const plantOrWait = (id: string, to: State, startsRun?: boolean) => {
    if (startsRun && busy >= max) setWaiting((w) => ({ ...w, [id]: to })); else commit(id, to);
  };
  const unplant = (id: string) => setWaiting(({ [id]: _, ...rest }) => rest);

  useEffect(() => {
    const [next] = Object.entries(waiting);
    if (next && busy < max) { unplant(next[0]); commit(next[0], next[1]); }
  }, [waiting, busy, max]);

  const move = (id: string, to: State) => {
    const result = checkMove(items.find((it) => it.id === id)!, to);
    if (!result.ok) return result.why && setSnack(result.why);
    if (result.confirm || result.startsRun) setMoveAwaitingConfirm({ id, to, ...result }); else commit(id, to);
  };

  const setRun = (id: string, run: any) => setItems((all) => all.map((it) => it.id === id ? { ...it, run: run && { ...it.run, ...run } } : it));
  const dismiss = (id: string, message: string) => { setInbox((all) => all.filter((e) => e.id !== id)); setSnack(message); };

  const value = { items, inbox, pending, moveAwaitingConfirm, setMoveAwaitingConfirm, snack, setSnack, flags, setFlags, params, setParam, commit, move, setRun, dismiss, waiting, plantOrWait, unplant, busy, max };
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}
