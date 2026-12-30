import { useState } from 'react';
import { Badge, Box, Button, LinearProgress, Paper, Popover, Stack, Tooltip, Typography, createTheme } from '@mui/material';
import { DragDropProvider, useDraggable, useDroppable } from '@dnd-kit/react';
import '@fontsource/vt323';
import '@fontsource/press-start-2p';
import { Description, Findings, InboxList, ItemHeader, RunBar, Section, StateButton, Threads, TopBar, Transcript, inProgress, openThreads, useBoard, waitingOnYou } from './pieces';
import { useFarm } from './store';
import { STATES, type Entry, type Item, type State } from './data';

const INK = '#3b2f20';

export const almanacTheme = createTheme({
  palette: {
    background: { default: '#f1e7cf', paper: '#fbf6e9' },
    primary: { main: '#4a6b3a' }, secondary: { main: '#8b5e34' }, success: { main: '#5d8a3a' }, warning: { main: '#c9822b' }, error: { main: '#a23b2a' },
    text: { primary: INK, secondary: '#7a6a55' }, divider: '#cdbb95',
    grey: { 100: '#f1e7cf', 900: INK },
    action: { hover: '#e8dcbc', selected: '#d9c99f' },
  },
  shape: { borderRadius: 3 },
  typography: {
    fontFamily: '"Iowan Old Style", "Palatino Linotype", Georgia, serif',
    h6: { fontStyle: 'italic', fontWeight: 600 },
    overline: { letterSpacing: '0.18em' },
    button: { textTransform: 'none', fontWeight: 600 },
  },
  components: {
    MuiCssBaseline: { styleOverrides: { body: { backgroundImage: 'radial-gradient(#00000009 1px, transparent 1px)', backgroundSize: '5px 5px' } } },
    MuiPaper: { styleOverrides: { outlined: { borderStyle: 'dashed', borderColor: '#b9a37c' } } },
    MuiAppBar: { styleOverrides: { root: { backgroundColor: '#e6d8b4', borderBottom: `3px double ${INK}`, boxShadow: 'none' } } },
    MuiChip: { styleOverrides: { root: { borderRadius: 3, fontStyle: 'italic' } } },
  },
});

const PIXEL_INK = '#2b1d0e';
const hardEdge = { borderRadius: 0, border: `3px solid ${PIXEL_INK}`, boxShadow: `4px 4px 0 ${PIXEL_INK}`, backgroundImage: 'none' };

export const pixelTheme = createTheme({
  palette: {
    background: { default: '#7ec850', paper: '#f8e8b0' },
    primary: { main: '#2f6fa8' }, success: { main: '#3f8f2f' }, warning: { main: '#e0851f' }, error: { main: '#c0392b' },
    text: { primary: PIXEL_INK, secondary: '#5b4326' }, divider: PIXEL_INK,
    grey: { 100: '#b6f08a', 900: '#1b2b12' },
    action: { hover: '#b97a4a', selected: '#8f5a34' },
  },
  shape: { borderRadius: 0 },
  transitions: { create: () => 'none' },
  typography: {
    fontFamily: '"VT323", monospace', fontSize: 18,
    h6: { fontFamily: '"Press Start 2P", monospace', fontSize: 13, lineHeight: 1.6 },
    overline: { fontFamily: '"Press Start 2P", monospace', fontSize: 8, color: '#fff7d6' },
    button: { fontFamily: '"Press Start 2P", monospace', fontSize: 9 },
    caption: { fontSize: 15 },
  },
  components: {
    MuiCssBaseline: { styleOverrides: { body: { backgroundImage: 'repeating-conic-gradient(#74bd49 0% 25%, #7ec850 0% 50%)', backgroundSize: '32px 32px' } } },
    MuiPaper: { styleOverrides: { root: hardEdge } },
    MuiButton: { styleOverrides: { root: { borderRadius: 0, border: `2px solid ${PIXEL_INK}`, boxShadow: `2px 2px 0 ${PIXEL_INK}`, color: PIXEL_INK, backgroundColor: '#f8e8b0' }, sizeSmall: { fontSize: 8, padding: '6px 8px' }, containedPrimary: { backgroundColor: '#8fd45e' } } },
    MuiTab: { styleOverrides: { root: { fontFamily: '"Press Start 2P", monospace', fontSize: 8, color: PIXEL_INK } } },
    MuiChip: { styleOverrides: { root: { borderRadius: 0, border: `2px solid ${PIXEL_INK}`, fontSize: 15 } } },
    MuiAppBar: { styleOverrides: { root: { backgroundColor: '#c98f4e', boxShadow: 'none', borderWidth: '0 0 4px 0' } } },
  },
});

export const fieldTheme = createTheme({
  palette: {
    background: { default: '#a8d672', paper: '#fffdf4' },
    primary: { main: '#3f7d3a' }, success: { main: '#4c9a3f' }, warning: { main: '#e08a1e' },
    text: { primary: '#33261a', secondary: '#6b5a48' },
  },
  shape: { borderRadius: 12 },
  typography: { fontFamily: 'ui-rounded, "Trebuchet MS", "Segoe UI", sans-serif', button: { textTransform: 'none', fontWeight: 700 } },
  components: {
    MuiCssBaseline: { styleOverrides: { body: { backgroundImage: 'linear-gradient(#bfe6f5 0, #bfe6f5 56px, #a8d672 56px)' } } },
    MuiAppBar: { styleOverrides: { root: { backgroundColor: '#fffdf4' } } },
  },
});

const CROP: Record<State, string> = {
  'New': '🌰', 'Ready-for-agent': '🌱', 'Ready-for-human': '🪴', 'Triaging': '🌿', 'Working': '🌾', 'Drafted': '🥕', 'Ready-for-merge': '🧺', 'Done': '🚜',
};

