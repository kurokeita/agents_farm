import { useState, type ReactNode } from 'react';
import { Badge, Box, Button, Chip, Dialog, DialogContent, DialogTitle, LinearProgress, Link, Paper, Popover, Stack, Tab, Tabs, Typography } from '@mui/material';
import { Description, Findings, InboxList, ItemHeader, RunBar, Section, StateButton, Threads, TopBar, Transcript } from './pieces';
import { BAG, FIELD, GROWTH, PLANT, growth, plotStatus, useFarmView } from './farmview';
import { useFarm } from './store';
import type { Item } from './data';

const TONE = { warn: 'warning', go: 'success', idle: 'default' } as const;

function SeedBag({ open, onClose }: { open: boolean; onClose: () => void }) {
  const view = useFarmView();
  const { pending } = useFarm();
  return (
    <Dialog open={open} onClose={onClose} maxWidth="lg" fullWidth>
      <DialogTitle>🌰 Seed bag · {view.seedCount} items not planted yet</DialogTitle>
      <DialogContent>
        <Box sx={{ display: 'grid', gridTemplateColumns: 'repeat(4, minmax(0, 1fr))', gap: 1.5 }}>
          {BAG.map((state) => (
            <Box key={state} data-shot="bag-column" sx={{ bgcolor: 'action.hover', borderRadius: 1, p: 1, display: 'flex', flexDirection: 'column', gap: 1, minHeight: 260 }}>
              <Typography variant="overline">{state} · {view.seeds(state).length}</Typography>
              {view.seeds(state).map((seed) => (
                <Paper key={seed.id} data-shot="seed" variant="outlined" sx={{ p: 1, opacity: pending[seed.id] ? 0.5 : 1 }}>
                  <Typography variant="caption" color="text.secondary">{seed.kind} {seed.id}{seed.owner !== 'you' && ` · ${seed.owner} (read-only)`}</Typography>
                  <Link component="button" variant="body2" underline="hover" color="inherit" sx={{ display: 'block', textAlign: 'left', mb: 0.75 }} onClick={() => { view.open(seed.id); onClose(); }}>{seed.title}</Link>
                  {seed.owner === 'you'
                    ? <Button size="small" variant="contained" onClick={() => view.plant(seed)}>🌱 {PLANT[state]!.label}</Button>
                    : <Typography variant="caption" color="text.secondary">Not yours to plant</Typography>}
                </Paper>
              ))}
            </Box>
          ))}
        </Box>
      </DialogContent>
    </Dialog>
  );
}

function Warehouse({ open, onClose }: { open: boolean; onClose: () => void }) {
  const view = useFarmView();
  return (
    <Dialog open={open} onClose={onClose} maxWidth="sm" fullWidth>
      <DialogTitle>🏚 Warehouse · {view.merged.length} merged items</DialogTitle>
      <DialogContent>
        <Stack spacing={1}>
          {view.merged.map((it) => (
            <Paper key={it.id} data-shot="crate" variant="outlined" sx={{ p: 1, display: 'flex', gap: 1.5, alignItems: 'center' }}>
              <Typography sx={{ fontSize: 22 }}>📦</Typography>
              <Box sx={{ flex: 1 }}>
                <Typography variant="caption" color="text.secondary">{it.kind} {it.id} · merged</Typography>
                <Link component="button" variant="body2" underline="hover" color="inherit" sx={{ display: 'block', textAlign: 'left' }} onClick={() => { view.open(it.id); onClose(); }}>{it.title}</Link>
              </Box>
            </Paper>
          ))}
        </Stack>
      </DialogContent>
    </Dialog>
  );
}

function useDoors() {
  const view = useFarmView();
  const [door, setDoor] = useState<'bag' | 'warehouse' | null>(null);
  const button = (which: 'bag' | 'warehouse', big?: boolean) => (
    <Button data-shot={`${which}-button`} size={big ? 'large' : 'small'} variant="contained" color={which === 'bag' ? 'primary' : 'inherit'} onClick={() => setDoor(which)} sx={big ? { fontSize: 17, px: 2.5, py: 1.25, boxShadow: 6 } : undefined}>
      {which === 'bag' ? `🌰 Seed bag · ${view.seedCount}` : `🏚 Warehouse · ${view.merged.length}`}
    </Button>
  );
  const dialogs = <><SeedBag open={door === 'bag'} onClose={() => setDoor(null)} /><Warehouse open={door === 'warehouse'} onClose={() => setDoor(null)} /></>;
  return { button, dialogs };
}

