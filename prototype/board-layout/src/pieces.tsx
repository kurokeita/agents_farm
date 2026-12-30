// THROWAWAY PROTOTYPE. Shared leaf pieces; each variant owns its own layout.
import { useState, type ReactNode } from 'react';
import {
  Alert, AppBar, Box, Button, ButtonGroup, Checkbox, Chip, Dialog, DialogActions, DialogContent, DialogTitle, Divider,
  FormControlLabel, LinearProgress, Link, Menu, MenuItem, Paper, Popover, Snackbar, Stack, Switch, Tab, Tabs, TextField,
  Toolbar, Tooltip, Typography,
} from '@mui/material';
import { DragDropProvider, useDraggable, useDroppable } from '@dnd-kit/react';
import { PROJECTS, STAGES, STATES, checkMove, transcript, type Entry, type Item, type State } from './data';
import { useFarm } from './store';

export const useProject = () => useFarm().params.project || PROJECTS[0].id;

export function TopBar({ children }: { children?: ReactNode }) {
  const { flags, setFlags, setParam, inbox } = useFarm();
  const project = useProject();
  const [settingsOpen, setSettingsOpen] = useState(false);
  return (
    <AppBar data-shot="topbar" position="static" color="default" elevation={1}>
      <Toolbar variant="dense" sx={{ gap: 2 }}>
        <Typography variant="h6">agents_farm</Typography>
        <Tabs value={project} onChange={(_, id) => { setParam('project', id); }}>
          {PROJECTS.map((p) => (
            <Tab key={p.id} value={p.id} label={`${inbox.some((e: Entry) => e.kind === 'warning' && e.project === p.id) ? '⚠ ' : ''}${p.id} · ${p.tracker}`} />
          ))}
        </Tabs>
        <Box sx={{ flex: 1 }} />
        {flags.reconnecting && <Chip size="small" color="warning" label="Reconnecting to the factory…" />}
        {flags.stale && <Chip size="small" color="warning" variant="outlined" label="Stale: last poll failed 3m ago" />}
        <FormControlLabel label="Hide others' items" control={<Switch size="small" checked={flags.hideOthers} onChange={(e) => setFlags({ ...flags, hideOthers: e.target.checked })} />} />
        <Button size="small" onClick={() => setSettingsOpen(true)}>Project settings</Button>
        {children}
      </Toolbar>
      <ProjectSettings open={settingsOpen} onClose={() => setSettingsOpen(false)} />
    </AppBar>
  );
}

function ProjectSettings({ open, onClose }: { open: boolean; onClose: () => void }) {
  const project = useProject();
  return (
    <Dialog open={open} onClose={onClose} fullWidth maxWidth="sm">
      <DialogTitle>Project settings: {project}</DialogTitle>
      <DialogContent>
        <Stack spacing={2} sx={{ mt: 1 }}>
          <TextField size="small" label="Board URL" defaultValue={`https://tracker.example/${project}/board`} />
          <TextField size="small" label="Clone path" defaultValue={`~/dev/${project}`} />
          <RunSettings />
          <TextField size="small" label="Quality gate commands (one per line)" multiline defaultValue={'cargo fmt --check\ncargo test'} />
          <TextField size="small" label="Branch name template" defaultValue="{kind}/{id}-{slug}" />
          <TextField size="small" label="Worktree setup (script or skill)" defaultValue="scripts/setup-worktree.sh" />
          <TextField size="small" label="Worktree teardown (script or skill)" defaultValue="scripts/teardown-worktree.sh" />
        </Stack>
      </DialogContent>
      <DialogActions><Button onClick={onClose}>Cancel</Button><Button variant="contained" onClick={onClose}>Save and check access</Button></DialogActions>
    </Dialog>
  );
}

