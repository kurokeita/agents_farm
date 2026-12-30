import { useEffect } from 'react';
import { createRoot } from 'react-dom/client';
import { Checkbox, CssBaseline, FormControlLabel, IconButton, Paper, ThemeProvider, Typography, createTheme } from '@mui/material';
import { FieldPlots, almanacTheme, fieldTheme, pixelTheme } from './farm';
import { CombinedFarm, CombinedFarmJFont, SceneFarm,PixelFarmHandmade, PixelHandmade } from './handmade';
import { AlmanacFarm, OpenField, PixelZones } from './farmfirst';
import { FarmProvider, useFarm } from './store';
import { Overlays } from './pieces';
import { VariantA, VariantB, VariantC } from './variants';
import { WidgetControls } from './widgets';

const plain = createTheme();
const VARIANTS = [
  { key: 'A', name: 'Board with detail drawer', Component: VariantA, theme: plain },
  { key: 'B', name: 'Board, then full run page', Component: VariantB, theme: plain },
  { key: 'C', name: 'Inbox-first three panes', Component: VariantC, theme: plain },
  { key: 'D', name: 'Cozy almanac, themed MUI', Component: VariantB, theme: almanacTheme },
  { key: 'E', name: 'Field plots, themed MUI', Component: FieldPlots, theme: fieldTheme },
  { key: 'F', name: 'Pixel farm, themed MUI', Component: VariantA, theme: pixelTheme },
  { key: 'G', name: 'Pixel farm, hand-styled, no MUI', Component: PixelHandmade, theme: null },
  { key: 'H', name: 'Farm-first: almanac garden beds', Component: AlmanacFarm, theme: almanacTheme },
  { key: 'I', name: 'Farm-first: open field', Component: OpenField, theme: fieldTheme },
  { key: 'J', name: 'Farm-first: pixel pens, themed MUI', Component: PixelZones, theme: pixelTheme },
  { key: 'K', name: 'Farm-first: pixel pens, hand-styled', Component: PixelFarmHandmade, theme: null },
  { key: 'L', name: 'Your combination, K font', Component: CombinedFarm, theme: null },
  { key: 'M', name: 'Your combination, J font', Component: CombinedFarmJFont, theme: null },
  { key: 'N', name: 'Farm scene', Component: SceneFarm, theme: null },
  { key: 'O', name: 'Simple controls: native or widget', Component: WidgetControls, theme: null },
];

function Switcher({ index }: { index: number }) {
  const { setParam, flags, setFlags } = useFarm();
  const go = (step: number) => setParam('variant', VARIANTS[(index + step + VARIANTS.length) % VARIANTS.length].key);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.target as HTMLElement).closest('input, textarea, [contenteditable]')) return;
      if (e.key === 'ArrowLeft') go(-1);
      if (e.key === 'ArrowRight') go(1);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });
  const toggle = (flag: string, label: string) => (
    <FormControlLabel label={<Typography variant="caption">{label}</Typography>} control={<Checkbox size="small" sx={{ color: 'inherit', py: 0 }} checked={flags[flag]} onChange={(e) => setFlags({ ...flags, [flag]: e.target.checked })} />} />
  );
  return (
    <Paper elevation={12} sx={{ position: 'fixed', bottom: 12, left: '50%', transform: 'translateX(-50%)', zIndex: 2000, bgcolor: '#111', color: '#fff', borderRadius: 99, px: 2, py: 0.5, display: 'flex', alignItems: 'center', gap: 1, whiteSpace: 'nowrap' }}>
      <IconButton size="small" sx={{ color: '#fff' }} onClick={() => go(-1)}>←</IconButton>
      <Typography variant="body2"><b>{VARIANTS[index].key}</b> ({VARIANTS[index].name})</Typography>
      <IconButton size="small" sx={{ color: '#fff' }} onClick={() => go(1)}>→</IconButton>
      <Typography variant="caption" sx={{ opacity: 0.6 }}>simulate:</Typography>
      {toggle('fail', 'next write fails')}
      {toggle('reconnecting', 'reconnecting')}
      {toggle('stale', 'stale poll')}
      {toggle('empty', 'before first poll')}
    </Paper>
  );
}

function App() {
  const { params } = useFarm();
  const found = VARIANTS.findIndex((v) => v.key === params.variant);
  const index = found < 0 ? VARIANTS.findIndex((v) => v.key === 'N') : found;
  const { Component, theme } = VARIANTS[index];
  return (
    <>
      {theme ? <ThemeProvider theme={theme}><CssBaseline /><Component /><Overlays /></ThemeProvider> : <Component />}
      {import.meta.env.DEV && <ThemeProvider theme={plain}><Switcher index={index} /></ThemeProvider>}
    </>
  );
}

createRoot(document.getElementById('root')!).render(<FarmProvider><App /></FarmProvider>);
