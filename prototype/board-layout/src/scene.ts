// THROWAWAY PROTOTYPE. Pixel farm drawn on a canvas at one world pixel per canvas pixel, shown at S times that size.
// The technique (procedural pixel art, no image files) follows github.com/matank001/clodfarm (MIT); the drawing is ours.
import { MORE_HATS } from './hats';
export const S = 3;
export const W = 540;
export const COLS = 4;
export const BARN = { x: 46, y: 34, w: 68, h: 58 };
export const YARD = { x: 20, y: 130, w: 122, h: 46 };
export const SHED = { x: 56, y: 262, w: 48, h: 36 };
export const FIELD = { x: 160, y: 26 };
const POND = { cx: 80, cy: 220, rx: 36, ry: 15 };

export const slot = (i: number) => ({ x: FIELD.x + 22 + (i % COLS) * 88, y: FIELD.y + 22 + Math.floor(i / COLS) * 68, w: 56, h: 30 });
export const worldH = (slots: number) => Math.max(340, slot(Math.max(0, slots - 1)).y + 30 + 62, SHED.y + SHED.h + 44);
export function fitRestBed(hands: number) {
  const grow = Math.max(0, Math.ceil(hands / 6) * 20 + 12 - 46);
  YARD.h = 46 + grow; POND.cy = 220 + grow; SHED.y = 262 + grow;
}

export type PlotView = { slot: number; stage: number; of: number; hands: number; warn: boolean; faded: boolean; open: boolean; leaving?: boolean; visit?: boolean; planting?: { fresh: boolean } } | { slot: number; bare: true };
export type World = { farm: string; plots: PlotView[]; resting: number; stale: boolean; cleared: (slot: number) => void; planted: (slot: number) => void };

