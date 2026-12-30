import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import { BARN, CLEAN, S, walkIn, SHED, W, YARD, drawWorld, fitRestBed, slot, worldH, type World } from './scene';
import { BAG, FIELD, PLANT, growth, plotStatus, useFarmView } from './farmview';
import { DragDropProvider, useDraggable, useDroppable } from '@dnd-kit/react';
import '@fontsource/vt323';
import '@fontsource/press-start-2p';
import './handmade.css';
import { inProgress, openThreads, useBoard, useProject, waitingOnYou } from './pieces';
import { useFarm } from './store';
import { PROJECTS, STAGES, STATES, checkMove, tagsOf, transcript, type Entry, type Item, type State } from './data';

type Filter = { id: string; tags: string[]; mode: 'or' | 'and' };
const NO_FILTER: Filter = { id: '', tags: [], mode: 'or' };

function useFilter(panel: 'bag' | 'warehouse') {
  const project = useProject();
  const [, rerender] = useState(0);
  const key = `agents_farm:filter:${project}:${panel}`;
  const f: Filter = JSON.parse(localStorage.getItem(key) ?? 'null') ?? NO_FILTER;
  const keep = (it: Item) => it.id.includes(f.id.trim()) && (!f.tags.length || f.tags[f.mode === 'or' ? 'some' : 'every']((t) => tagsOf(it).includes(t)));
  const set = (next: Filter) => { localStorage.setItem(key, JSON.stringify(next)); rerender((n) => n + 1); };
  return { f, keep, set };
}

function FilterBar({ filter, items }: { filter: ReturnType<typeof useFilter>; items: Item[] }) {
  const { f, set } = filter;
  const all = [...new Set(items.flatMap(tagsOf))].sort();
  return (
    <div data-shot="filter" className="px-row" style={{ alignItems: 'end', flexWrap: 'wrap', gap: 6 }}>
      <label className="px-field" style={{ width: 140 }}>Id contains<input value={f.id} onChange={(e) => set({ ...f, id: e.target.value })} /></label>
      {all.map((tag) => <button key={tag} className={`px-btn tiny ${f.tags.includes(tag) ? 'good' : ''}`} onClick={() => set({ ...f, tags: f.tags.includes(tag) ? f.tags.filter((t) => t !== tag) : [...f.tags, tag] })}>{tag}</button>)}
      <button className="px-btn tiny" title="How several tags combine" onClick={() => set({ ...f, mode: f.mode === 'or' ? 'and' : 'or' })}>match: {f.mode}</button>
    </div>
  );
}

function Card({ item, onOpen }: { item: Item; onOpen: (id: string) => void }) {
  const { pending, params, setRun } = useFarm();
  const isPending = !!pending[item.id];
  const { ref } = useDraggable({ id: item.id, disabled: item.owner !== 'you' || item.state === 'Done' || isPending });
  const status = waitingOnYou(item) ? 'warn' : item.run ? 'go' : '';
  return (
    <div data-shot="card" ref={ref} className={`px-card${status} ${params.item === item.id ? 'open' : ''} ${isPending ? 'pending' : ''}`} onClick={() => onOpen(item.id)}>
      <small>{item.kind} {item.id}{item.owner !== 'you' && ` · ${item.owner} (read-only)`}</small>
      <div>{item.title}</div>
      <div className="px-tags">
        {isPending && <span className="px-tag">SAVING…</span>}
        {item.run && !waitingOnYou(item) && <span className="px-tag go">▶ {item.run.stage}{item.run.agents.length > 1 && ` x${item.run.agents.length}`} {item.run.last}</span>}
        {waitingOnYou(item) && <span className="px-tag warn" title={item.run!.why}>! NEEDS YOU {item.run!.last}</span>}
        {inProgress(item) && !item.run && <span className="px-tag">zzz NO AGENT</span>}
        {openThreads(item) > 0 && <span className="px-tag">✉ {openThreads(item)}</span>}
        {item.run?.status === 'active' && <button className="px-btn tiny bad" onClick={(e) => { e.stopPropagation(); setRun(item.id, null); }}>STOP</button>}
      </div>
    </div>
  );
}

function Column({ state, items, onOpen }: { state: State; items: Item[]; onOpen: (id: string) => void }) {
  const { ref, isDropTarget } = useDroppable({ id: state });
  return (
    <div data-shot="column" ref={ref} className={`px-col${isDropTarget ? 'target' : ''}`}>
      <div className="px-sign">{state} · {items.length}</div>
      {items.map((item) => <Card key={item.id} item={item} onOpen={onOpen} />)}
    </div>
  );
}

