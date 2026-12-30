import { useState } from 'react';
import { Badge, Box, Button, Popover, Stack, Tab, Tabs, Typography } from '@mui/material';
import { Board, Description, Findings, InboxList, ItemHeader, RunBar, Section, StateButton, Threads, TopBar, Transcript, useProject } from './pieces';
import { useFarm } from './store';
import type { Entry, Item } from './data';

function useView() {
  const { items, inbox, params, setParam } = useFarm();
  const item: Item | undefined = items.find((it: Item) => it.id === params.item);
  const open = (id?: string) => setParam('item', id);
  const itemInbox: Entry[] = inbox.filter((e: Entry) => e.item === item?.id);
  return { item, open, inbox: inbox as Entry[], itemInbox };
}

export function VariantA() {
  const { item, open, inbox, itemInbox } = useView();
  const [inboxOpen, setInboxOpen] = useState(true);
  const [tab, setTab] = useState(0);
  return (
    <Box sx={{ height: '100vh', display: 'flex', flexDirection: 'column' }}>
      <TopBar>
        <Badge badgeContent={inbox.length} color="warning"><Button size="small" variant="outlined" onClick={() => setInboxOpen(!inboxOpen)}>Inbox</Button></Badge>
      </TopBar>
      <Box sx={{ flex: 1, minHeight: 0, display: 'flex' }}>
        {inboxOpen && (
          <Box sx={{ width: 300, flexShrink: 0, overflow: 'auto', p: 1, borderRight: 1, borderColor: 'divider', bgcolor: 'background.paper' }}>
            <Typography variant="overline">Inbox · all projects</Typography>
            <InboxList entries={inbox} onOpen={open} />
          </Box>
        )}
        <Board onOpen={open} />
        {item && (
          <Box sx={{ width: 520, flexShrink: 0, overflow: 'auto', p: 2, borderLeft: 1, borderColor: 'divider', boxShadow: 6, bgcolor: 'background.paper' }}>
            <Stack spacing={1.5}>
              <ItemHeader item={item} onClose={() => open()} closeLabel="Close" />
              <StateButton item={item} />
              <Tabs value={tab} onChange={(_, v) => setTab(v)}>
                <Tab label="Overview" />
                <Tab label="Run log" />
                <Tab label={`Inbox (${itemInbox.length})`} />
                <Tab label={`Threads (${item.threads?.length ?? 0})`} />
              </Tabs>
              {tab === 0 && <><Description item={item} /><Section title="Run"><RunBar item={item} /></Section><Findings item={item} /></>}
              {tab === 1 && <><RunBar item={item} /><Transcript item={item} height="calc(100vh - 430px)" /></>}
              {tab === 2 && <InboxList entries={itemInbox} />}
              {tab === 3 && <Threads item={item} />}
            </Stack>
          </Box>
        )}
      </Box>
    </Box>
  );
}

export function VariantB() {
  const { item, open, inbox, itemInbox } = useView();
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  return (
    <Box sx={{ height: '100vh', display: 'flex', flexDirection: 'column' }}>
      <TopBar>
        <Badge badgeContent={inbox.length} color="warning"><Button size="small" variant="outlined" onClick={(e) => setAnchor(e.currentTarget)}>Inbox</Button></Badge>
        <Popover anchorEl={anchor} open={!!anchor} onClose={() => setAnchor(null)} anchorOrigin={{ vertical: 'bottom', horizontal: 'right' }} transformOrigin={{ vertical: 'top', horizontal: 'right' }}>
          <Box sx={{ width: 420, maxHeight: '70vh', overflow: 'auto', p: 1 }}><InboxList entries={inbox} onOpen={(id) => { open(id); setAnchor(null); }} /></Box>
        </Popover>
      </TopBar>
      {!item ? <Board onOpen={open} /> : (
        <Box sx={{ flex: 1, minHeight: 0, overflow: 'auto', p: 2 }}>
          <ItemHeader item={item} onClose={() => open()} closeLabel="← Back to board" />
          <Box sx={{ display: 'grid', gridTemplateColumns: 'minmax(0, 5fr) minmax(0, 6fr)', gap: 3, mt: 2 }}>
            <Stack spacing={2}>
              <StateButton item={item} />
              <Section title="Description"><Description item={item} /></Section>
              <Section title="Threads"><Threads item={item} /></Section>
              <Findings item={item} />
            </Stack>
            <Stack spacing={2}>
              {itemInbox.length > 0 && <Section title={`Waiting on you (${itemInbox.length})`}><InboxList entries={itemInbox} /></Section>}
              <Section title="Run"><RunBar item={item} /></Section>
              <Section title="Live log"><Transcript item={item} height={420} /></Section>
            </Stack>
          </Box>
        </Box>
      )}
    </Box>
  );
}

export function VariantC() {
  const { item, open, inbox, itemInbox } = useView();
  const project = useProject();
  const [allProjects, setAllProjects] = useState(true);
  const shown = inbox.filter((e) => allProjects || e.project === project);
  return (
    <Box sx={{ height: '100vh', display: 'flex', flexDirection: 'column' }}>
      <TopBar />
      <Box sx={{ flex: 1, minHeight: 0, display: 'grid', gridTemplateColumns: item ? '340px minmax(0, 1fr) 460px' : '340px minmax(0, 1fr)' }}>
        <Box sx={{ overflow: 'auto', p: 1, borderRight: 1, borderColor: 'divider', bgcolor: 'action.hover' }}>
          <Stack direction="row" sx={{ alignItems: 'center', justifyContent: 'space-between' }}>
            <Typography variant="h6">Needs you ({shown.length})</Typography>
            <Button size="small" onClick={() => setAllProjects(!allProjects)}>{allProjects ? 'All projects' : 'This project'}</Button>
          </Stack>
          <InboxList entries={shown} onOpen={open} />
        </Box>
        <Box sx={{ display: 'flex', minWidth: 0, minHeight: 0 }}><Board onOpen={open} /></Box>
        {item && (
          <Box sx={{ overflow: 'auto', p: 2, borderLeft: 1, borderColor: 'divider' }}>
            <Stack spacing={2}>
              <ItemHeader item={item} onClose={() => open()} closeLabel="Close" />
              <StateButton item={item} />
              {itemInbox.length > 0 && <Section title="Waiting on you"><InboxList entries={itemInbox} /></Section>}
              <Section title="Run"><RunBar item={item} /></Section>
              <Section title="Live log"><Transcript item={item} height={220} /></Section>
              <Section title="Description"><Description item={item} /></Section>
              <Section title="Threads"><Threads item={item} /></Section>
              <Findings item={item} />
            </Stack>
          </Box>
        )}
      </Box>
    </Box>
  );
}