function InboxPopover({ label }: { label: string }) {
  const view = useFarmView();
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  return (
    <>
      <Badge badgeContent={view.inbox.length} color="warning"><Button size="small" variant="outlined" onClick={(e) => setAnchor(e.currentTarget)}>{label}</Button></Badge>
      <Popover anchorEl={anchor} open={!!anchor} onClose={() => setAnchor(null)} anchorOrigin={{ vertical: 'bottom', horizontal: 'right' }} transformOrigin={{ vertical: 'top', horizontal: 'right' }}>
        <Box sx={{ width: 420, maxHeight: '70vh', overflow: 'auto', p: 1 }}><InboxList entries={view.inbox} onOpen={(id) => { view.open(id); setAnchor(null); }} /></Box>
      </Popover>
    </>
  );
}

const FirstPoll = () => <Box sx={{ flex: 1, p: 4 }}><LinearProgress /><Typography sx={{ mt: 2 }}>The farm is empty until the first poll returns…</Typography></Box>;

function Frame({ bar, children }: { bar: ReactNode; children: ReactNode }) {
  const { flags } = useFarm();
  return (
    <Box sx={{ height: '100vh', display: 'flex', flexDirection: 'column' }}>
      <TopBar>{bar}</TopBar>
      <Box sx={{ flex: 1, minHeight: 0, display: 'flex', position: 'relative', filter: flags.stale ? 'grayscale(0.6)' : 'none' }}>{flags.empty ? <FirstPoll /> : children}</Box>
    </Box>
  );
}

export function AlmanacFarm() {
  const view = useFarmView();
  const { pending } = useFarm();
  const doors = useDoors();
  const item = view.item;
  return (
    <Frame bar={<>{doors.button('bag')}{doors.button('warehouse')}<InboxPopover label="Letterbox" /></>}>
      {item ? (
        <Box sx={{ flex: 1, overflow: 'auto', p: 2 }}>
          <ItemHeader item={item} onClose={() => view.open()} closeLabel="← Back to the farm" />
          <Box sx={{ display: 'grid', gridTemplateColumns: 'minmax(0, 5fr) minmax(0, 6fr)', gap: 3, mt: 2 }}>
            <Stack spacing={2}><StateButton item={item} /><Section title="Description"><Description item={item} /></Section><Section title="Threads"><Threads item={item} /></Section><Findings item={item} /></Stack>
            <Stack spacing={2}>
              {view.itemInbox.length > 0 && <Section title="Waiting on you"><InboxList entries={view.itemInbox} /></Section>}
              <Section title="Run"><RunBar item={item} /></Section>
              <Section title="Live log"><Transcript item={item} height={420} /></Section>
            </Stack>
          </Box>
        </Box>
      ) : (
        <Box data-shot="farm" sx={{ flex: 1, overflow: 'auto', p: 2, pb: 9, display: 'flex', flexDirection: 'column', gap: 2 }}>
          {FIELD.map((state, i) => (
            <Box key={state} data-shot="bed" sx={{ display: 'flex', gap: 2, borderTop: '3px double', borderColor: 'divider', pt: 1.5 }}>
              <Box sx={{ width: 170, flexShrink: 0 }}>
                <Typography variant="overline" color="text.secondary">Bed {['I', 'II', 'III', 'IV'][i]}</Typography>
                <Typography variant="h6">{GROWTH[state]} {state}</Typography>
                <Typography variant="body2" color="text.secondary">{view.plots(state).length} planted</Typography>
              </Box>
              <Stack direction="row" sx={{ flexWrap: 'wrap', gap: 1.5 }}>
                {view.plots(state).map((plot) => (
                  <Paper key={plot.id} data-shot="plot" variant="outlined" onClick={() => view.open(plot.id)} sx={{ width: 200, p: 1.25, cursor: 'pointer', opacity: pending[plot.id] ? 0.5 : 1, borderTop: 5, borderTopStyle: 'solid', borderTopColor: plotStatus(plot).tone === 'warn' ? 'warning.main' : plotStatus(plot).tone === 'go' ? 'success.main' : 'divider' }}>
                    <Box sx={{ display: 'flex', justifyContent: 'space-between', alignItems: 'flex-end', height: 44 }}>
                      <Typography variant="caption" color="text.secondary">{plot.kind} {plot.id} · stage {growth(plot, state).step}/{growth(plot, state).of}</Typography>
                      <Typography data-shot="crop" sx={{ fontSize: 40 * growth(plot, state).scale, lineHeight: 1 }}>{growth(plot, state).crop}</Typography>
                    </Box>
                    <Typography variant="body2" sx={{ mb: 0.75 }}>{plot.title}</Typography>
                    <Chip size="small" color={TONE[plotStatus(plot).tone]} variant={plotStatus(plot).tone === 'idle' ? 'outlined' : 'filled'} label={pending[plot.id] ? 'Writing to tracker…' : plotStatus(plot).text} />
                  </Paper>
                ))}
                {!view.plots(state).length && <Typography variant="body2" color="text.secondary" sx={{ fontStyle: 'italic' }}>Nothing planted in this bed.</Typography>}
              </Stack>
            </Box>
          ))}
        </Box>
      )}
      {doors.dialogs}
    </Frame>
  );
}