function Entries({ entries, onOpen }: { entries: Entry[]; onOpen?: (id: string) => void }) {
  const { dismiss, items } = useFarm();
  if (!entries.length) return <p>Nothing waits on you.</p>;
  return (
    <div data-shot="inbox">
      {entries.map((entry) => {
        const item = items.find((it: Item) => it.id === entry.item);
        return (
          <div data-shot="entry" key={entry.id} className={`px-panel entry${entry.kind === 'warning' ? 'bad' : ''}`}>
            <small>{entry.project} · {item ? <a onClick={() => onOpen?.(item.id)}>{item.id} {item.title}</a> : 'project'}</small>
            <b>{entry.title}</b>
            {entry.kind === 'reply' ? <textarea defaultValue={entry.text} rows={3} /> : <p>{entry.text}</p>}
            <div className="px-tags">
              {entry.kind === 'question' && entry.options?.map((o) => <button key={o} className="px-btn tiny" onClick={() => dismiss(entry.id, `Answered: ${o}`)}>{o}</button>)}
              {entry.kind === 'question' && <><input placeholder="Or type an answer" /><button className="px-btn tiny good" onClick={() => dismiss(entry.id, 'Answer sent to the agent')}>Answer</button></>}
              {entry.kind === 'notice' && <button className="px-btn tiny" onClick={() => onOpen?.(entry.item!)}>Open run</button>}
              {entry.kind === 'reply' && <><button className="px-btn tiny good" onClick={() => dismiss(entry.id, 'Reply posted to the thread')}>Post</button><button className="px-btn tiny" onClick={() => dismiss(entry.id, 'Reply skipped')}>Skip</button></>}
              {entry.kind === 'teardown' && <button className="px-btn tiny bad" onClick={() => dismiss(entry.id, 'Worktree torn down')}>Tear down</button>}
            </div>
          </div>
        );
      })}
    </div>
  );
}

function RunBox({ item }: { item: Item }) {
  const { setRun, setSnack, waiting, unplant, setMoveAwaitingConfirm } = useFarm();
  const mix = useContext(Mix);
  const run = item.run;
  if (!run && !inProgress(item)) return <p>No run.</p>;
  if (!run) return (
    <div className="px-tags">
      <span>In progress in the tracker, but no agent is running here.</span>
      {waiting[item.id]
        ? <><span className="px-tag warn">WAITING FOR A FARMHAND</span><button className="px-btn tiny" onClick={() => unplant(item.id)}>Cancel</button></>
        : item.owner === 'you' && <button className="px-btn tiny good" onClick={() => setMoveAwaitingConfirm({ id: item.id, to: item.state, startsRun: true })}>Start run</button>}
    </div>
  );
  const resume = { status: 'active', why: undefined, last: '1s' };
  const at = STAGES.indexOf(run.stage);
  return (
    <div data-shot="runbar" className="px-panel">
      {mix && <div className="px-steps">{(at < 0 ? [run.stage] : STAGES).map((stage, i) => <span key={stage} className={`px-tag ${stage === run.stage ? (run.status === 'paused' ? 'warn' : 'go') : i < at ? 'done' : ''}`}>{stage}</span>)}</div>}
      <b>{run.status === 'paused' ? '❚❚ PAUSED' : '▶ RUNNING'} at {run.stage}</b> · {run.agents.length} agent{run.agents.length > 1 && 's'} · last event {run.last} ago
      {run.why && <p className="px-tag warn">{run.why}</p>}
      <div className="px-tags">
        {run.status === 'active' && <button className="px-btn tiny" onClick={() => setRun(item.id, { status: 'paused', why: 'Paused by you' })}>Pause</button>}
        {run.status === 'paused' && <button className="px-btn tiny good" onClick={() => setRun(item.id, resume)}>Continue</button>}
        {run.status === 'paused' && <button className="px-btn tiny" onClick={() => { setRun(item.id, resume); setSnack(`Retrying ${run.stage} with a fresh agent`); }}>Retry stage</button>}
        <button className="px-btn tiny bad" onClick={() => setRun(item.id, null)}>Stop</button>
      </div>
      {mix && run.status === 'paused' && <label className="px-field">Note for the retry (optional)<input /></label>}
    </div>
  );
}

function Log({ item }: { item: Item }) {
  const { setSnack } = useFarm();
  const agents = item.run?.agents ?? [];
  const [index, setIndex] = useState(0);
  const agent = agents[Math.min(index, agents.length - 1)];
  const live = item.run?.status === 'active';
  return (
    <div data-shot="transcript">
      {agents.length > 1 && <div className="px-tags">{agents.map((a, i) => <button key={a} className={`px-btn tiny ${a === agent ? 'good' : ''}`} onClick={() => setIndex(i)}>{a}</button>)}</div>}
      <pre className="px-log">{agent ? transcript(agent).join('\n') : 'No transcript yet.'}</pre>
      <div className="px-tags">
        <input style={{ flex: 1 }} placeholder={live ? 'Feedback for the agent' : 'Queues for the next stage'} />
        <button className="px-btn tiny good" onClick={() => setSnack(live ? `Sent to ${agent}, read at the next tool boundary` : 'Queued for the next stage')}>Send</button>
        <button className="px-btn tiny bad" disabled={!live} onClick={() => setSnack(`Interrupted ${agent} now`)}>Interrupt now</button>
      </div>
    </div>
  );
}