export function RunSettings({ withInstructionFiles }: { withInstructionFiles?: boolean }) {
  const tier = (label: string, model: string) => (
    <Stack direction="row" spacing={1}>
      <TextField select size="small" label={`${label}: model`} defaultValue={model} sx={{ flex: 1 }}>
        {['haiku', 'sonnet', 'opus'].map((m) => <MenuItem key={m} value={m}>{m}</MenuItem>)}
      </TextField>
      <TextField select size="small" label="effort" defaultValue="medium" sx={{ width: 120 }}>
        {['low', 'medium', 'high'].map((m) => <MenuItem key={m} value={m}>{m}</MenuItem>)}
      </TextField>
    </Stack>
  );
  return (
    <Stack spacing={1.5}>
      <TextField size="small" type="number" label="Reviewers" defaultValue={3} sx={{ width: 120 }} />
      <Stack direction="row">
        <FormControlLabel label="Browser checks" control={<Switch size="small" defaultChecked />} />
        <FormControlLabel label="Security scan" control={<Switch size="small" />} />
      </Stack>
      {tier('Judging stages', 'opus')}
      {tier('Doing stages', 'sonnet')}
      {withInstructionFiles && (
        <Box>
          <Typography variant="caption">Instruction files for this run</Typography>
          {['docs/api-conventions.md', 'docs/testing.md', 'docs/frontend.md'].map((f) => (
            <FormControlLabel key={f} sx={{ display: 'flex' }} label={f} control={<Checkbox size="small" />} />
          ))}
        </Box>
      )}
    </Stack>
  );
}

export function Overlays() {
  const { moveAwaitingConfirm: move, setMoveAwaitingConfirm, commit, snack, setSnack } = useFarm();
  const close = () => setMoveAwaitingConfirm(null);
  return (
    <>
      <Dialog open={!!move} onClose={close} fullWidth maxWidth="xs">
        {move && (
          <>
            <DialogTitle>{move.choose ? `Plant ${move.id}: triage or work?` : move.startsRun ? `Start a run: ${move.id} to ${move.to}` : `Move ${move.id} to ${move.to}?`}</DialogTitle>
            <DialogContent>
              <Stack spacing={2} sx={{ mt: 1 }}>
                {move.choose && (
                  <Stack data-shot="plant-choice" direction="row" spacing={1}>
                    <Button fullWidth variant={move.to === 'Triaging' ? 'contained' : 'outlined'} onClick={() => setMoveAwaitingConfirm({ ...move, to: 'Triaging' })}>🌱 Run triage</Button>
                    <Button fullWidth variant={move.to === 'Working' ? 'contained' : 'outlined'} onClick={() => setMoveAwaitingConfirm({ ...move, to: 'Working' })}>🌿 Start work</Button>
                  </Stack>
                )}
                {move.confirm && <Alert severity="warning">{move.confirm}</Alert>}
                {move.startsRun && <RunSettings withInstructionFiles />}
              </Stack>
            </DialogContent>
            <DialogActions>
              <Button onClick={close}>Cancel</Button>
              <Button variant="contained" onClick={() => { commit(move.id, move.to); close(); }}>{move.startsRun ? 'Start run' : 'Confirm'}</Button>
            </DialogActions>
          </>
        )}
      </Dialog>
      <Snackbar open={!!snack} autoHideDuration={4000} onClose={() => setSnack('')} message={snack} anchorOrigin={{ vertical: 'top', horizontal: 'center' }} />
    </>
  );
}

export const inProgress = (item: Item) => item.state === 'Triaging' || item.state === 'Working';
export const waitingOnYou = (item: Item) => !!item.run && (item.run.status === 'paused' || !!item.run.why);
export const openThreads = (item: Item) => (item.threads ?? []).filter((t) => t.where === 'pr' && !t.resolved).length;

export function useBoard() {
  const { items, pending, move, flags } = useFarm();
  const project = useProject();
  const shown = items.filter((it: Item) => it.project === project && (!flags.hideOthers || it.owner === 'you'));
  return {
    itemsIn: (state: State): Item[] => shown.filter((it: Item) => (pending[it.id] ?? it.state) === state),
    onDragEnd: (event: any) => {
      const { source, target } = event.operation;
      if (!event.canceled && source && target) move(String(source.id), target.id as State);
    },
  };
}

