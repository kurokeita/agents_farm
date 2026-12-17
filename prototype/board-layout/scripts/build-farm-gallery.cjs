const fs = require('fs');

const [RUNS, OUT, KEYS = 'H,I,J,K', TITLE = 'Farm-first prototypes'] = process.argv.slice(2);
const DESIGNS = [
  { key: 'N', name: 'Farm scene', built: 'Plain React and CSS, no MUI', layout: 'A top-down farm: fenced field of plots with signs, barn, seed shed, rest bed, bottom toolbar' },
  { key: 'L', name: 'Your combination, K font', built: 'Plain React and CSS, no MUI', layout: 'Soil plots, four to a fenced bed, any state in any bed' },
  { key: 'M', name: 'Your combination, J font', built: 'Plain React and CSS, no MUI', layout: 'Same as L, with smaller text and uppercase labels' },
  { key: 'H', name: 'Almanac garden beds', built: 'Themed MUI', layout: 'One bed per stage, seed bag and warehouse in the top bar, full run page' },
  { key: 'I', name: 'Open field', built: 'Themed MUI, custom field', layout: 'One field of plots, floating seed bag and warehouse, detail panel' },
  { key: 'J', name: 'Pixel pens', built: 'Themed MUI', layout: 'Four fenced pens, inbox on the left, detail drawer' },
  { key: 'K', name: 'Pixel pens, hand-styled', built: 'Plain React and CSS, no MUI', layout: 'Four fenced pens, inbox on the left, detail drawer' },
].filter((d) => KEYS.split(',').includes(d.key));
const files = [...new Set(DESIGNS.flatMap((d) => fs.readdirSync(`${RUNS}/${d.key}`).filter((f) => f.endsWith('.png'))))].sort();

const shot = (d, file) => {
  const path = `${RUNS}/${d.key}/${file}`;
  const id = `${d.key}${Number(file.slice(0, 2))}`;
  const body = fs.existsSync(path)
    ? `<button class="zoomable" type="button" aria-label="Enlarge ${id}"><img loading="lazy" alt="${d.name}: ${file.slice(3, -4)}" src="data:image/png;base64,${fs.readFileSync(path).toString('base64')}"></button><button class="pick" type="button" aria-pressed="false" data-n="${Number(file.slice(0, 2))}" data-key="${d.key}">Pick ${id}</button>`
    : '<p class="none">Not built in this design</p>';
  return `<figure data-design="${d.key}"><figcaption><span class="id">${id}</span>${d.name}</figcaption>${body}</figure>`;
};