function Crop({ item, onOpen }: { item: Item; onOpen: (id: string) => void }) {
  const { pending, params } = useFarm();
  const isPending = !!pending[item.id];
  const { ref } = useDraggable({ id: item.id, disabled: item.owner !== 'you' || item.state === 'Done' || isPending });
  return (
    <Paper data-shot="card" ref={ref} onClick={() => onOpen(item.id)} elevation={params.item === item.id ? 8 : 2}
      sx={{ width: 132, p: 1, cursor: 'pointer', textAlign: 'center', opacity: isPending ? 0.5 : 1, outline: params.item === item.id ? '3px solid #3f7d3a' : 'none', borderTop: 5, borderTopColor: waitingOnYou(item) ? 'warning.main' : item.run ? 'success.main' : 'transparent' }}>
      <Typography sx={{ fontSize: 30, lineHeight: 1.1 }}>{CROP[pending[item.id] as State ?? item.state]}</Typography>
      <Typography variant="caption" color="text.secondary">{item.kind} {item.id}{item.owner !== 'you' && ` · ${item.owner}`}</Typography>
      <Typography variant="body2" sx={{ lineHeight: 1.2, mb: 0.5 }}>{item.title}</Typography>
      <Typography variant="caption" sx={{ display: 'block' }}>
        {isPending && '⏳ writing… '}
        {item.run && !waitingOnYou(item) && <Tooltip title={`${item.run.stage} · last event ${item.run.last} ago`}><span>{'🧑‍🌾'.repeat(item.run.agents.length)} {item.run.stage}</span></Tooltip>}
        {waitingOnYou(item) && <Tooltip title={item.run!.why}><b>🔔 needs you</b></Tooltip>}
        {inProgress(item) && !item.run && '💤 no agent'}
        {openThreads(item) > 0 && ` 💬 ${openThreads(item)}`}
      </Typography>
    </Paper>
  );
}

function Plot({ state, items, onOpen }: { state: State; items: Item[]; onOpen: (id: string) => void }) {
  const { ref, isDropTarget } = useDroppable({ id: state });
  return (
    <Box data-shot="column" ref={ref} sx={{ borderRadius: 3, p: 1.5, pt: 0, minHeight: 0, overflow: 'auto', border: '6px solid #8a6a3f', outline: isDropTarget ? '4px solid #fff' : 'none', backgroundImage: 'repeating-linear-gradient(0deg, #7a5433 0 18px, #694628 18px 22px)' }}>
      <Box sx={{ display: 'inline-block', bgcolor: '#e9c98a', border: '2px solid #6b4a25', borderRadius: 1, px: 1.5, py: 0.25, my: 1, boxShadow: 2 }}>
        <Typography variant="subtitle2">{CROP[state]} {state} · {items.length}</Typography>
      </Box>
      <Stack direction="row" sx={{ flexWrap: 'wrap', gap: 1 }}>{items.map((item) => <Crop key={item.id} item={item} onOpen={onOpen} />)}</Stack>
    </Box>
  );
}

export function FieldPlots() {
  const { items, inbox, params, setParam, flags } = useFarm();
  const { itemsIn, onDragEnd } = useBoard();
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const item: Item | undefined = items.find((it: Item) => it.id === params.item);
  const open = (id?: string) => setParam('item', id);
  const itemInbox = inbox.filter((e: Entry) => e.item === item?.id);
  return (
    <Box sx={{ height: '100vh', display: 'flex', flexDirection: 'column' }}>
      <TopBar>
        <Badge badgeContent={inbox.length} color="warning"><Button size="small" variant="contained" onClick={(e) => setAnchor(e.currentTarget)}>📬 Mailbox</Button></Badge>
        <Popover anchorEl={anchor} open={!!anchor} onClose={() => setAnchor(null)} anchorOrigin={{ vertical: 'bottom', horizontal: 'right' }} transformOrigin={{ vertical: 'top', horizontal: 'right' }}>
          <Box sx={{ width: 420, maxHeight: '70vh', overflow: 'auto', p: 1 }}><InboxList entries={inbox} onOpen={(id) => { open(id); setAnchor(null); }} /></Box>
        </Popover>
      </TopBar>
      <Box sx={{ flex: 1, minHeight: 0, display: 'flex' }}>
        {flags.empty ? <Box sx={{ flex: 1, p: 4 }}><LinearProgress /><Typography sx={{ mt: 2 }}>The fields are empty until the first poll returns…</Typography></Box> : (
          <DragDropProvider onDragEnd={onDragEnd}>
            <Box sx={{ flex: 1, minWidth: 0, p: 2, pb: 8, display: 'grid', gridTemplateColumns: 'repeat(4, minmax(0, 1fr))', gridTemplateRows: 'repeat(2, minmax(0, 1fr))', gap: 2 }}>
              {STATES.map((state) => <Plot key={state} state={state} items={itemsIn(state)} onOpen={open} />)}
            </Box>
          </DragDropProvider>
        )}
        {item && (
          <Paper square elevation={8} sx={{ width: 470, flexShrink: 0, overflow: 'auto', p: 2 }}>
            <Stack spacing={2}>
              <ItemHeader item={item} onClose={() => open()} closeLabel="Close" />
              <StateButton item={item} />
              {itemInbox.length > 0 && <Section title="Needs you"><InboxList entries={itemInbox} /></Section>}
              <Section title="Farmhands at work"><RunBar item={item} /></Section>
              <Section title="Live log"><Transcript item={item} height={220} /></Section>
              <Section title="Description"><Description item={item} /></Section>
              <Section title="Threads"><Threads item={item} /></Section>
              <Findings item={item} />
            </Stack>
          </Paper>
        )}
      </Box>
    </Box>
  );
}