function ItemCard({ item, onOpen }: { item: Item; onOpen: (id: string) => void }) {
  const { pending, params, setRun, flags } = useFarm();
  const mine = item.owner === 'you';
  const isPending = !!pending[item.id];
  const { ref } = useDraggable({ id: item.id, disabled: !mine || item.state === 'Done' || isPending });
  const stop = (e: any) => { e.stopPropagation(); setRun(item.id, null); };
  return (
    <Paper
      data-shot="card"
      ref={ref}
      onClick={() => onOpen(item.id)}
      variant="outlined"
      sx={{
        p: 1, cursor: 'pointer', opacity: isPending || flags.stale ? 0.55 : 1,
        borderColor: params.item === item.id ? 'primary.main' : undefined, borderWidth: params.item === item.id ? 2 : 1,
        borderLeft: 4, borderLeftColor: waitingOnYou(item) ? 'warning.main' : item.run ? 'success.main' : 'divider',
      }}
    >
      <Typography variant="caption" color="text.secondary">{item.kind} {item.id}{!mine && ` · ${item.owner} (read-only)`}</Typography>
      <Typography variant="body2" sx={{ mb: 0.5 }}>{item.title}</Typography>
      <Stack direction="row" sx={{ flexWrap: 'wrap', gap: 0.5, alignItems: 'center' }}>
        {isPending && <Chip size="small" label="Writing to tracker…" />}
        {item.run && !waitingOnYou(item) && <Chip size="small" color="success" label={`● ${item.run.stage}${item.run.agents.length > 1 ? ` · ${item.run.agents.length} agents` : ''} · ${item.run.last}`} />}
        {waitingOnYou(item) && <Tooltip title={item.run!.why}><Chip size="small" color="warning" label={`Waiting on you · ${item.run!.last}`} /></Tooltip>}
        {inProgress(item) && !item.run && <Chip size="small" variant="outlined" label="No agent" />}
        {openThreads(item) > 0 && <Chip size="small" variant="outlined" label={`💬 ${openThreads(item)} unresolved`} />}
        {item.run?.status === 'active' && <Button size="small" color="error" sx={{ minWidth: 0, py: 0 }} onClick={stop}>Stop</Button>}
      </Stack>
    </Paper>
  );
}

function Column({ state, items, onOpen }: { state: State; items: Item[]; onOpen: (id: string) => void }) {
  const { ref, isDropTarget } = useDroppable({ id: state });
  return (
    <Box data-shot="column" ref={ref} sx={{ flex: '1 0 150px', minWidth: 150, bgcolor: isDropTarget ? 'action.selected' : 'action.hover', borderRadius: 1, p: 0.75, display: 'flex', flexDirection: 'column', gap: 0.75 }}>
      <Typography variant="overline" sx={{ lineHeight: 1.6 }}>{state} · {items.length}</Typography>
      {items.map((item) => <ItemCard key={item.id} item={item} onOpen={onOpen} />)}
    </Box>
  );
}

export function Board({ onOpen }: { onOpen: (id: string) => void }) {
  const { flags } = useFarm();
  const project = useProject();
  const { itemsIn, onDragEnd } = useBoard();
  if (flags.empty) {
    return <Box sx={{ flex: 1, p: 4 }}><LinearProgress /><Typography sx={{ mt: 2 }} color="text.secondary">Waiting for the first poll of {project}…</Typography></Box>;
  }
  return (
    <DragDropProvider onDragEnd={onDragEnd}>
      <Box sx={{ flex: 1, minWidth: 0, display: 'flex', gap: 0.75, p: 1, overflow: 'auto', alignItems: 'stretch' }}>
        {STATES.map((state) => <Column key={state} state={state} onOpen={onOpen} items={itemsIn(state)} />)}
      </Box>
    </DragDropProvider>
  );
}