const html = `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${TITLE}</title>
<meta name="claude:search" content="A comparison gallery of four farm-first dashboard prototypes, where work in progress is plots on a farm, the backlog board opens from a seed bag, and merged items sit in a warehouse: almanac garden beds, an open field, and pixel pens built two ways. It shows a walkthrough video of each look and 35 interface components side by side, each with an id to quote when choosing a combination. Viewers can hide looks to compare two at a time, enlarge any screenshot, pick one or more looks per component, and copy the list of picks.">
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Bricolage+Grotesque:opsz,wght@12..96,600&family=IBM+Plex+Mono:wght@500&family=IBM+Plex+Sans:wght@400;600&display=swap">
<style>
  /* Layout: one column of sections; each component is a four-up row that wraps to two, then one. */
  :root {
    --bg: #f2f1ec; --surface: #ffffff; --mat: #dddbd2; --ink: #1f2a24; --muted: #5d6a62; --line: #cfcdc3; --accent: #2f6b4a;
    --display: 'Bricolage Grotesque', 'Trebuchet MS', sans-serif;
    --body: 'IBM Plex Sans', 'Segoe UI', sans-serif;
    --mono: 'IBM Plex Mono', ui-monospace, monospace;
  }
  @media (prefers-color-scheme: dark) {
    :root:not([data-theme="light"]) { --bg: #161b18; --surface: #1f2622; --mat: #2c3530; --ink: #e8ece8; --muted: #9daaa1; --line: #36403a; --accent: #7fc79a; color-scheme: dark; }
  }
  :root[data-theme="dark"] { --bg: #161b18; --surface: #1f2622; --mat: #2c3530; --ink: #e8ece8; --muted: #9daaa1; --line: #36403a; --accent: #7fc79a; color-scheme: dark; }
  * { box-sizing: border-box; }
  [hidden] { display: none !important; }
  body { margin: 0; background: var(--bg); color: var(--ink); font: 16px/1.5 var(--body); }
  main { max-width: 1500px; margin: 0 auto; padding: 28px 20px 80px; display: flex; flex-direction: column; gap: 36px; }
  h1, h2, h3 { font-family: var(--display); text-wrap: balance; margin: 0; }
  h1 { font-size: 34px; line-height: 1.1; }
  h2 { font-size: 23px; }
  h3 { font-size: 17px; display: flex; gap: 10px; align-items: baseline; }
  h3 span { font: 500 13px var(--mono); color: var(--muted); }
  p { margin: 0; max-width: 65ch; }
  .lede { color: var(--muted); margin-top: 8px; }
  section { display: flex; flex-direction: column; gap: 16px; }
  .grid { display: grid; grid-template-columns: repeat(${DESIGNS.length}, minmax(0, 1fr)); gap: 14px; align-items: start; }
  figure, .video { margin: 0; background: var(--surface); border: 1px solid var(--line); border-radius: 6px; padding: 10px; display: flex; flex-direction: column; gap: 8px; min-width: 0; }
  figcaption, .video p { font-size: 13px; color: var(--muted); display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  .video strong { color: var(--ink); font-size: 15px; }
  video { width: 100%; border-radius: 3px; background: var(--mat); }
  .id { font: 500 12px var(--mono); color: var(--bg); background: var(--ink); padding: 1px 7px; border-radius: 3px; }
  .zoomable { all: unset; display: block; cursor: zoom-in; background: var(--mat); border-radius: 3px; padding: 8px; }
  .zoomable:focus-visible, .toggle:focus-visible, #zoom:focus-visible { outline: 3px solid var(--accent); outline-offset: 2px; }
  img { display: block; max-width: 100%; max-height: 440px; margin: 0 auto; }
  .none { font-size: 14px; font-style: italic; color: var(--muted); padding: 8px; }
  .bar { position: sticky; top: 0; z-index: 2; background: var(--bg); border-bottom: 1px solid var(--line); padding: 10px 0; display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
  .bar span { font-size: 14px; color: var(--muted); }
  .toggle { font: 600 14px var(--body); color: var(--ink); background: var(--surface); border: 1px solid var(--line); border-radius: 99px; padding: 5px 14px; cursor: pointer; }
  .toggle[aria-pressed="true"] { background: var(--accent); border-color: var(--accent); color: var(--bg); }
  .pick, .action { font: 600 14px var(--body); color: var(--ink); background: var(--surface); border: 1px solid var(--line); border-radius: 4px; padding: 6px 12px; cursor: pointer; }
  .pick[aria-pressed="true"], .action.primary { background: var(--accent); border-color: var(--accent); color: var(--bg); }
  .pick:focus-visible, .action:focus-visible { outline: 3px solid var(--accent); outline-offset: 2px; }
  figure.picked { border: 2px solid var(--accent); padding: 9px; }
  .bar .count { margin-left: auto; font-weight: 600; color: var(--ink); }
  #picks { background: var(--surface); border: 1px solid var(--line); border-radius: 6px; padding: 14px; }
  #summary { margin: 0; font: 500 14px/1.6 var(--mono); white-space: pre-wrap; user-select: all; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
  .row span { font-size: 14px; color: var(--muted); }
  .component { display: flex; flex-direction: column; gap: 10px; padding-top: 14px; border-top: 1px solid var(--line); }
  #zoom { all: unset; position: fixed; inset: 0; z-index: 9; display: none; overflow: auto; padding: 20px; background: #000d; cursor: zoom-out; }
  #zoom.open { display: block; }
  #zoom img { max-width: none; max-height: none; background: #fff; }
  @media (max-width: 1100px) { .grid { grid-template-columns: repeat(2, minmax(0, 1fr)); } }
  @media (max-width: 560px) { .grid { grid-template-columns: minmax(0, 1fr); } h1 { font-size: 27px; } }
</style>
</head>
<body>
<main>
  <header>
    <h1>${TITLE}</h1>
    <p class="lede">The farm is the default view: each item being worked on is a plot, the board of unplanted items opens from the seed bag, and merged items sit in the warehouse. ${DESIGNS.length} looks, captured with Playwright in one run per look. Every capture has an id such as ${DESIGNS[0].key}7, the look's letter plus the component number. Quote those ids to name your combination. All data on screen is invented.</p>
  </header>

  <section>
    <h2>Walkthrough videos</h2>
    <div class="grid">
${DESIGNS.map((d) => `      <div class="video" data-design="${d.key}"><p><span class="id">${d.key}</span><strong>${d.name}</strong></p><video controls preload="metadata" src="${d.key}.mp4"></video><p>${d.built}. ${d.layout}.</p></div>`).join('\n')}
    </div>
  </section>

  <section>
    <h2>Components, side by side</h2>
    <div class="bar">
      <span>Show</span>
${DESIGNS.map((d) => `      <button class="toggle" type="button" aria-pressed="true" data-toggle="${d.key}">${d.key} ${d.name}</button>`).join('\n')}
      <span class="count" id="count"></span>
      <a class="action primary" href="#picks" style="text-decoration:none">See my picks</a>
    </div>
${files.map((file) => `    <div class="component"><h3><span>${Number(file.slice(0, 2))}</span>${file.slice(3, -4)}</h3><div class="grid">${DESIGNS.map((d) => shot(d, file)).join('')}</div></div>`).join('\n')}
  </section>

  <section id="picks">
    <h2>My picks</h2>
    <p class="lede">Press Pick under every look you like for a component. Pick several when you like parts of each, and Claude will ask you about those. Your picks stay in this browser. Copy the list and paste it into the chat with Claude.</p>
    <div class="row">
      <button class="action primary" type="button" id="copy">Copy my picks</button>
      <button class="action" type="button" id="clear">Clear all picks</button>
      <span id="copied" role="status"></span>
    </div>
    <div class="row">
      <span>Fill every unpicked component with</span>
${DESIGNS.map((d) => `      <button class="action" type="button" data-fill="${d.key}">${d.key} ${d.name}</button>`).join('\n')}
    </div>
    <pre id="summary"></pre>
  </section>
</main>
<button id="zoom" type="button" aria-label="Close enlarged screenshot"><img alt=""></button>
<script>
  const zoom = document.getElementById('zoom');
  document.addEventListener('click', (event) => {
    const target = event.target.closest('.zoomable, .toggle, #zoom');
    if (!target) return;
    if (target.id === 'zoom') { zoom.classList.remove('open'); return; }
    if (target.classList.contains('zoomable')) { zoom.firstChild.src = target.firstChild.src; zoom.classList.add('open'); zoom.focus(); return; }
    const shown = target.getAttribute('aria-pressed') !== 'true';
    target.setAttribute('aria-pressed', String(shown));
    document.querySelectorAll('[data-design="' + target.dataset.toggle + '"]').forEach((el) => { el.hidden = !shown; });
  });
  document.addEventListener('keydown', (event) => { if (event.key === 'Escape') zoom.classList.remove('open'); });

  const NAMES = ${JSON.stringify(Object.fromEntries(DESIGNS.map((d) => [d.key, d.name])))};
  const COMPONENTS = ${JSON.stringify(Object.fromEntries(files.map((f) => [Number(f.slice(0, 2)), f.slice(3, -4)])))};
  const TOTAL = Object.keys(COMPONENTS).length;
  const STORE = 'farm-first-picks${KEYS === 'H,I,J,K' ? '' : '-' + KEYS}';
  let picks = {};
  const summaryText = () => {
    const chosen = Object.keys(COMPONENTS).filter((n) => picks[n]);
    const line = (n) => n + '. ' + COMPONENTS[n] + ': ' + picks[n].map((key) => key + n + ' (' + NAMES[key] + ')').join(' + ');
    const single = chosen.filter((n) => picks[n].length === 1).map(line);
    const several = chosen.filter((n) => picks[n].length > 1).map(line);
    if (!chosen.length) return 'No picks yet.';
    return 'My picks for the farm-first prototypes (' + chosen.length + ' of ' + TOTAL + ' components):\\n'
      + (several.length ? '\\nMore than one look picked, ask me about these:\\n' + several.join('\\n') + '\\n' : '')
      + (single.length ? '\\nOne look picked:\\n' + single.join('\\n') : '');
  };
  const render = () => {
    document.querySelectorAll('.pick').forEach((button) => {
      const on = (picks[button.dataset.n] || []).includes(button.dataset.key);
      button.setAttribute('aria-pressed', String(on));
      button.textContent = (on ? 'Picked ' : 'Pick ') + button.dataset.key + button.dataset.n;
      button.closest('figure').classList.toggle('picked', on);
    });
    document.getElementById('count').textContent = Object.keys(picks).length + ' of ' + TOTAL + ' picked';
    document.getElementById('summary').textContent = summaryText();
    document.getElementById('copied').textContent = '';
    try { localStorage.setItem(STORE, JSON.stringify(picks)); } catch (error) {}
  };
  const start = (saved) => {
    if (saved && saved.picks) picks = saved.picks;
    else { try { picks = JSON.parse(localStorage.getItem(STORE)) || {}; } catch (error) { picks = {}; } }
    for (const n of Object.keys(picks)) if (typeof picks[n] === 'string') picks[n] = [picks[n]];
    render();
  };
  document.addEventListener('click', (event) => {
    const pick = event.target.closest('.pick');
    const fill = event.target.closest('[data-fill]');
    if (pick) {
      const n = pick.dataset.n;
      const current = picks[n] || [];
      const next = current.includes(pick.dataset.key) ? current.filter((key) => key !== pick.dataset.key) : [...current, pick.dataset.key].sort();
      if (next.length) picks[n] = next; else delete picks[n];
      render();
    } else if (fill) {
      document.querySelectorAll('.pick[data-key="' + fill.dataset.fill + '"]').forEach((button) => { if (!picks[button.dataset.n]) picks[button.dataset.n] = [fill.dataset.fill]; });
      render();
    } else if (event.target.id === 'clear') {
      picks = {};
      render();
    } else if (event.target.id === 'copy') {
      const status = document.getElementById('copied');
      const fallback = () => { status.textContent = 'Copy was blocked. Select the list below and copy it by hand.'; };
      try { navigator.clipboard.writeText(summaryText()).then(() => { status.textContent = 'Copied.'; }, fallback); } catch (error) { fallback(); }
    }
  });
  window.claude?.hot?.snapshot(() => ({ picks }));
  window.claude?.hot?.ready ? window.claude.hot.ready(start) : start(window.claude?.hot?.data ?? {});
</script>
</body>
</html>`;

fs.mkdirSync(OUT, { recursive: true });
fs.writeFileSync(`${OUT}/index.html`, html);
console.log(`${files.length} components, index.html ${(html.length / 1048576).toFixed(1)} MiB`);