function Drawer({ item, onClose }: { item: Item; onClose: () => void }) {
  const { move, commit, inbox, setSnack } = useFarm();
  const [tab, setTab] = useState('Overview');
  const [menuOpen, setMenuOpen] = useState(false);
  const itemInbox = inbox.filter((e: Entry) => e.item === item.id);
  const threads = item.threads ?? [];
  return (
    <aside className="px-side px-drawer">
      <div data-shot="item-header"><small>{item.project} · {item.kind} {item.id} · owner {item.owner}</small>
      <h2>{item.title}</h2></div>
      <div data-shot="state-button" className="px-tags">
        <span className="px-tag go">{item.state}</span>
        <span className="px-menu-anchor">
          <button className="px-btn tiny good" onClick={() => setMenuOpen(!menuOpen)}>Move to ▾</button>
          {menuOpen && (
            <div role="menu" className="px-panel px-menu">
              {STATES.filter((s) => s !== item.state).map((s) => (
                <button key={s} role="menuitem" disabled={!checkMove(item, s).ok} onClick={() => { setMenuOpen(false); move(item.id, s as State); }}>
                  {s}{checkMove(item, s).startsRun ? ' (starts a run)' : ''}{checkMove(item, s).confirm ? ' (asks first)' : ''}
                </button>
              ))}
            </div>
          )}
        </span>
        <button className="px-btn tiny" onClick={() => setSnack(`Reread item ${item.id} from the tracker`)}>Refresh</button>
        {(item.state === 'Drafted' || item.state === 'Ready-for-merge') && <button className="px-btn tiny" onClick={() => commit(item.id, 'Done')}>Simulate: merge PR</button>}
        <button className="px-btn tiny" onClick={onClose}>Close</button>
      </div>
      <div className="px-tabs">
        {['Overview', 'Log', `Inbox (${itemInbox.length})`, `Threads (${threads.length})`].map((t) => <button key={t} className={tab === t.split(' ')[0] ? 'on' : ''} onClick={() => setTab(t.split(' ')[0])}>{t}</button>)}
      </div>
      {tab === 'Overview' && (
        <>
          <div data-shot="description">
            <p>As a user I want this change so that the product behaves as described. (Rendered from the tracker's Markdown or HTML.)</p>
            <p><b>Acceptance criteria</b></p>
            <p>- The behavior matches the description.<br />- Existing tests still pass.</p>
            <p><a>[IMG] mockup.png (open item {item.id} in the tracker)</a></p>
          </div>
          <RunBox item={item} />
          {item.findings && (
            <div data-shot="findings" className="px-panel" style={{ marginTop: 10 }}>
              <b>Parked findings</b>
              {item.findings.map((f) => <label key={f} style={{ display: 'block' }}><input type="checkbox" /> {f}</label>)}
              <textarea rows={2} placeholder="Anything else to fix in the rework run" />
              <div className="px-tags"><button className="px-btn tiny good" onClick={() => setSnack('Rework run started for the ticked findings')}>Fix</button></div>
            </div>
          )}
        </>
      )}
      {tab === 'Log' && <><RunBox item={item} /><Log item={item} /></>}
      {tab === 'Inbox' && <Entries entries={itemInbox} />}
      {tab === 'Threads' && <div data-shot="threads">{threads.length ? threads.map((t, i) => (
        <div key={i} className="px-panel entry">
          <small>{t.where === 'pr' ? `PR · ${t.file} · ${t.resolved ? 'resolved' : 'open'}` : 'Work item comment'}</small>
          {t.comments.map((c, j) => <p key={j}><b>{c.who}</b>: {c.text}</p>)}
        </div>
      )) : <p>No threads.</p>}</div>}
    </aside>
  );
}

const Mix = createContext(false);

function RunSettingsPx({ manage }: { manage?: boolean }) {
  const { flags, setFlags } = useFarm();
  const files: string[] = flags.files ?? ['docs/api-conventions.md', 'docs/testing.md', 'docs/frontend.md'];
  const [path, setPath] = useState('');
  const tier = (label: string, model: string) => (
    <div className="px-row">
      <label className="px-field" style={{ flex: 1 }}>{label}: model<select defaultValue={model}>{['haiku', 'sonnet', 'opus'].map((m) => <option key={m}>{m}</option>)}</select></label>
      <label className="px-field" style={{ width: 120 }}>effort<select defaultValue="medium">{['low', 'medium', 'high'].map((m) => <option key={m}>{m}</option>)}</select></label>
    </div>
  );
  return (
    <div className="px-form">
      <label className="px-field" style={{ width: 120 }}>Reviewers<input type="number" defaultValue={3} /></label>
      <div className="px-row"><label><input type="checkbox" defaultChecked /> Browser checks</label><label><input type="checkbox" /> Security scan</label></div>
      {tier('Judging stages', 'opus')}
      {tier('Doing stages', 'sonnet')}
      {manage ? (
        <div data-shot="instruction-files">
          <small>Instruction files offered at every Plant</small>
          {files.map((f) => <div key={f} className="px-row" style={{ alignItems: 'center' }}><span style={{ flex: 1 }}>{f}</span><button className="px-btn" aria-label={`Remove ${f}`} onClick={() => setFlags({ ...flags, files: files.filter((x) => x !== f) })}>✕</button></div>)}
          <form className="px-row" onSubmit={(e) => { e.preventDefault(); if (path.trim() && !files.includes(path.trim())) setFlags({ ...flags, files: [...files, path.trim()] }); setPath(''); }}>
            <label className="px-field" style={{ flex: 1 }}>Path relative to the clone<input value={path} placeholder="docs/backend.md" onChange={(e) => setPath(e.target.value)} /></label>
            <button className="px-btn good" disabled={!path.trim()}>Add file</button>
          </form>
        </div>
      ) : (
        <div>
          <small>Instruction files for this run</small>
          {files.map((f) => <label key={f} style={{ display: 'block' }}><input type="checkbox" /> {f}</label>)}
        </div>
      )}
    </div>
  );
}

function Beds() {
  const view = useFarmView();
  const { pending, params } = useFarm();
  const plots = view.allPlots;
  const beds = Array.from({ length: Math.floor(plots.length / 4) + 1 }, (_, i) => plots.slice(i * 4, i * 4 + 4));
  return (
    <>
      {beds.map((bed, i) => (
        <div key={i} data-shot="bed" className="px-pen">
          <div className="px-plots">
            {bed.map((plot) => {
              const state = view.stateOf(plot);
              const grown = growth(plot, state);
              const status = plotStatus(plot);
              return (
                <div key={plot.id} data-shot="plot" className={`px-soil ${params.item === plot.id ? 'open' : ''} ${pending[plot.id] ? 'pending' : ''}`} onClick={() => view.open(plot.id)}>
                  <span className="px-chip">{state}</span>
                  <div data-shot="crop" style={{ fontSize: 60 * grown.scale, lineHeight: 1 }}>{grown.crop}{plot.run && !pending[plot.id] && <span style={{ fontSize: 18 }}>{'🧑‍🌾'.repeat(plot.run.agents.length)}</span>}</div>
                  <div className={`px-label ${status.tone}`}><b>{plot.title}</b><small>{status.tone === 'warn' && '🔔 '}{pending[plot.id] ? 'Writing to tracker…' : status.text}</small></div>
                </div>
              );
            })}
            {Array.from({ length: 4 - bed.length }, (_, n) => <div key={n} data-shot="empty-plot" className="px-soil bare">Bare soil.<br />Plant a seed from the bag.</div>)}
          </div>
        </div>
      ))}
    </>
  );
}

function Scene({ onDoor }: { onDoor: (door: 'bag' | 'warehouse') => void }) {
  const view = useFarmView();
  const { pending, params, flags, setFlags, busy, max } = useFarm();
  const project = useProject();
  const [panel, setPanel] = useState<'inbox' | 'hands' | null>(null);
  const resting = Math.max(0, max - busy);
  fitRestBed(max);
  const [, rerender] = useState(0);
  const farms = useRef<Record<string, (string | null)[]>>({});
  const watched = useRef(project);
  type Snap = { stage: number; of: number; hands: number; visit?: boolean };
  const last = useRef<Record<string, Snap>>({}), gone = useRef<Record<string, Snap>>({}), arriving = useRef<Record<string, { fresh: boolean }>>({});
  const signs = useRef<Record<string, { title: string; text: string; tone: string }>>({});
  if (watched.current !== project) { watched.current = project; last.current = {}; gone.current = {}; arriving.current = {}; signs.current = {}; }
  const firstOpen = !farms.current[project];
  const planted = (farms.current[project] ??= [null]);
  const ids = view.allPlots.map((plot) => plot.id);
  planted.forEach((id, i) => {
    if (!id) return;
    if (ids.includes(id)) { delete gone.current[id]; return; }
    const never = arriving.current[id];
    delete arriving.current[id];
    if (gone.current[id]) return;
    const snap = last.current[id];
    // With no farmhand on the plot, a free one comes over to clean it; with none free, the plot just goes (#25).
    const cleaner = snap && !never && (snap.hands > 0 ? snap : resting > 0 ? { ...snap, hands: 1, visit: true } : null);
    if (cleaner) gone.current[id] = cleaner; else planted[i] = null;
  });
  ids.filter((id) => !planted.includes(id)).sort((a, b) => Number(a) - Number(b)).forEach((id) => {
    const free = planted.indexOf(null), fresh = free < 0;
    if (fresh) planted.push(id); else planted[free] = id;
    if (!firstOpen && pending[id]) arriving.current[id] = { fresh };
  });
  while (planted.length > 1 && planted[planted.length - 1] === null) planted.pop();
  const count = planted.length;
  const cells = planted.map((id) => view.allPlots.find((plot) => plot.id === id));
  const canvasRef = useRef<HTMLCanvasElement>(null), overRef = useRef<HTMLCanvasElement>(null);
  const box = (r: { x: number; y: number; w: number; h: number }) => ({ left: r.x * S, top: r.y * S, width: r.w * S, height: r.h * S });
  const world = useRef<World>(null!);
  world.current = {
    farm: project, resting, stale: flags.stale,
    cleared: (slot) => {
      const list = farms.current[project], id = list?.[slot];
      if (id && gone.current[id]) { delete gone.current[id]; list[slot] = null; rerender((n) => n + 1); }
    },
    planted: (slot) => {
      const id = farms.current[project]?.[slot];
      if (id && arriving.current[id]) { delete arriving.current[id]; rerender((n) => n + 1); }
    },
    plots: cells.map((plot, i) => {
      const id = planted[i];
      if (!plot) return id && gone.current[id] ? { slot: i, ...gone.current[id], warn: false, faded: false, open: false, leaving: true } : { slot: i, bare: true as const };
      const grown = growth(plot, view.stateOf(plot));
      const starting = !plot.run && (pending[plot.id] === 'Triaging' || pending[plot.id] === 'Working');
      const snap = { stage: grown.step - 1, of: grown.of, hands: pending[plot.id] ? (starting ? 1 : last.current[plot.id]?.hands ?? 0) : plot.run?.agents.length ?? 0 };
      last.current[plot.id] = snap;
      return { slot: i, ...snap, warn: plotStatus(plot).tone === 'warn', faded: !!pending[plot.id] && !arriving.current[plot.id], open: params.item === plot.id, planting: arriving.current[plot.id] };
    }),
  };
  useEffect(() => {
    const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
    let frame = 0, last = -1;
    const loop = (now: number) => {
      if (now - last > 90) { last = now; drawWorld(canvasRef.current!, overRef.current!, world.current, calm ? 0 : now / 1000); }
      frame = requestAnimationFrame(loop);
    };
    frame = requestAnimationFrame(loop);
    return () => cancelAnimationFrame(frame);
  }, []);
  return (
    <div data-shot="farm" className="sc">
      <div className="sc-scroll">
        <div className="sc-world" style={{ width: W * S, height: worldH(count) * S }}>
          <canvas ref={canvasRef} onClick={() => view.open()} />
          <button data-shot="warehouse-button" className="sc-hit" style={box(BARN)} onClick={() => onDoor('warehouse')}><span className="sc-tag">Warehouse · {view.merged.length}</span></button>
          <button data-shot="bag-button" className="sc-hit" style={box(SHED)} onClick={() => onDoor('bag')}><span className="sc-tag">Seed bag · {view.seedCount}</span></button>
          <div data-shot="rest-bed" className="sc-hit" style={box(YARD)}><span className="sc-tag">Rest bed · {resting} of {max} free</span></div>
          {cells.map((plot, i) => {
            const at = slot(i);
            const style = { left: (at.x - 20) * S, top: (at.y - 16) * S, width: (at.w + 26) * S, height: (at.h + 36) * S };
            const id = planted[i], ghost = id && gone.current[id], sign = id && signs.current[id];
            if (!plot && ghost && sign) return (
              <div key={i} data-shot="plot" className="sc-hit through" style={style}>
                <div className={`sc-sign ${sign.tone} breaking`} style={{ animationDelay: `${walkIn(ghost, i)}s`, animationDuration: `${CLEAN}s` }}><b>{sign.title}</b><small>{sign.text}</small></div>
              </div>
            );
            if (!plot) return id ? null : <div key={i} data-shot="empty-plot" className="sc-hit through" style={style}><div className="sc-sign"><small>Bare soil</small></div></div>;
            if (arriving.current[plot.id]) return null;
            const status = plotStatus(plot);
            const shown = signs.current[plot.id] = { title: plot.title, text: pending[plot.id] ? 'Writing to tracker…' : `${view.stateOf(plot)} · ${status.text}`, tone: status.tone };
            return (
              <div key={i} data-shot="plot" className="sc-hit through" style={style} onClick={() => view.open(plot.id)}>
                <div className="sc-soil" style={{ left: 20 * S, top: 16 * S, width: at.w * S, height: at.h * S }} />
                <div className={`sc-sign ${shown.tone}`}><b>{shown.title}</b><small>{shown.text}</small></div>
              </div>
            );
          })}
          <canvas ref={overRef} className="over" />
        </div>
      </div>
      <div data-shot="toolbar" className="sc-bar">
        <button className="px-btn" onClick={() => setPanel(panel === 'inbox' ? null : 'inbox')}>✉ Inbox ({view.inbox.length})</button>
        <button className="px-btn good" onClick={() => onDoor('bag')}>🌰 Seed bag · {view.seedCount}</button>
        <button className="px-btn" onClick={() => onDoor('warehouse')}>🏚 Warehouse · {view.merged.length}</button>
        <button className={`px-btn ${busy >= max ? 'bad' : ''}`} onClick={() => setPanel('hands')}>🧑‍🌾 Farmhands {busy}/{max}</button>      </div>
      {panel === 'inbox' && <aside className="px-side sc-inbox"><h2>Inbox</h2><Entries entries={view.inbox} onOpen={view.open} /></aside>}
      {panel === 'hands' && (
        <div className="px-modal low" onClick={() => setPanel(null)}>
          <div role="dialog" data-shot="hands-setting" className="px-panel mix" style={{ maxHeight: '80vh', overflow: 'auto' }} onClick={(e) => e.stopPropagation()}>
            <h2>Farmhands</h2>
            <p>One set of settings for every farm.</p>
            <h3>Limit</h3>
            <label className="px-field">Most agents dispatched at once<input type="number" min={1} value={max} onChange={(e) => setFlags({ ...flags, maxHands: Math.max(1, Number(e.target.value)) })} /></label>
            <p>{busy} at work now across all farms, {resting} free. At the limit, a planted seed waits in the seed bag for a free farmhand.</p>
            <h3>Farm</h3>
            <label><input type="checkbox" checked={flags.hideOthers} onChange={(e) => setFlags({ ...flags, hideOthers: e.target.checked })} /> Hide others' items</label>
            <h3>Default run settings</h3>
            <p>Every Plant starts from these. You can still change them per run.</p>
            <RunSettingsPx manage />
            <div className="px-tags"><button className="px-btn" onClick={() => setPanel(null)}>Close</button></div>
          </div>
        </div>
      )}
    </div>
  );
}

export const SceneFarm = () => <Farm mix scene />;
export const CombinedFarm = () => <Farm mix />;
export const CombinedFarmJFont = () => <Farm mix jfont />;
export const PixelFarmHandmade = () => <Farm />;

function ProjectForm({ id, onClose }: { id?: string; onClose: () => void }) {
  const { setParam, setSnack } = useFarm();
  const known = PROJECTS.find((p) => p.id === id);
  const [name, setName] = useState(id ?? '');
  const [tracker, setTracker] = useState(known?.tracker ?? 'GitHub');
  const hook = (label: string, value: string) => (
    <div className="px-row">
      <label className="px-field" style={{ flex: 1 }}>{label}<input defaultValue={id ? value : ''} /></label>
      <label className="px-field" style={{ width: 120 }}>type<select defaultValue="script"><option>script</option><option>skill</option></select></label>
    </div>
  );
  const save = () => {
    if (!id) { PROJECTS.push({ id: name.trim(), tracker, warning: false }); setParam('project', name.trim()); }
    setSnack(`${id ? 'Saved' : 'Added'} ${name.trim()}: tracker and clone access checked`);
    onClose();
  };
  return (
    <div className="px-modal low" onClick={onClose}>
      <div role="dialog" data-shot="project-form" className="px-panel mix" style={{ maxHeight: '80vh', overflow: 'auto' }} onClick={(e) => e.stopPropagation()}>
        <h2>{id ? `Edit project ${id}` : 'Add project'}</h2>
        <div className="px-form">
          <label className="px-field">Name<input value={name} disabled={!!id} onChange={(e) => setName(e.target.value)} /></label>
          <label className="px-field">Tracker<select value={tracker} onChange={(e) => setTracker(e.target.value)}><option>GitHub</option><option>Azure DevOps</option></select></label>
          <label className="px-field">Board URL<input defaultValue={id ? `https://tracker.example/${id}/board` : ''} /></label>
          {tracker === 'Azure DevOps' && (
            <div className="px-row">
              <label className="px-field" style={{ flex: 1 }}>Area path<input defaultValue={id ? `${id}\\Team` : ''} /></label>
              <label className="px-field" style={{ flex: 1 }}>Iteration<select><option>Team's current iteration</option><option>Fixed path</option><option>Any</option></select></label>
            </div>
          )}
          <label className="px-field">Clone path<input defaultValue={id ? `~/dev/${id}` : ''} /></label>
          <label className="px-field">Quality gate commands (one per line)<textarea rows={2} defaultValue={id ? 'cargo fmt --check\ncargo test' : ''} /></label>
          <label className="px-field">Branch name template<input defaultValue="{kind}/{id}-{slug}" /></label>
          {hook('Worktree setup', 'scripts/setup-worktree.sh')}
          {hook('Worktree teardown', 'scripts/teardown-worktree.sh')}
        </div>
        <p>Run defaults and the farmhand limit are in the Farmhands pane.</p>
        <div className="px-tags"><button className="px-btn" onClick={onClose}>Cancel</button><button className="px-btn good" disabled={!name.trim() || (!id && PROJECTS.some((p) => p.id === name.trim()))} onClick={save}>Save and check access</button></div>
      </div>
    </div>
  );
}

function Shell({ children, mix, jfont, scene }: { children: ReactNode; mix?: boolean; jfont?: boolean; scene?: boolean }) {
  const { items, inbox, params, setParam, flags, setFlags, moveAwaitingConfirm: ask, setMoveAwaitingConfirm, plantOrWait, busy, max, snack, setSnack } = useFarm();
  const project = useProject();
  const [inboxOpen, setInboxOpen] = useState(!scene);
  const [projectForm, setProjectForm] = useState<'add' | 'edit' | null>(null);
  const item: Item | undefined = items.find((it: Item) => it.id === params.item);
  const handsFull = busy >= max;
  const open = (id?: string) => setParam('item', id);
  useEffect(() => {
    if (!snack) return;
    const timer = setTimeout(() => setSnack(''), 4000);
    return () => clearTimeout(timer);
  }, [snack]);
  return (
    <Mix.Provider value={!!mix}>
    <div className={`px ${jfont ? 'jfont' : ''}`}>
      <header data-shot="topbar" className="px-bar">
        <h1>🌻 agents_farm</h1>
        {PROJECTS.map((p) => (
          <button key={p.id} className={`px-btn ${p.id === project ? 'good' : ''}`} onClick={() => setParam('project', p.id)}>
            {inbox.some((e: Entry) => e.kind === 'warning' && e.project === p.id) && '! '}{p.id}
          </button>
        ))}
        {scene && <button className="px-btn" aria-label={`Edit project ${project}`} title={`Edit project ${project}`} onClick={() => setProjectForm('edit')}>⚙</button>}
        {scene && <button className="px-btn" aria-label="Add project" title="Add project" onClick={() => setProjectForm('add')}>+</button>}
        <span style={{ flex: 1 }} />
        {flags.reconnecting && <span className="px-tag warn">RECONNECTING…</span>}
        {flags.stale && <span className="px-tag warn">STALE: POLL FAILED 3m AGO</span>}
        <label><input type="checkbox" checked={flags.hideOthers} onChange={(e) => setFlags({ ...flags, hideOthers: e.target.checked })} /> Hide others' items</label>
        {!scene && <button className="px-btn" onClick={() => setInboxOpen(!inboxOpen)}>✉ Inbox ({inbox.length})</button>}
      </header>
      <main className={scene ? 'over' : ''}>
        {inboxOpen && <aside className="px-side"><h2>Inbox</h2><Entries entries={inbox} onOpen={open} /></aside>}
        {flags.empty ? <div className="px-board"><p className="px-sign">Waiting for the first poll…</p></div> : children}
        {item && <Drawer item={item} onClose={() => open()} />}
      </main>
      {ask && (
        <div className="px-modal">
          <div role="dialog" className={`px-panel ${mix ? 'mix' : ''}`}>
            <h2>{ask.choose ? `Plant ${ask.id}: triage or work?` : ask.startsRun ? `Start a run: ${ask.id} to ${ask.to}` : `Move ${ask.id} to ${ask.to}?`}</h2>
            {ask.choose && (
              <div data-shot="plant-choice" className="px-tags">
                <button className={`px-btn ${ask.to === 'Triaging' ? 'good' : ''}`} onClick={() => setMoveAwaitingConfirm({ ...ask, to: 'Triaging' })}>🌱 Run triage</button>
                <button className={`px-btn ${ask.to === 'Working' ? 'good' : ''}`} onClick={() => setMoveAwaitingConfirm({ ...ask, to: 'Working' })}>🌿 Start work</button>
              </div>
            )}
            {ask.confirm && <p className="px-tag warn">{ask.confirm}</p>}
            {ask.startsRun && handsFull && <p className="px-tag warn">All farmhands are busy. The seed waits in the seed bag until one is free.</p>}
            {ask.startsRun && mix && <RunSettingsPx />}
            {ask.startsRun && !mix && (
              <p>
                <label>Reviewers <input type="number" defaultValue={3} style={{ width: 60 }} /></label><br />
                <label><input type="checkbox" defaultChecked /> Browser checks</label> <label><input type="checkbox" /> Security scan</label><br />
                <label>Judging stages <select><option>opus</option><option>sonnet</option></select></label> <label>Doing stages <select><option>sonnet</option><option>opus</option></select></label>
              </p>
            )}
            <div className="px-tags">
              <button className="px-btn" onClick={() => setMoveAwaitingConfirm(null)}>Cancel</button>
              <button className="px-btn good" onClick={() => { plantOrWait(ask.id, ask.to, ask.startsRun); setMoveAwaitingConfirm(null); }}>{ask.startsRun ? (handsFull ? 'Plant and wait' : 'Start run') : 'Confirm'}</button>
            </div>
          </div>
        </div>
      )}
      {projectForm && <ProjectForm key={projectForm + project} id={projectForm === 'edit' ? project : undefined} onClose={() => setProjectForm(null)} />}
      {snack && <div data-shot="toast" className="px-toast px-panel">{snack}</div>}
    </div>
    </Mix.Provider>
  );
}

export function PixelHandmade() {
  const { flags, setParam } = useFarm();
  const { itemsIn, onDragEnd } = useBoard();
  return (
    <Shell>
      <DragDropProvider onDragEnd={onDragEnd}>
        <div className={`px-board ${flags.stale ? 'stale' : ''}`}>{STATES.map((state) => <Column key={state} state={state} items={itemsIn(state)} onOpen={(id) => setParam('item', id)} />)}</div>
      </DragDropProvider>
    </Shell>
  );
}

function Farm({ mix, jfont, scene }: { mix?: boolean; jfont?: boolean; scene?: boolean }) {
  const view = useFarmView();
  const { pending, params, flags, waiting, unplant } = useFarm();
  const bagFilter = useFilter('bag'), warehouseFilter = useFilter('warehouse');
  const [door, setDoor] = useState<'bag' | 'warehouse' | null>(null);
  const openFrom = (id: string) => { view.open(id); setDoor(null); };
  return (
    <Shell mix={mix} jfont={jfont} scene={scene}>
      <div className="px-stage">
        {scene && <Scene onDoor={setDoor} />}
        {!scene && <div data-shot="farm" className={`px-farm ${mix ? `px-beds plot-${params.plot ?? 3}` : ''} ${flags.stale ? 'stale' : ''}`}>
          {mix && <Beds />}
          {!mix && FIELD.map((state) => (
            <div key={state} data-shot="bed" className="px-pen">
              <div className="px-sign">{state} · {view.plots(state).length}</div>
              <div className="px-tiles">
                {view.plots(state).map((plot) => (
                  <div key={plot.id} data-shot="plot" className={`px-tile ${params.item === plot.id ? 'open' : ''} ${pending[plot.id] ? 'pending' : ''}`} onClick={() => view.open(plot.id)}>
                    <div data-shot="crop" className="px-crop" style={{ fontSize: 44 * growth(plot, state).scale }}>{growth(plot, state).crop}</div>
                    <div>{plot.title}</div>
                    <span className={`px-tag ${plotStatus(plot).tone}`}>{pending[plot.id] ? 'SAVING…' : plotStatus(plot).text}</span>
                  </div>
                ))}
              </div>
            </div>
          ))}
        </div>}
        {!scene && <div className="px-hud">
          <button data-shot="bag-button" className={`px-btn big good ${mix ? 'hud' : ''}`} onClick={() => setDoor('bag')}>🌰 Seed bag · {view.seedCount}</button>
          <button data-shot="warehouse-button" className={`px-btn big ${mix ? 'hud' : ''}`} onClick={() => setDoor('warehouse')}>🏚 Warehouse · {view.merged.length}</button>
        </div>}
      </div>
      {door === 'bag' && (
        <div className="px-modal low" onClick={() => setDoor(null)}>
          <div role="dialog" className="px-panel wide" onClick={(e) => e.stopPropagation()}>
            <h2>🌰 Seed bag · {view.seedCount} items not planted yet</h2>
            <FilterBar filter={bagFilter} items={BAG.flatMap(view.seeds)} />
            <div className="px-bag">
              {BAG.map((state) => (
                <div key={state} data-shot="bag-column" className="px-col">
                  <div className="px-sign">{state} · {view.seeds(state).filter(bagFilter.keep).length}</div>
                  {view.seeds(state).filter(bagFilter.keep).map((seed) => (
                    <div key={seed.id} data-shot="seed" className={`px-card ${pending[seed.id] ? 'pending' : ''}`}>
                      <small>{seed.kind} {seed.id}</small>
                      <a onClick={() => openFrom(seed.id)}>{seed.title}</a>
                      <div className="px-tags">
                        {waiting[seed.id] ? <><span className="px-tag warn">WAITING FOR A FARMHAND</span><button className="px-btn tiny" onClick={() => unplant(seed.id)}>Un-plant</button></>
                          : seed.owner === 'you'
                            ? <button className="px-btn tiny good" onClick={() => view.plant(seed)}>{PLANT[state]!.label}</button>
                            : <small>Not yours to plant</small>}
                      </div>
                    </div>
                  ))}
                </div>
              ))}
            </div>
            <div className="px-tags"><button className="px-btn" onClick={() => setDoor(null)}>Close the bag</button></div>
          </div>
        </div>
      )}
      {door === 'warehouse' && (
        <div className="px-modal low" onClick={() => setDoor(null)}>
          <div role="dialog" className="px-panel" style={{ width: 520 }} onClick={(e) => e.stopPropagation()}>
            <h2>🏚 Warehouse · {view.merged.length} merged items</h2>
            <FilterBar filter={warehouseFilter} items={view.merged} />
            {view.merged.filter(warehouseFilter.keep).map((it) => (
              <div key={it.id} data-shot="crate" className="px-card" style={{ marginBottom: 8 }}>
                <small>📦 {it.kind} {it.id} · merged</small>
                <a onClick={() => openFrom(it.id)}>{it.title}</a>
              </div>
            ))}
            <div className="px-tags"><button className="px-btn" onClick={() => setDoor(null)}>Close the warehouse</button></div>
          </div>
        </div>
      )}
    </Shell>
  );
}