type G = CanvasRenderingContext2D;
const rect = (g: G, x: number, y: number, w: number, h: number, c: string) => { g.fillStyle = c; g.fillRect(Math.round(x), Math.round(y), Math.round(w), Math.round(h)); };
const oval = (g: G, cx: number, cy: number, rx: number, ry: number, c: string) => {
  for (let y = -ry; y <= ry; y++) { const half = Math.round(rx * Math.sqrt(Math.max(0, 1 - (y * y) / (ry * ry)))); rect(g, cx - half, cy + y, half * 2, 1, c); }
};
function rng(seed: number) {
  return () => { seed = (seed + 0x6d2b79f5) | 0; let t = Math.imul(seed ^ (seed >>> 15), 1 | seed); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
}

function grass(g: G, h: number) {
  const r = rng(7);
  rect(g, 0, 0, W, h, '#5d8c38');
  for (let i = 0; i < W * h / 14; i++) rect(g, r() * W, r() * h, 1 + (i % 3 === 0 ? 1 : 0), 1, ['#527d31', '#6a9a41', '#74a849', '#4b732d'][i % 4]);
  for (let i = 0; i < 110; i++) { const x = r() * W, y = r() * h; rect(g, x, y, 1, 2, '#3f7a2a'); rect(g, x, y - 1, 1, 1, ['#f4f1e8', '#f5c542', '#f59cc0', '#b9d9ff'][i % 4]); }
}

function tree(g: G, x: number, y: number, r: number) {
  oval(g, x + 2, y + r, r + 1, 3, 'rgba(20,32,10,.35)');
  rect(g, x - 2, y + r - 6, 4, 7, '#4a3222');
  for (const [dx, dy, k] of [[0, 0, 1], [-0.5, 0.1, 0.65], [0.5, 0.1, 0.65], [0, -0.5, 0.65]]) oval(g, x + dx * r, y + dy * r, r * k + 1, r * k + 1, '#1f4d1d');
  for (const [dx, dy, k] of [[0, 0, 1], [-0.5, 0.1, 0.65], [0.5, 0.1, 0.65], [0, -0.5, 0.65]]) oval(g, x + dx * r, y + dy * r, r * k, r * k, '#2f6b27');
  for (const [dx, dy, k] of [[-0.15, -0.2, 0.7], [-0.55, 0, 0.4], [0.4, -0.1, 0.4]]) oval(g, x + dx * r, y + dy * r, r * k, r * k, '#3f8a31');
  oval(g, x - r * 0.3, y - r * 0.45, r * 0.3, r * 0.25, '#5aa63f');
}

function forest(g: G, h: number) {
  const r = rng(11);
  const spots: [number, number, number][] = [];
  for (let x = 4; x < W; x += 15) { spots.push([x + r() * 6, 6 + r() * 5, 9 + r() * 3], [x + r() * 6, h - 8 - r() * 5, 9 + r() * 3]); }
  for (let y = 22; y < h - 16; y += 16) { spots.push([5 + r() * 5, y + r() * 5, 9 + r() * 3], [W - 6 - r() * 5, y + r() * 5, 9 + r() * 3]); }
  spots.sort((a, b) => a[1] - b[1]).forEach(([x, y, rad]) => tree(g, Math.round(x), Math.round(y), Math.round(rad)));
}

function path(g: G, x: number, y: number, w: number, h: number) {
  const r = rng(x * 31 + y);
  rect(g, x - 1, y - 1, w + 2, h + 2, '#7f6a3d'); rect(g, x, y, w, h, '#b69866');
  for (let i = 0; i < (w * h) / 9; i++) rect(g, x + r() * (w - 2), y + r() * (h - 1), 2, 1, i % 2 ? '#cdb07c' : '#9a7f50');
}

function barn(g: G) {
  const { x, y, w, h } = BARN, roof = 20, wy = y + roof;
  oval(g, x + w / 2 + 3, y + h + 1, w / 2 + 6, 4, 'rgba(20,32,10,.35)');
  rect(g, x, wy, w, h - roof, '#3a1410');
  for (let px = x + 1, i = 0; px < x + w - 1; px += 4, i++) rect(g, px, wy, 4, h - roof - 1, i % 2 ? '#a8432f' : '#b74c34');
  rect(g, x + 1, wy, 2, h - roof - 1, '#efe4cf'); rect(g, x + w - 3, wy, 2, h - roof - 1, '#d6c8ad');
  for (let i = 0; i < roof; i++) { const inset = Math.round((roof - i) * 0.9); rect(g, x - 3 + inset, y + i, w + 6 - inset * 2, 1, i % 3 === 2 ? '#3d1b15' : '#6a3024'); }
  rect(g, x - 3, wy - 1, w + 6, 1, '#f3ead8');
  rect(g, x + w / 2 - 6, y + 7, 12, 9, '#f3ead8'); rect(g, x + w / 2 - 5, y + 8, 10, 7, '#2d1a10'); rect(g, x + w / 2 - 5, y + 12, 10, 3, '#e0b64e');
  const dw = 24, dh = h - roof - 6, dx = x + w / 2 - dw / 2, dy = wy + 5;
  rect(g, dx - 1, dy - 1, dw + 2, dh + 1, '#f3ead8'); rect(g, dx, dy, dw, dh, '#7a2c1f');
  for (let i = 0; i < dh; i++) { const t = Math.round((i / dh) * (dw - 1)); rect(g, dx + t, dy + i, 1, 1, '#f3ead8'); rect(g, dx + dw - 1 - t, dy + i, 1, 1, '#f3ead8'); }
  for (const hx of [x - 12, x + w + 3]) { rect(g, hx, y + h - 9, 10, 9, '#7a5a1a'); rect(g, hx + 1, y + h - 8, 8, 7, '#e0b64e'); rect(g, hx + 1, y + h - 8, 8, 2, '#f0cf7a'); rect(g, hx + 4, y + h - 8, 1, 7, '#a8782a'); }
}

function fence(g: G, x: number, y: number, w: number, h: number, gateY?: number) {
  const post = (px: number, py: number) => { rect(g, px - 1, py - 6, 3, 8, '#3a2616'); rect(g, px, py - 5, 1, 6, '#a37446'); };
  const rail = (xa: number, xb: number, py: number) => { rect(g, xa, py - 4, xb - xa, 1, '#8a6038'); rect(g, xa, py - 2, xb - xa, 1, '#6f4c2c'); };
  rail(x, x + w, y); rail(x, x + w, y + h);
  for (const px of [x, x + w]) { rect(g, px, y, 1, h, '#6f4c2c'); }
  for (let px = x; px <= x + w; px += 12) { post(Math.min(px, x + w), y); post(Math.min(px, x + w), y + h); }
  for (let py = y + 12; py < y + h; py += 12) { if (gateY === undefined || Math.abs(py - gateY) > 9) post(x, py); post(x + w, py); }
}

function yard(g: G) {
  const { x, y, w, h } = YARD, r = rng(3);
  rect(g, x, y, w, h, '#c2a35a');
  for (let i = 0; i < (w * h) / 7; i++) rect(g, x + r() * (w - 3), y + r() * (h - 1), 3, 1, ['#d8bb6c', '#a4843f', '#e6cc84', '#b99a55'][i % 4]);
  fence(g, x - 2, y, w + 4, h);
}

function pond(g: G) {
  const { cx, cy, rx, ry } = POND;
  oval(g, cx, cy + 1, rx + 4, ry + 3, '#8e7a4c'); oval(g, cx, cy + 1, rx + 2, ry + 2, '#3d5a22');
  oval(g, cx, cy, rx, ry, '#2f6fa8'); oval(g, cx, cy + 1, rx - 1, ry - 1, '#3f8fd0'); oval(g, cx - 4, cy - 2, rx - 10, ry - 6, '#5aa9e0');
  for (const [dx, dy] of [[-14, 4], [12, -3], [5, 7]]) { oval(g, cx + dx, cy + dy, 4, 2, '#1f4d1d'); oval(g, cx + dx, cy + dy, 3, 1, '#4f9a3a'); }
}

function shed(g: G) {
  const { x, y, w, h } = SHED;
  oval(g, x + w / 2 + 2, y + h, w / 2 + 3, 3, 'rgba(20,32,10,.35)');
  rect(g, x, y + 10, w, h - 10, '#3a2616');
  for (let px = x + 1, i = 0; px < x + w - 1; px += 4, i++) rect(g, px, y + 10, 4, h - 11, i % 2 ? '#8f5a34' : '#a5683c');
  for (let i = 0; i < 11; i++) rect(g, x - 3 + i, y + i, w + 6 - i * 2, 1, i % 3 === 2 ? '#4a3222' : '#6b4a2b');
  rect(g, x + w / 2 - 6, y + 18, 12, h - 19, '#2d1a10');
  oval(g, x + w / 2, y + h - 6, 4, 5, '#c9a66b'); rect(g, x + w / 2 - 2, y + h - 12, 4, 2, '#8a6a3f');
}

const seen = new Map<number, number>();
const arrived = new Map<string, number>();
const noise = (a: number, b: number, c: number) => { const v = Math.sin(a * 127.1 + b * 311.7 + c * 74.7) * 43758.5453; return v - Math.floor(v); };
let shownFarm = '';
const SPEED = 110, MAX_WALK = 3;
export const CLEAN = 1.2;
const leave = new Map<number, number>();
let returning = 0;
type Pt = [number, number];
const stand = (s: number, i: number): Pt => { const { x, y } = slot(s); return [x - 14 - (i % 2) * 14, y + 2 + Math.floor(i / 2) * 15]; };
const lenOf = (r: Pt[]) => r.slice(1).reduce((n, [x, y], i) => n + Math.abs(x - r[i][0]) + Math.abs(y - r[i][1]), 0);
function along(r: Pt[], far: number): Pt {
  for (let i = 1; i < r.length; i++) {
    const [ax, ay] = r[i - 1], [bx, by] = r[i], len = Math.abs(bx - ax) + Math.abs(by - ay);
    if (len && far <= len) return [ax + ((bx - ax) * far) / len, ay + ((by - ay) * far) / len];
    far -= len;
  }
  return r[r.length - 1];
}
// Walks stay in the lanes: the row lane at LANE_Y, then the column lane beside the plot. One speed, but no walk longer than MAX_WALK seconds (#28).
const GATE = BARN.x + BARN.w / 2 - 3, LANE_Y = BARN.y + BARN.h + 6, BED: Pt = [GATE, YARD.y + 10];
const secs = (r: Pt[]) => Math.min(lenOf(r) / SPEED, MAX_WALK);
const at = (r: Pt[], age: number) => along(r, lenOf(r) * Math.min(1, age / secs(r)));
const fromBed = (to: Pt): Pt[] => [BED, [GATE, LANE_Y], [to[0], LANE_Y], to];
const viaLane = (from: Pt, ...rest: Pt[]): Pt[] => [from, [from[0], LANE_Y], ...rest];
export const walkIn = (p: { visit?: boolean }, s: number) => (p.visit ? secs(fromBed(stand(s, 0))) : 0);

// A farmhand is an id that it keeps from the rest bed to a plot and back, so its look never changes. Ids restart when the farm is switched.
const who = new Map<string, number>(), freeIds: number[] = [], away = new Set<string>();
let nextId = 0;
const trips = new Map<string, { r: Pt[]; t0: number }>();
const homeward: { r: Pt[]; t0: number; id: number }[] = [];
const idOf = (key: string) => { if (!who.has(key)) who.set(key, freeIds.pop() ?? nextId++); return who.get(key)!; };
// A farmhand still walking home is used first and turns around where it is (#28).
function take(key: string, t: number): Pt | undefined {
  const w = homeward.pop();
  who.set(key, w ? w.id : freeIds.pop() ?? nextId++);
  return w && at(w.r, t - w.t0);
}
function goHome(key: string, from: Pt, t: number) {
  const trip = trips.get(key), id = who.get(key);
  if (id === undefined) return;
  if (trip) from = at(trip.r, t - trip.t0);
  who.delete(key); trips.delete(key); arrived.delete(key);
  homeward.push({ r: from[0] === GATE ? [from, BED] : viaLane(from, [GATE, LANE_Y], BED), t0: t, id });
}

const GRAB = 0.7, BUILD = 1, PLANT = 0.8, LANE_X = 148;
const planStart = new Map<number, number>(), planFrom = new Map<number, Pt | undefined>();
const finished = new Set<number>();
type Plan = { step: 'out' | 'grab' | 'back' | 'build' | 'plant'; at: Pt; walking: boolean; prog: number } | null;
// A farmhand leaves the rest bed, grabs the seed at the shed, walks to the plot, builds it first when it is new, then plants.
function planter(s: number, fresh: boolean, age: number, from?: Pt): Plan {
  const door: Pt = [SHED.x + SHED.w + 4, SHED.y + 24], spot = stand(s, 0);
  const out: Pt[] = [...(from ? viaLane(from) : [BED, [GATE, LANE_Y] as Pt]), [LANE_X, LANE_Y], [LANE_X, door[1]], door];
  const back: Pt[] = [door, [LANE_X, door[1]], [LANE_X, LANE_Y], [spot[0], LANE_Y], spot];
  const a = secs(out), b = secs(back);
  if (age < a) return { step: 'out', at: at(out, age), walking: true, prog: 0 };
  age -= a;
  if (age < GRAB) return { step: 'grab', at: door, walking: false, prog: age / GRAB };
  age -= GRAB;
  if (age < b) return { step: 'back', at: at(back, age), walking: true, prog: 0 };
  age -= b;
  if (fresh) { if (age < BUILD) return { step: 'build', at: spot, walking: false, prog: age / BUILD }; age -= BUILD; }
  return age < PLANT ? { step: 'plant', at: spot, walking: false, prog: age / PLANT } : null;
}


// Only clawdGrid and CLAY (the old body, kept for ?hand=clawd) are ported from github.com/matank001/clodfarm, clodfarm/ui/app.js, MIT License. Keep that license notice with them if they ever leave the prototype.
const CLAY: Record<string, string> = { o: '#5a2616', h: '#f2a07a', b: '#d97757', s: '#b45a3c', d: '#86381f', e: '#231815', w: '#ffffff', k: '#f6c9b3' };
export type Pose = { legs?: number; arms?: number; blink?: boolean; sleep?: boolean; wait?: boolean };
export type Pen = { g: string[][]; set: (x: number, y: number, c: string) => void; dots: (c: string, ...xy: number[]) => void; box: (x0: number, y0: number, x1: number, y1: number, c: string) => void; blob: (cx: number, cy: number, rx: number, ry: number, c: string) => void };
function grid(h: number, draw: (p: Pen) => void, edge = true) {
  const g = Array.from({ length: h }, () => Array(16).fill('.'));
  const set = (x: number, y: number, c: string) => { if (x >= 0 && x < 16 && y >= 0 && y < h) g[y][x] = c; };
  draw({
    g, set,
    dots: (c, ...xy) => { for (let i = 0; i < xy.length; i += 2) set(xy[i], xy[i + 1], c); },
    box: (x0, y0, x1, y1, c) => { for (let y = y0; y <= y1; y++) for (let x = x0; x <= x1; x++) set(x, y, c); },
    blob: (cx, cy, rx, ry, c) => { for (let y = 0; y < h; y++) for (let x = 0; x < 16; x++) if (((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2 <= 1) set(x, y, c); },
  });
  const filled = (x: number, y: number) => g[y]?.[x] !== undefined && g[y][x] !== '.' && g[y][x] !== 'o';
  if (edge) for (let y = 0; y < h; y++) for (let x = 0; x < 16; x++) if (g[y][x] === '.' && (filled(x - 1, y) || filled(x + 1, y) || filled(x, y - 1) || filled(x, y + 1))) g[y][x] = 'o';
  return g.map((r) => r.join(''));
}
// Hats and extras of our own, drawn from scratch. In a hat, c is its color (d darker, l lighter) and r its band; in an extra, c is the trim color.
const COLORS = ['#d9534f', '#e8a33d', '#4f9d69', '#3d8fb5', '#7a5fc0', '#d46a9f', '#2f4858', '#c9b458'];
const FIXED = { o: '#1c2233', w: '#f7f3ea', s: '#d8d2c4', y: '#f5c542', g: '#6fbf45', G: '#3f8f35', n: '#6b4a2c', k: '#2b2b33', R: '#d9534f', B: '#3d8fb5', p: '#f2a3b5', e: '#8a8f98' };
export type Hat = { name: string; base?: string; draw: (p: Pen) => void };
export const HATS: Hat[] = [
  { name: 'bare head', draw: () => {} },
  { name: 'straw hat', base: '#e9c46a', draw: (p) => { p.box(5, 2, 10, 3, 'c'); p.box(6, 2, 7, 2, 'l'); p.box(5, 4, 10, 4, 'r'); p.box(2, 5, 13, 5, 'c'); p.box(3, 5, 12, 5, 'd'); p.box(4, 5, 11, 5, 'c'); } },
  { name: 'kerchief', draw: (p) => { p.box(5, 3, 10, 3, 'c'); p.box(4, 4, 11, 5, 'c'); p.box(12, 4, 13, 5, 'd'); p.set(6, 4, 'w'); p.set(9, 4, 'w'); p.set(7, 5, 'w'); p.set(10, 5, 'w'); } },
  { name: 'daisy', base: '#f7f3ea', draw: (p) => { p.box(7, 2, 8, 5, 'c'); p.box(6, 3, 9, 4, 'c'); p.box(7, 3, 8, 4, 'y'); } },
  { name: 'sprout', draw: (p) => { p.box(7, 4, 8, 5, 'G'); p.blob(5, 2.5, 2, 1.2, 'g'); p.blob(10, 2.5, 2, 1.2, 'g'); } },
  { name: 'knit cap', draw: (p) => { p.box(7, 0, 8, 1, 'w'); p.box(5, 2, 10, 2, 'c'); p.box(4, 3, 11, 5, 'c'); p.box(5, 3, 6, 3, 'l'); p.box(4, 5, 11, 5, 'd'); } },
  { name: 'eggshell', base: '#f7f3ea', draw: (p) => { p.box(5, 2, 10, 2, 'c'); p.box(4, 3, 11, 5, 'c'); p.box(11, 3, 11, 5, 's'); for (const x of [4, 5, 8, 9]) p.set(x, 6, 'c'); p.set(11, 6, 's'); } },
  ...MORE_HATS,
];
export const EXTRAS: { name: string; draw: (p: Pen) => void }[] = [
  { name: 'nothing', draw: () => {} },
  { name: 'neckerchief', draw: (p) => { p.box(4, 13, 11, 13, 'c'); p.box(6, 14, 9, 14, 'c'); p.box(7, 15, 8, 15, 'd'); } },
  { name: 'satchel', draw: (p) => { for (let i = 0; i < 7; i++) p.set(4 + i, 12 + Math.floor(i / 2), 'n'); p.box(10, 14, 12, 15, 'c'); p.set(11, 14, 'd'); } },
  { name: 'daisy pin', draw: (p) => { p.box(10, 13, 12, 13, 'c'); p.box(11, 12, 11, 14, 'c'); p.set(11, 13, 'y'); } },
];
function shade(hex: string, amt: number) {
  const n = parseInt(hex.slice(1), 16), f = (v: number) => Math.max(0, Math.min(255, Math.round(v + amt * 255)));
  return '#' + [f(n >> 16), f((n >> 8) & 255), f(n & 255)].map((v) => v.toString(16).padStart(2, '0')).join('');
}
function paint(g: G, rows: string[], pal: Record<string, string>, dy = 0) {
  rows.forEach((row, y) => [...row].forEach((ch, x) => { if (pal[ch]) rect(g, x, y + dy, 1, 1, pal[ch]); }));
}
function clawdGrid({ legs = 0, arms = 0, blink = false, sleep = false }: Pose) {
  const g = Array.from({ length: 12 }, () => Array(16).fill('.'));
  const set = (x: number, y: number, c: string) => { if (x >= 0 && x < 16 && y >= 0 && y < 12) g[y][x] = c; };
  for (let y = 0; y <= 9; y++) for (let x = 2; x <= 13; x++) {
    const edge = x === 2 || x === 13 || y === 0 || y === 9;
    if ((x === 2 || x === 13) && (y === 0 || y === 9)) continue;
    set(x, y, edge ? 'o' : y === 1 || x === 3 ? 'h' : x === 12 || y === 8 ? 's' : 'b');
  }
  const ay = 5 - arms;
  for (const [x0, dir] of [[0, 1], [15, -1]]) for (let y = ay - 1; y <= ay + 2; y++) for (let k = 0; k < 3; k++) {
    const rim = y === ay - 1 || y === ay + 2;
    set(x0 + k * dir, y, k === 2 ? (rim ? 'o' : 'b') : rim || k === 0 ? 'o' : dir === 1 ? 'h' : 's');
  }
  for (const x of [5, 9]) {
    if (blink || sleep) { set(x, 5, 'e'); set(x + 1, 5, 'e'); }
    else { for (let y = 3; y <= 5; y++) { set(x, y, 'e'); set(x + 1, y, 'e'); } set(x, 3, 'w'); }
  }
  if (!sleep) { set(4, 6, 'k'); set(11, 6, 'k'); }
  [[3, 4], [5, 6], [9, 10], [11, 12]].forEach((pair, i) => {
    const lifted = legs !== 0 && (i % 2 === 0) === (legs === 1);
    for (const x of pair) {
      if (sleep) return;
      if (lifted) set(x, 10, 'o');
      else { set(x, 10, 'd'); set(x, 11, 'o'); }
    }
  });
  return g.map((r) => r.join(''));
}
// PROTOTYPE for the farmhand character ticket: four bodies of our own, drawn from scratch on the same 16 x 12 grid so the hats still fit.
// Farmhands are a mix of all four: each keeps one, picked at random from its seed. ?hand=mole|duck|turnip|bee forces one and ?hand=clawd the ported body. Pose sheet: /hands.html
type Kit = { g: string[][]; set: (x: number, y: number, c: string) => void; blob: (cx: number, cy: number, rx: number, ry: number, c: string) => void; body: () => void; eyes: (y: number, tall: number, wide?: number) => void; sides: (y: number, h: number, c: string) => void; feet: (c: string) => void };
type Critter = { name: string; pal: Record<string, string>; draw: (k: Kit) => void };
const INK = { e: '#231815', w: '#ffffff' };
export const CRITTERS: Record<string, Critter> = {
  mole: {
    name: 'Mole', pal: { ...INK, o: '#2e1d14', b: '#8a6248', s: '#6b4a36', l: '#c9a58a', n: '#f29aa8' , c: '#f3e6d0' },
    draw: (k) => { k.body(); k.blob(7.5, 8, 2.6, 1.6, 'l'); for (const x of [6, 7, 8, 9]) k.set(x, 5, 'l'); k.set(7, 4, 'n'); k.set(8, 4, 'n'); k.eyes(2, 2, 1); k.sides(5, 3, 'c'); k.feet('n'); },
  },
  duck: {
    name: 'Duckling', pal: { ...INK, o: '#6b4a07', b: '#f7d54a', s: '#e0b23a', n: '#f08a2c', k: '#f7a8a0' },
    draw: (k) => { k.body(); k.eyes(3, 2); for (const x of [6, 7, 8, 9]) k.set(x, 5, 'n'); k.set(7, 6, 'n'); k.set(8, 6, 'n'); k.set(3, 6, 'k'); k.set(12, 6, 'k'); k.sides(5, 3, 's'); k.feet('n'); },
  },
  turnip: {
    name: 'Turnip', pal: { ...INK, o: '#4a2a4f', b: '#f6efe2', s: '#ddd2c0', p: '#b46bb0', q: '#93508f', n: '#5fae45', k: '#f2a3b5' },
    draw: (k) => { k.body(); k.g.forEach((row, y) => row.forEach((c, x) => { if (y <= 3 && c !== '.') row[x] = c === 's' ? 'q' : 'p'; })); k.eyes(5, 2); k.set(4, 7, 'k'); k.set(11, 7, 'k'); k.set(7, 7, 'e'); k.set(8, 7, 'e'); k.sides(5, 2, 'n'); k.feet('s'); },
  },
  bee: {
    name: 'Bee', pal: { ...INK, o: '#3a2a10', b: '#f9cf3f', s: '#e2ad2a', d: '#4a3420', n: '#d8efff', k: '#f59a8c' },
    draw: (k) => { k.body(); for (const y of [6, 8]) k.g[y].forEach((c, x) => { if (c !== '.') k.g[y][x] = 'd'; }); k.eyes(2, 2); k.set(3, 4, 'k'); k.set(12, 4, 'k'); k.sides(3, 3, 'n'); k.feet('d'); },
  },
};
function critterGrid(c: Critter, { legs = 0, arms = 0, blink = false, sleep = false, wait = false }: Pose) {
  const g = Array.from({ length: 12 }, () => Array(16).fill('.'));
  const set = (x: number, y: number, ch: string) => { if (x >= 0 && x < 16 && y >= 0 && y < 12) g[y][x] = ch; };
  const blob = (cx: number, cy: number, rx: number, ry: number, ch: string) => { for (let y = 0; y < 12; y++) for (let x = 0; x < 16; x++) if (((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2 <= 1) set(x, y, ch); };
  c.draw({
    g, set, blob,
    body: () => { blob(7.5, 5, 5.4, 4.4, 's'); blob(7, 4.6, 4.9, 4, 'b'); },
    eyes: (y, tall, wide = 2) => { for (const x0 of wide === 2 ? [4, 10] : [5, 10]) for (let x = x0; x < x0 + wide; x++) { if (blink || sleep) set(x, y + tall - 1, 'e'); else { for (let i = 0; i < tall; i++) set(x, y + i, 'e'); if (tall > 1 && x === x0) set(x, y, 'w'); } } },
    sides: (y, h, ch) => { for (const [x0, lift] of [[1, wait ? 0 : arms], [13, wait ? 3 : arms]]) for (let i = 0; i < h; i++) { set(x0, y - lift + i, ch); set(x0 + 1, y - lift + i, ch); } },
    feet: (ch) => { if (!sleep) [[5, 6], [9, 10]].forEach((pair, i) => { if (legs !== i + 1) for (const x of pair) set(x, 10, ch); }); },
  });
  const filled = (x: number, y: number) => g[y]?.[x] !== undefined && g[y][x] !== '.' && g[y][x] !== 'o';
  for (let y = 0; y < 12; y++) for (let x = 0; x < 16; x++) if (g[y][x] === '.' && (filled(x - 1, y) || filled(x + 1, y) || filled(x, y - 1) || filled(x, y + 1))) g[y][x] = 'o';
  return g.map((r) => r.join(''));
}
const HAND = new URLSearchParams(location.search).get('hand');
const KINDS = Object.keys(CRITTERS);
const sprites = new Map<string, HTMLCanvasElement>();
export function sprite(seed: number, pose: Pose, kind = HAND ?? KINDS[Math.floor(noise(seed, 6, 5) * KINDS.length)], look: { hat?: number; extra?: number; color?: number; trim?: number } = {}) {
  const pick = (k: number, n: number) => Math.floor(noise(seed, k, 5) * n);
  const hatAt = look.hat ?? pick(1, HATS.length), extraAt = look.extra ?? pick(4, EXTRAS.length);
  const key = `${kind}|${seed}|${hatAt}|${extraAt}|${look.color}|${look.trim}|${pose.legs ?? 0}${pose.arms ?? 0}${+!!pose.blink}${+!!pose.sleep}${+!!pose.wait}`;
  if (sprites.has(key)) return sprites.get(key)!;
  const c = Object.assign(document.createElement('canvas'), { width: 16, height: 18 }), g = c.getContext('2d')!;
  const hat = HATS[hatAt], color = COLORS[look.color ?? pick(2, 8)], trim = COLORS[look.trim ?? pick(3, 8)], hc = hat.base ?? color;
  const tones = (base: string) => ({ ...FIXED, c: base, d: shade(base, -0.18), l: shade(base, 0.2) });
  const own = CRITTERS[kind];
  if (own) paint(g, critterGrid(own, pose), own.pal, 6); else paint(g, clawdGrid(pose), CLAY, 6);
  paint(g, grid(18, EXTRAS[extraAt].draw, false), tones(trim));
  paint(g, grid(8, hat.draw), { ...tones(hc), r: trim }, pose.sleep ? 1 : 0);
  sprites.set(key, c);
  return c;
}

function hand(g: G, x: number, y: number, t: number, seed: number, asleep?: boolean, walking?: boolean) {
  x = Math.round(x); y = Math.round(y);
  rect(g, x - 3, y + 10, 13, 1, 'rgba(20,32,10,.35)');
  const pose = asleep ? { sleep: true } : !t ? { wait: true } : walking ? { legs: (Math.floor(t * 8) % 2) + 1 } : { arms: t && Math.sin(t * 5 + seed) > 0 ? 1 : 0, blink: (t + seed) % 4 < 0.15 };
  g.drawImage(sprite(seed, pose), x - 4, y - (asleep ? 6 : 8));
  const drift = Math.floor((t * 3 + seed) % 4);
  if (asleep) for (const [dx, dy] of [[11, -8 - drift], [14, -12 - drift]]) { rect(g, x + dx, y + dy, 3, 1, '#f4f1e8'); rect(g, x + dx + 1, y + dy + 1, 1, 1, '#f4f1e8'); rect(g, x + dx, y + dy + 2, 3, 1, '#f4f1e8'); }
}

function crop(g: G, x: number, y: number, stage: number, of: number, t: number) {
  const grown = stage / (of - 1), sway = Math.round(Math.sin(t * 1.6 + x * 0.7 + y));
  if (stage >= of - 1) {
    rect(g, x - 2, y - 4, 6, 5, '#5c3a1c'); rect(g, x - 1, y - 3, 4, 3, '#b5803f'); rect(g, x - 1, y - 5, 4, 2, '#e9c34a');
    if (Math.sin(t * 4 + x) > 0.6) rect(g, x + 1, y - 7, 1, 1, '#fff');
    return;
  }
  if (stage >= of - 2) { rect(g, x, y - 4, 1, 4, '#b8962e'); rect(g, x + sway, y - 7, 1, 3, '#b8962e'); rect(g, x - 1 + sway, y - 9, 3, 3, '#f0cf5a'); rect(g, x + sway, y - 10, 1, 1, '#fff2a8'); return; }
  const tall = 1 + Math.round(grown * 7), low = Math.ceil(tall / 2), tx = tall > 2 ? x + sway : x;
  rect(g, x, y - low, 1, low, '#3f8a2e'); rect(g, tx, y - tall, 1, tall - low, '#3f8a2e');
  if (tall > 2) { rect(g, tx - 1, y - tall + 1, 1, 1, '#6fbf45'); rect(g, tx + 1, y - tall + 2, 1, 1, '#6fbf45'); }
  if (tall > 4) { rect(g, x - 2, y - tall + 3, 2, 1, '#57a83a'); rect(g, x + 1, y - tall + 4, 2, 1, '#57a83a'); }
  if (tall > 6) { rect(g, tx - 1, y - tall - 1, 3, 2, '#e0513c'); }
}

function plot(g: G, p: PlotView, t: number, walkers: ((g: G) => void)[], plan: Plan) {
  const { x, y, w, h } = slot(p.slot);
  const live = 'bare' in p ? null : p;
  if (plan) {
    const [px, py] = plan.at, seed = idOf(`${p.slot}:0`), holding = plan.step === 'back' || plan.step === 'plant';
    walkers.push((g: G) => { hand(g, px, py, t, seed, false, plan.walking); if (holding) { const sx = Math.round(px), sy = Math.round(py) - 18; rect(g, sx, sy, 8, 7, '#5c3a1c'); rect(g, sx + 1, sy + 1, 6, 5, '#e9c34a'); rect(g, sx + 2, sy + 2, 2, 1, '#fff2a8'); rect(g, sx + 5, sy + 4, 1, 1, '#b5803f'); } });
    if (live!.planting!.fresh && plan.step !== 'build' && plan.step !== 'plant') return;
  }
  const age = live?.leaving ? t - (leave.get(p.slot) ?? t) - walkIn(live, p.slot) : -1;
  const bare = !live || age >= CLEAN || !!plan;
  const clip = plan?.step === 'build';
  if (clip) { g.save(); g.beginPath(); g.rect(x - 2, y - 2, w + 4, (h + 5) * plan!.prog); g.clip(); }
  g.globalAlpha = live?.faded ? 0.45 + 0.2 * Math.sin(t * 6) : 1;
  rect(g, x - 1, y, w + 2, h + 1, '#2f1d10'); rect(g, x, y - 1, w, h + 3, '#2f1d10');
  rect(g, x, y, w, h + 1, '#4f3420'); rect(g, x, y, w, h, bare ? '#5a3d27' : '#6b4a2c');
  for (let yy = y + 2; yy < y + h - 2; yy += 7) { rect(g, x + 1, yy, w - 2, 2, bare ? '#674830' : '#8a6038'); rect(g, x + 1, yy + 2, w - 2, 2, bare ? '#4a301d' : '#553720'); }
  for (let i = 0; i < 12; i++) rect(g, x + 2 + ((i * 17) % (w - 4)), y + 1 + ((i * 11) % (h - 2)), 1, 1, i % 2 ? '#3f2915' : '#9a7650');
  if (live) {
    if (!bare) {
      for (let row = 0; row < 4; row++) for (let col = 0; col < 6; col++) crop(g, x + 6 + col * 9 + (row % 2) * 2, y + 4 + row * 7, live.stage, live.of, t);
      if (live.open) { g.strokeStyle = '#fff'; g.lineWidth = 1; g.strokeRect(x - 3.5, y - 3.5, w + 7, h + 8); }
    }
    for (let i = 0; i < (plan ? 0 : live.hands); i++) {
      const [hx, hy] = stand(p.slot, i), key = `${p.slot}:${i}`;
      if (live.leaving) {
        if (away.has(key)) continue;
        // A farmhand still on its way in turns back from where it is; the others clean up first, then walk home.
        if (trips.has(key) || age >= CLEAN) { away.add(key); goHome(key, [hx, hy], t); continue; }
        const seed = idOf(key);
        returning++;
        if (age < 0) { const on = at(fromBed([hx, hy]), age + walkIn(live, p.slot)); walkers.push((g: G) => hand(g, on[0], on[1], t, seed, false, true)); }
        else hand(g, hx, hy, t, seed);
        continue;
      }
      const trip = trips.get(key), seed = idOf(key), since = arrived.get(key);
      if (trip && t - trip.t0 < secs(trip.r)) { const on = at(trip.r, t - trip.t0); walkers.push((g: G) => hand(g, on[0], on[1], t, seed, false, true)); continue; }
      if (trips.delete(key)) arrived.set(key, t);
      if (live.warn || t === 0) { hand(g, hx, hy, 0, seed); continue; }
      const spot = (k: number) => (k <= 0 && since !== undefined ? [hx, hy] : [x - 14 + noise(seed, k, 1) * (w + 16), y - 6 + noise(seed, k, 2) * (h - 4)]);
      const beat = (since !== undefined ? t - since : t + seed * 1.7) / 5, k = Math.floor(beat), moved = Math.min(1, (beat - k) / 0.3);
      const [ax, ay] = spot(k - 1), [bx, by] = spot(k);
      hand(g, ax + (bx - ax) * moved, ay + (by - ay) * moved, t, seed, false, moved < 1 && (k > 0 || since === undefined));
    }
    const by = y - 14 - Math.round(Math.abs(Math.sin(t * 3)) * 2);
    if (live.warn) { rect(g, x + w - 6, by, 11, 11, '#2b1d0e'); rect(g, x + w - 5, by + 1, 9, 9, '#ffc266'); rect(g, x + w - 1, by + 3, 1, 4, '#2b1d0e'); rect(g, x + w - 1, by + 8, 1, 1, '#2b1d0e'); rect(g, x + w - 2, by + 11, 2, 2, '#2b1d0e'); }
  }
  if (clip) g.restore();
  g.globalAlpha = 1;
}

const layers = new Map<string, [HTMLCanvasElement, HTMLCanvasElement]>();
function still(count: number, fenced: number): [HTMLCanvasElement, HTMLCanvasElement] {
  const h = worldH(count), rows = Math.ceil(fenced / COLS), slots = `${count}|${fenced}|${YARD.h}`;
  if (layers.has(slots)) return layers.get(slots)!;
  const [ground, trees] = [0, 1].map(() => Object.assign(document.createElement('canvas'), { width: W, height: h }));
  const g = ground.getContext('2d')!;
  grass(g, h);
  const field = { x: FIELD.x, y: FIELD.y, w: Math.min(fenced, COLS) * 88 + 10, h: rows * 68 + 10 };
  const gateY = BARN.y + BARN.h + 10;
  path(g, BARN.x + BARN.w / 2 - 5, BARN.y + BARN.h, 10, YARD.y - BARN.y - BARN.h);
  path(g, BARN.x + BARN.w / 2 - 5, gateY - 4, field.x - BARN.x - BARN.w / 2 + 12, 9);
  path(g, SHED.x + SHED.w, SHED.y + 20, field.x - SHED.x - SHED.w + 6, 8);
  yard(g); pond(g); barn(g); shed(g);
  fence(g, field.x, field.y, field.w, field.h, gateY);
  forest(trees.getContext('2d')!, h);
  layers.set(slots, [ground, trees]);
  return [ground, trees];
}

export function drawWorld(canvas: HTMLCanvasElement, over: HTMLCanvasElement, world: World, t: number) {
  const slots = world.plots.length, h = worldH(slots);
  // Opening or switching to a farm shows its current state at once: record the hands already there, play no walk (#25).
  const opening = world.farm !== shownFarm;
  if (opening) { shownFarm = world.farm; trips.clear(); who.clear(); away.clear(); freeIds.length = 0; nextId = 0; arrived.clear(); seen.clear(); leave.clear(); planStart.clear(); finished.clear(); homeward.length = 0; }
  for (const k of [...seen.keys()]) if (k >= slots) seen.delete(k);
  returning = 0;
  const frames = world.plots.map((raw): { p: PlotView; plan: Plan } => {
    const s = raw.slot, live = 'bare' in raw ? null : raw;
    if (!live || (!live.leaving && !live.planting)) { finished.delete(s); leave.delete(s); planStart.delete(s); return { p: raw, plan: null }; }
    const settled = (): PlotView => live.leaving ? { slot: s, bare: true } : { ...live, planting: undefined };
    const done = () => { for (let i = 0; i < live.hands; i++) away.delete(`${s}:${i}`); finished.add(s); leave.delete(s); planStart.delete(s); (live.leaving ? world.cleared : world.planted)(s); return { p: settled(), plan: null }; };
    if (finished.has(s)) return { p: settled(), plan: null };
    if (t === 0) return done();
    if (live.leaving) {
      if (!leave.has(s)) leave.set(s, t);
      const home = Math.max(0, ...Array.from({ length: live.hands }, (_, i) => secs(fromBed(stand(s, i)))));
      return t - leave.get(s)! >= walkIn(live, s) + CLEAN + home ? done() : { p: raw, plan: null };
    }
    if (!planStart.has(s)) { planStart.set(s, t); planFrom.set(s, take(`${s}:0`, t)); }
    const plan = planter(s, live.planting!.fresh, t - planStart.get(s)!, planFrom.get(s));
    if (plan) return { p: raw, plan };
    arrived.set(`${s}:0`, t); seen.set(s, live.hands);
    return done();
  });
  const unbuilt = frames.filter(({ p, plan }) => plan && !('bare' in p) && p.planting!.fresh && plan.step !== 'build' && plan.step !== 'plant').length;
  const [ground, trees] = still(slots, Math.max(1, slots - unbuilt));
  if (canvas.height !== h) { canvas.width = W; canvas.height = h; }
  const g = canvas.getContext('2d')!;
  g.imageSmoothingEnabled = false;
  g.drawImage(ground, 0, 0);
  const walkers: ((g: G) => void)[] = [];
  frames.forEach(({ p, plan }) => {
    const live = 'bare' in p ? null : p, hands = live ? live.hands : 0, prev = seen.get(p.slot) ?? 0;
    if (!opening && t > 0 && live && !live.leaving && !live.planting) {
      for (let i = prev; i < hands; i++) {
        const key = `${p.slot}:${i}`, to = stand(p.slot, i), from = take(key, t);
        trips.set(key, { r: from ? viaLane(from, [to[0], LANE_Y], to) : fromBed(to), t0: t }); arrived.delete(key);
      }
      for (let i = hands; i < prev; i++) goHome(`${p.slot}:${i}`, stand(p.slot, i), t);
    }
    seen.set(p.slot, hands);
    plot(g, p, t, walkers, plan);
  });
  for (let i = homeward.length - 1; i >= 0; i--) {
    const { r, t0, id } = homeward[i];
    if (t - t0 >= secs(r)) { freeIds.push(id); homeward.splice(i, 1); continue; }
    returning++;
    const on = at(r, t - t0);
    walkers.push((g: G) => hand(g, on[0], on[1], t, id, false, true));
  }
  // Walking farmhands go on a canvas above the plot signs: they are nearer to the viewer than a sign.
  if (over.height !== h) { over.width = W; over.height = h; }
  const top = over.getContext('2d')!;
  top.clearRect(0, 0, W, h);
  walkers.forEach((draw) => draw(top));
  const beds = Math.max(0, world.resting - returning);
  while (freeIds.length < beds) freeIds.push(nextId++);
  for (let i = 0; i < beds; i++) hand(g, YARD.x + 8 + (i % 6) * 18, YARD.y + 10 + Math.floor(i / 6) * 20, t, freeIds[i], true);
  g.drawImage(trees, 0, 0);
  if (world.stale) { g.globalCompositeOperation = 'saturation'; rect(g, 0, 0, W, h, '#808080'); g.globalCompositeOperation = 'source-over'; }
}