function StackedDetail({ item, onClose }: { item: Item; onClose: () => void }) {
  const view = useFarmView();
  return (
    <Paper square elevation={8} sx={{ width: 470, flexShrink: 0, overflow: 'auto', p: 2 }}>
      <Stack spacing={2}>
        <ItemHeader item={item} onClose={onClose} closeLabel="Close" />
        <StateButton item={item} />
        {view.itemInbox.length > 0 && <Section title="Needs you"><InboxList entries={view.itemInbox} /></Section>}
        <Section title="Farmhands at work"><RunBar item={item} /></Section>
        <Section title="Live log"><Transcript item={item} height={220} /></Section>
        <Section title="Description"><Description item={item} /></Section>
        <Section title="Threads"><Threads item={item} /></Section>
        <Findings item={item} />
      </Stack>
    </Paper>
  );
}

export function OpenField() {
  const view = useFarmView();
  const { pending, params } = useFarm();
  const doors = useDoors();
  return (
    <Frame bar={<InboxPopover label="📬 Mailbox" />}>
      <Box data-shot="farm" sx={{ flex: 1, minWidth: 0, overflow: 'auto', p: 2, pb: 12, display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(170px, 1fr))', gridAutoRows: 170, gap: 2, alignContent: 'start' }}>
        {view.allPlots.map((plot) => (
          <Box key={plot.id} data-shot="plot" onClick={() => view.open(plot.id)} sx={{ position: 'relative', cursor: 'pointer', borderRadius: 3, border: '5px solid #8a6a3f', p: 1, opacity: pending[plot.id] ? 0.5 : 1, outline: params.item === plot.id ? '4px solid #fff' : 'none', backgroundImage: 'repeating-linear-gradient(0deg, #7a5433 0 18px, #694628 18px 22px)', display: 'flex', flexDirection: 'column', alignItems: 'center', justifyContent: 'space-between' }}>
            <Chip size="small" label={view.stateOf(plot)} sx={{ alignSelf: 'flex-start', bgcolor: '#e9c98a', fontWeight: 700 }} />
            <Typography data-shot="crop" sx={{ fontSize: 64 * growth(plot, view.stateOf(plot)).scale, lineHeight: 1 }}>{growth(plot, view.stateOf(plot)).crop}{plot.run && !pending[plot.id] && <span style={{ fontSize: 20 }}>{'🧑‍🌾'.repeat(plot.run.agents.length)}</span>}</Typography>
            <Paper sx={{ width: '100%', px: 0.75, py: 0.5, textAlign: 'center', borderBottom: 4, borderBottomStyle: 'solid', borderBottomColor: plotStatus(plot).tone === 'warn' ? 'warning.main' : plotStatus(plot).tone === 'go' ? 'success.main' : 'transparent' }}>
              <Typography variant="body2" noWrap sx={{ fontWeight: 700 }}>{plot.title}</Typography>
              <Typography variant="caption" color="text.secondary" noWrap sx={{ display: 'block' }}>{plotStatus(plot).tone === 'warn' && '🔔 '}{pending[plot.id] ? 'Writing to tracker…' : plotStatus(plot).text}</Typography>
            </Paper>
          </Box>
        ))}
        <Box data-shot="empty-plot" sx={{ borderRadius: 3, border: '5px dashed #8a6a3f', display: 'grid', placeItems: 'center', color: '#5d4027', textAlign: 'center', p: 1 }}>
          <Typography variant="body2">Bare soil.<br />Plant a seed from the bag.</Typography>
        </Box>
      </Box>
      <Stack direction="row" spacing={1.5} sx={{ position: 'absolute', left: 16, bottom: 70 }}>{doors.button('bag', true)}{doors.button('warehouse', true)}</Stack>
      {view.item && <StackedDetail item={view.item} onClose={() => view.open()} />}
      {doors.dialogs}
    </Frame>
  );
}

export function PixelZones() {
  const view = useFarmView();
  const { pending, params } = useFarm();
  const doors = useDoors();
  const [inboxOpen, setInboxOpen] = useState(true);
  const [tab, setTab] = useState(0);
  const item = view.item;
  return (
    <Frame bar={<Badge badgeContent={view.inbox.length} color="warning"><Button size="small" variant="outlined" onClick={() => setInboxOpen(!inboxOpen)}>Inbox</Button></Badge>}>
      {inboxOpen && (
        <Box sx={{ width: 300, flexShrink: 0, overflow: 'auto', p: 1, borderRight: 1, borderColor: 'divider', bgcolor: 'background.paper' }}>
          <Typography variant="overline" sx={{ color: 'text.primary' }}>Inbox · all projects</Typography>
          <InboxList entries={view.inbox} onOpen={view.open} />
        </Box>
      )}
      <Box data-shot="farm" sx={{ flex: 1, minWidth: 0, overflow: 'auto', p: 2, pb: 12, display: 'grid', gridTemplateColumns: 'repeat(2, minmax(0, 1fr))', gridAutoRows: 'min-content', gap: 2 }}>
        {FIELD.map((state) => (
          <Box key={state} data-shot="bed" sx={{ border: '6px dashed #7a4a22', bgcolor: 'action.hover', p: 1, minHeight: 200 }}>
            <Typography variant="overline" sx={{ display: 'inline-block', bgcolor: '#7a4a22', border: '3px solid #2b1d0e', px: 1, mb: 1 }}>{state} · {view.plots(state).length}</Typography>
            <Stack direction="row" sx={{ flexWrap: 'wrap', gap: 1.25 }}>
              {view.plots(state).map((plot) => (
                <Paper key={plot.id} data-shot="plot" onClick={() => view.open(plot.id)} sx={{ width: 150, p: 0.75, cursor: 'pointer', textAlign: 'center', opacity: pending[plot.id] ? 0.5 : 1, outline: params.item === plot.id ? '4px solid #2f6fa8' : 'none' }}>
                  <Typography data-shot="crop" sx={{ fontSize: 44 * growth(plot, state).scale, lineHeight: 1.1 }}>{growth(plot, state).crop}</Typography>
                  <Typography variant="body2" sx={{ lineHeight: 1.1, mb: 0.5 }}>{plot.title}</Typography>
                  <Chip size="small" color={TONE[plotStatus(plot).tone]} label={pending[plot.id] ? 'Saving…' : plotStatus(plot).text} sx={{ maxWidth: '100%' }} />
                </Paper>
              ))}
            </Stack>
          </Box>
        ))}
      </Box>
      <Stack direction="row" spacing={1.5} sx={{ position: 'absolute', left: inboxOpen ? 316 : 16, bottom: 70 }}>{doors.button('bag', true)}{doors.button('warehouse', true)}</Stack>
      {item && (
        <Box sx={{ width: 520, flexShrink: 0, overflow: 'auto', p: 2, borderLeft: 1, borderColor: 'divider', bgcolor: 'background.paper' }}>
          <Stack spacing={1.5}>
            <ItemHeader item={item} onClose={() => view.open()} closeLabel="Close" />
            <StateButton item={item} />
            <Tabs value={tab} onChange={(_, v) => setTab(v)}>
              <Tab label="Overview" /><Tab label="Run log" /><Tab label={`Inbox (${view.itemInbox.length})`} /><Tab label={`Threads (${item.threads?.length ?? 0})`} />
            </Tabs>
            {tab === 0 && <><Description item={item} /><Section title="Run"><RunBar item={item} /></Section><Findings item={item} /></>}
            {tab === 1 && <><RunBar item={item} /><Transcript item={item} height="calc(100vh - 430px)" /></>}
            {tab === 2 && <InboxList entries={view.itemInbox} />}
            {tab === 3 && <Threads item={item} />}
          </Stack>
        </Box>
      )}
      {doors.dialogs}
    </Frame>
  );
}