export function ItemHeader({ item, onClose, closeLabel }: { item: Item; onClose: () => void; closeLabel: string }) {
  const { setSnack } = useFarm();
  return (
    <Stack data-shot="item-header" direction="row" spacing={1} sx={{ alignItems: 'center' }}>
      <Box sx={{ flex: 1 }}>
        <Typography variant="caption" color="text.secondary">{item.project} · {item.kind} {item.id} · owner {item.owner}</Typography>
        <Typography variant="h6" sx={{ lineHeight: 1.2 }}>{item.title}</Typography>
      </Box>
      <Chip label={item.state} color="primary" variant="outlined" />
      <Button size="small" onClick={() => setSnack(`Reread item ${item.id} and its threads from the tracker`)}>Refresh</Button>
      <Button size="small" onClick={onClose}>{closeLabel}</Button>
    </Stack>
  );
}

export function StateButton({ item }: { item: Item }) {
  const { move } = useFarm();
  const [menuAnchor, setMenuAnchor] = useState<HTMLElement | null>(null);
  const [settingsAnchor, setSettingsAnchor] = useState<HTMLElement | null>(null);
  return (
    <>
      <ButtonGroup data-shot="state-button" size="small" variant="contained">
        <Button onClick={(e) => setMenuAnchor(e.currentTarget)}>Move to ▾</Button>
        <Button onClick={(e) => setSettingsAnchor(e.currentTarget)}>Run settings ▾</Button>
      </ButtonGroup>
      <Menu anchorEl={menuAnchor} open={!!menuAnchor} onClose={() => setMenuAnchor(null)}>
        {STATES.filter((s) => s !== item.state).map((s) => {
          const result = checkMove(item, s);
          return (
            <MenuItem key={s} disabled={!result.ok} onClick={() => { setMenuAnchor(null); move(item.id, s); }}>
              {s}{result.startsRun ? ' (starts a run)' : ''}{result.confirm ? ' (asks first)' : ''}
            </MenuItem>
          );
        })}
      </Menu>
      <Popover anchorEl={settingsAnchor} open={!!settingsAnchor} onClose={() => setSettingsAnchor(null)} anchorOrigin={{ vertical: 'bottom', horizontal: 'left' }}>
        <Box sx={{ p: 2, width: 340 }}><RunSettings withInstructionFiles /></Box>
      </Popover>
    </>
  );
}

export function RunBar({ item }: { item: Item }) {
  const { setRun, setSnack } = useFarm();
  const [note, setNote] = useState('');
  const run = item.run;
  if (!run) return <Typography variant="body2" color="text.secondary">{inProgress(item) ? 'In progress in the tracker, but no agent is running here.' : 'No run.'}</Typography>;
  const stageIndex = STAGES.indexOf(run.stage);
  return (
    <Stack data-shot="runbar" spacing={1}>
      <Stack direction="row" sx={{ gap: 0.5, flexWrap: 'wrap' }}>
        {(stageIndex < 0 ? [run.stage] : STAGES).map((stage, i) => (
          <Chip key={stage} size="small" label={stage} color={stage === run.stage ? (run.status === 'paused' ? 'warning' : 'success') : 'default'} variant={stageIndex >= 0 && i < stageIndex ? 'filled' : 'outlined'} />
        ))}
      </Stack>
      <Typography variant="body2">
        {run.status === 'paused' ? 'Paused' : 'Running'} at <b>{run.stage}</b> · {run.agents.length} agent{run.agents.length > 1 ? 's' : ''} · last event {run.last} ago
      </Typography>
      {run.why && <Alert severity="warning" sx={{ py: 0 }}>{run.why}</Alert>}
      <Stack direction="row" spacing={1} sx={{ alignItems: 'center' }}>
        {run.status === 'active' && <Button size="small" variant="outlined" onClick={() => setRun(item.id, { status: 'paused', why: 'Paused by you' })}>Pause</Button>}
        {run.status === 'paused' && <Button size="small" variant="contained" onClick={() => setRun(item.id, { status: 'active', why: undefined, last: '1s' })}>Continue</Button>}
        {run.status === 'paused' && <Button size="small" variant="outlined" onClick={() => { setRun(item.id, { status: 'active', why: undefined, last: '1s' }); setSnack(`Retrying ${run.stage} with a fresh agent${note ? ' and your note' : ''}`); }}>Retry stage</Button>}
        <Button size="small" color="error" onClick={() => setRun(item.id, null)}>Stop</Button>
      </Stack>
      {run.status === 'paused' && <TextField size="small" label="Note for the retry (optional)" value={note} onChange={(e) => setNote(e.target.value)} />}
    </Stack>
  );
}

