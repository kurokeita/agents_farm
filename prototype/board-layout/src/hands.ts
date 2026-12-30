// THROWAWAY PROTOTYPE. Pose sheet for the farmhand character ticket: every pose of every candidate, enlarged, plus the scene size.
import { CRITTERS, EXTRAS, HATS, sprite, type Pose } from './scene';

const POSES: [string, (t: number) => Pose][] = [
  ['resting', () => ({ sleep: true })],
  ['walking', (t) => ({ legs: (Math.floor(t * 8) % 2) + 1 })],
  ['working', (t) => ({ arms: Math.sin(t * 5) > 0 ? 1 : 0, blink: t % 4 < 0.15 })],
  ['waiting on you', () => ({ wait: true })],
];
const sheet = document.getElementById('sheet')!;
const frames: (() => void)[] = [];
let now = 0;

function figure(row: HTMLElement, label: string, scale: number, kind: string, seed: number, pose: (t: number) => Pose, look = {}) {
  const fig = row.appendChild(document.createElement('figure'));
  const c = fig.appendChild(Object.assign(document.createElement('canvas'), { width: 16, height: 18 }));
  c.style.width = `${16 * scale}px`;
  fig.appendChild(document.createElement('figcaption')).textContent = label;
  const g = c.getContext('2d')!;
  frames.push(() => { g.clearRect(0, 0, 16, 18); g.drawImage(sprite(seed, pose(now), kind, look), 0, 0); });
}

for (const [title, names, key] of [['Hats', HATS, 'hat'], ['Extras', EXTRAS, 'extra']] as const) {
  sheet.appendChild(document.createElement('h2')).textContent = `${title} (our own, colors vary per agent)`;
  const row = sheet.appendChild(Object.assign(document.createElement('div'), { className: 'row' }));
  names.forEach((n, i) => figure(row, n.name, 6, 'duck', i + 2, POSES[2][1], key === 'hat' ? { hat: i, extra: 0 } : { hat: 0, extra: i }));
}

for (const [kind, name] of [...Object.entries(CRITTERS).map(([k, c]) => [k, c.name]), ['clawd', 'Ported body (cannot ship)']]) {
  const h = sheet.appendChild(document.createElement('h2'));
  h.innerHTML = `${name} <a href="/?variant=N&hand=${kind}">see it in the farm</a>`;
  const big = sheet.appendChild(Object.assign(document.createElement('div'), { className: 'row' }));
  for (const [label, pose] of POSES) figure(big, label, 8, kind, 1, pose);
  for (let seed = 0; seed < 8; seed++) figure(big, seed ? '' : 'scene size', 3, kind, seed, POSES[2][1]);
}
(function tick(ms = 0) { now = ms / 1000; frames.forEach((f) => f()); requestAnimationFrame(tick); })();
