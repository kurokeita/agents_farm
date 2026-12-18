// THROWAWAY PROTOTYPE for the ticket "Hats that tell farmhands apart". One contact sheet instead of UI variants: the question is which hats and extras read alike at scene size, not how a page is laid out.
import { CRITTERS, EXTRAS, HATS, S, sprite } from './scene';

const KINDS = Object.keys(CRITTERS);
const sheet = document.getElementById('sheet')!;
const colorSel = document.getElementById('color') as HTMLSelectElement;
const groundSel = document.getElementById('ground') as HTMLSelectElement;
const dropped = new Set<number>();

function el<K extends keyof HTMLElementTagNameMap>(parent: HTMLElement, tag: K, props: Partial<HTMLElementTagNameMap[K]> = {}) {
  return parent.appendChild(Object.assign(document.createElement(tag), props));
}
function show(parent: HTMLElement, kind: string, look: { hat?: number; extra?: number; color?: number; trim?: number }, scale = S) {
  const c = el(parent, 'canvas', { width: 16, height: 18 });
  c.style.width = `${16 * scale}px`;
  c.getContext('2d')!.drawImage(sprite(1, {}, kind, look), 0, 0);
}

// Distance between two hats: the art pixels of the whole 16 x 18 sprite that visibly differ, taken at the pair of hat colors that makes the two look most alike. A hat with a fixed color has one color; any other hat can take all eight.
const pixels = HATS.map((h, hat) => Array.from({ length: h.base ? 1 : 8 }, (_, color) => sprite(1, {}, 'duck', { hat, extra: 0, color, trim: 6 }).getContext('2d')!.getImageData(0, 0, 16, 18).data));
function differing(p: Uint8ClampedArray, q: Uint8ClampedArray) {
  let n = 0;
  for (let i = 0; i < p.length; i += 4) if ((p[i + 3] > 0) !== (q[i + 3] > 0) || (p[i + 3] > 0 && Math.hypot(p[i] - q[i], p[i + 1] - q[i + 1], p[i + 2] - q[i + 2]) > 60)) n++;
  return n;
}
const far = HATS.map((_, a) => HATS.map((_, b) => (a < b ? Math.min(...pixels[a].flatMap((p) => pixels[b].map((q) => differing(p, q)))) : 0)));
const distance = (a: number, b: number) => far[Math.min(a, b)][Math.max(a, b)];
for (const name of new URLSearchParams(location.search).get('drop')?.split(',') ?? []) dropped.add(HATS.findIndex((h) => h.name === name));

function render() {
  const color = +colorSel.value, kept = HATS.map((_, i) => i).filter((i) => !dropped.has(i));
  document.body.className = groundSel.value;
  document.getElementById('count')!.textContent = `${kept.length} of ${HATS.length} hats kept`;
  sheet.replaceChildren();

  const pairs = kept.flatMap((a, n) => kept.slice(n + 1).map((b) => ({ a, b, px: distance(a, b) }))).sort((x, y) => x.px - y.px);
  const nearest = (i: number) => pairs.find((p) => p.a === i || p.b === i);

  el(sheet, 'h2', { textContent: 'Closest pairs among the kept hats' });
  el(sheet, 'p', { textContent: 'The number is how many art pixels visibly differ between the two farmhands, at the pair of hat colors that makes them look most alike. Small numbers mean the two read alike. Each pair is shown at scene size, then twice that size, in the shared color picked above.' });
  const pairRow = el(sheet, 'div', { className: 'row' });
  for (const p of pairs.slice(0, 40)) {
    const fig = el(pairRow, 'figure', { className: 'pair' });
    for (const scale of [S, S * 2]) for (const hat of [p.a, p.b]) show(fig, 'duck', { hat, extra: 0, color, trim: 6 }, scale);
    el(fig, 'figcaption', { innerHTML: `${HATS[p.a].name} / ${HATS[p.b].name}<small>${p.px} pixels differ</small>` });
  }

  el(sheet, 'h2', { textContent: `All ${HATS.length} hats at scene size, on the four looks` });
  const hatRow = el(sheet, 'div', { className: 'row' });
  HATS.forEach((h, hat) => {
    const fig = el(hatRow, 'figure', { className: dropped.has(hat) ? 'dropped' : '' });
    for (const kind of KINDS) show(fig, kind, { hat, extra: 0, color, trim: 6 });
    const n = nearest(hat), other = n && HATS[n.a === hat ? n.b : n.a].name;
    el(fig, 'figcaption', { innerHTML: `${h.name}${h.base ? ' (fixed color)' : ''}<small>${n ? `nearest: ${other}, ${n.px} px` : ''}</small>` });
    fig.onclick = () => { dropped.has(hat) ? dropped.delete(hat) : dropped.add(hat); render(); };
  });

  el(sheet, 'h2', { textContent: 'Extras at scene size, in the eight trim colors' });
  const extraRow = el(sheet, 'div', { className: 'row' });
  for (const kind of KINDS) EXTRAS.forEach((x, extra) => {
    const fig = el(extraRow, 'figure', { className: 'extra' });
    fig.style.width = `${16 * S * 8 + 10}px`;
    for (let trim = 0; trim < 8; trim++) show(fig, kind, { hat: 0, extra, trim });
    el(fig, 'figcaption', { textContent: `${CRITTERS[kind].name}: ${x.name}` });
  });

  el(sheet, 'h2', { textContent: 'The lists as they stand' });
  el(sheet, 'textarea', { readOnly: true, value: `Kept (${kept.length}): ${kept.map((i) => HATS[i].name).join(', ')}\n\nDropped (${dropped.size}): ${[...dropped].map((i) => HATS[i].name).join(', ')}` });
}

['red', 'orange', 'green', 'blue', 'purple', 'pink', 'navy', 'olive'].forEach((name, i) => el(colorSel, 'option', { value: String(i), textContent: name }));
colorSel.onchange = groundSel.onchange = render;
render();