export function Transcript({ item, height = 300 }: { item: Item; height?: number | string }) {
  const { setSnack } = useFarm();
  const agents = item.run?.agents ?? [];
  const [agent, setAgent] = useState(0);
  const [target, setTarget] = useState('shown');
  const [text, setText] = useState('');
  const current = agents[Math.min(agent, agents.length - 1)];
  const live = item.run?.status === 'active';
  const send = (how: string) => { setSnack(live ? `${how}: ${target === 'all' ? 'all agents' : current}` : 'Queued for the next stage'); setText(''); };
  return (
    <Stack data-shot="transcript" spacing={1}>
      {agents.length > 1 && (
        <Tabs value={Math.min(agent, agents.length - 1)} onChange={(_, v) => setAgent(v)} sx={{ minHeight: 32 }}>
          {agents.map((a) => <Tab key={a} label={a} sx={{ minHeight: 32, py: 0 }} />)}
        </Tabs>
      )}
      <Box sx={{ height, overflow: 'auto', bgcolor: 'grey.900', color: 'grey.100', p: 1, borderRadius: 1, fontFamily: 'monospace', fontSize: 12, display: 'flex', flexDirection: 'column-reverse' }}>
        <div>{current ? transcript(current).map((line, i) => <div key={i}>{line}</div>) : 'No transcript yet.'}</div>
      </Box>
      <Stack direction="row" spacing={1}>
        <TextField size="small" fullWidth placeholder={live ? 'Feedback for the agent' : 'No live agent: feedback queues for the next stage'} value={text} onChange={(e) => setText(e.target.value)} />
        {agents.length > 1 && (
          <TextField select size="small" value={target} onChange={(e) => setTarget(e.target.value)} sx={{ width: 150 }}>
            <MenuItem value="shown">To {current}</MenuItem>
            <MenuItem value="all">To all agents</MenuItem>
          </TextField>
        )}
        <Button size="small" variant="contained" onClick={() => send('Sent, read at the next tool boundary')}>Send</Button>
        <Button size="small" color="warning" disabled={!live} onClick={() => send('Interrupted now')} sx={{ whiteSpace: 'nowrap' }}>Interrupt now</Button>
      </Stack>
    </Stack>
  );
}

export function InboxList({ entries, onOpen }: { entries: Entry[]; onOpen?: (id: string) => void }) {
  const { dismiss, items } = useFarm();
  if (!entries.length) return <Typography variant="body2" color="text.secondary" sx={{ p: 1 }}>Nothing waits on you.</Typography>;
  return (
    <Stack data-shot="inbox" spacing={1}>
      {entries.map((entry) => {
        const item = items.find((it: Item) => it.id === entry.item);
        return (
          <Paper data-shot="entry" key={entry.id} variant="outlined" sx={{ p: 1, borderLeft: 4, borderLeftColor: entry.kind === 'warning' ? 'error.main' : 'warning.main' }}>
            <Typography variant="caption" color="text.secondary">
              {entry.project}{item ? <> · <Link component="button" onClick={() => onOpen?.(item.id)}>{item.id} {item.title}</Link></> : ' · project'}
            </Typography>
            <Typography variant="subtitle2">{entry.title}</Typography>
            {entry.kind === 'reply'
              ? <TextField size="small" fullWidth multiline defaultValue={entry.text} sx={{ my: 0.5 }} />
              : <Typography variant="body2" sx={{ mb: 0.5 }}>{entry.text}</Typography>}
            <Stack direction="row" sx={{ gap: 0.5, flexWrap: 'wrap' }}>
              {entry.kind === 'question' && (
                <>
                  {entry.options?.map((o) => <Button key={o} size="small" variant="outlined" onClick={() => dismiss(entry.id, `Answered: ${o}`)}>{o}</Button>)}
                  <TextField size="small" placeholder="Or type an answer" sx={{ flex: '1 0 140px' }} />
                  <Button size="small" variant="contained" onClick={() => dismiss(entry.id, 'Answer sent to the agent')}>Answer</Button>
                </>
              )}
              {entry.kind === 'notice' && <Button size="small" variant="outlined" onClick={() => onOpen?.(entry.item!)}>Open run</Button>}
              {entry.kind === 'reply' && (
                <>
                  <Button size="small" variant="contained" onClick={() => dismiss(entry.id, 'Reply posted to the thread')}>Post</Button>
                  <Button size="small" onClick={() => dismiss(entry.id, 'Reply skipped')}>Skip</Button>
                </>
              )}
              {entry.kind === 'teardown' && <Button size="small" variant="outlined" color="error" onClick={() => dismiss(entry.id, 'Worktree torn down')}>Tear down</Button>}
            </Stack>
          </Paper>
        );
      })}
    </Stack>
  );
}

export function Description({ item }: { item: Item }) {
  return (
    <Box data-shot="description">
      <Typography variant="body2" sx={{ mb: 1 }}>
        As a user I want this change so that the product behaves as described. (Rendered from the tracker's Markdown or HTML.)
      </Typography>
      <Typography variant="body2" component="div">
        <b>Acceptance criteria</b>
        <ul style={{ margin: '4px 0' }}><li>The behavior matches the description.</li><li>Existing tests still pass.</li></ul>
      </Typography>
      <Link href="#" variant="body2" onClick={(e) => e.preventDefault()}>🖼 Image: mockup.png (open item {item.id} in the tracker)</Link>
    </Box>
  );
}

export function Threads({ item }: { item: Item }) {
  const [showResolved, setShowResolved] = useState(false);
  const threads = item.threads ?? [];
  const group = (where: 'item' | 'pr', title: string) => {
    const all = threads.filter((t) => t.where === where);
    const resolved = all.filter((t) => t.resolved).length;
    return (
      <Box>
        <Typography variant="subtitle2">{title} ({all.length})</Typography>
        {!all.length && <Typography variant="body2" color="text.secondary">None.</Typography>}
        {all.filter((t) => showResolved || !t.resolved).map((thread, i) => (
          <Paper key={i} variant="outlined" sx={{ p: 1, mt: 0.5, opacity: thread.resolved ? 0.6 : 1 }}>
            {thread.file && <Typography variant="caption" sx={{ fontFamily: 'monospace' }}>{thread.file} · {thread.resolved ? 'resolved' : 'open'}</Typography>}
            {thread.comments.map((c, j) => <Typography key={j} variant="body2" sx={{ pl: j ? 2 : 0 }}><b>{c.who}</b>: {c.text}</Typography>)}
          </Paper>
        ))}
        {resolved > 0 && <Button size="small" onClick={() => setShowResolved(!showResolved)}>{showResolved ? 'Hide' : 'Show'} {resolved} resolved</Button>}
      </Box>
    );
  };
  return <Stack data-shot="threads" spacing={1.5}>{group('item', 'Work item comments')}{group('pr', 'Pull request review threads')}</Stack>;
}

export function Findings({ item }: { item: Item }) {
  const { setSnack } = useFarm();
  if (!item.findings) return null;
  return (
    <Box data-shot="findings">
      <Typography variant="subtitle2">Parked findings</Typography>
      {item.findings.map((f) => <FormControlLabel key={f} sx={{ display: 'flex' }} label={<Typography variant="body2">{f}</Typography>} control={<Checkbox size="small" />} />)}
      <TextField size="small" fullWidth multiline placeholder="Anything else to fix in the rework run" sx={{ my: 0.5 }} />
      <Button size="small" variant="contained" onClick={() => setSnack('Rework run started for the ticked findings')}>Fix</Button>
    </Box>
  );
}

export const Section = ({ title, children }: { title: string; children: ReactNode }) => (
  <Box><Divider textAlign="left" sx={{ mb: 1 }}><Typography variant="overline">{title}</Typography></Divider>{children}</Box>
);
