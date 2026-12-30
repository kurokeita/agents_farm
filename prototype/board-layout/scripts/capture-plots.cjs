const { firefox } = require(process.env.PLAYWRIGHT_CORE);
const fs = require('fs');

const OUT = process.argv[2];
const NAMES = { 1: 'Furrow strips', 2: 'A patch per plot', 3: 'One unbroken field', 4: 'Soil mounds' };
const NOTES = {
  1: 'The bed is one grass-edged patch. Each plot is one soil strip in it.',
  2: 'Every plot is its own grass-edged patch with four furrows, as in your picture. A fence groups four patches.',
  3: 'The bed is one field with no gaps. Dark furrows divide the plots, and each plot has a wooden sign.',
  4: 'Each plot is a round mound of soil on a dark bed, with a paper label under it.',
};
fs.mkdirSync(OUT, { recursive: true });

(async () => {
  const browser = await firefox.launch();
  const page = await browser.newPage({ viewport: { width: 1680, height: 950 } });
  const img = async (locator) => `data:image/png;base64,${(await locator.screenshot()).toString('base64')}`;
  let rows = '';
  for (const n of [1, 2, 3, 4]) {
    await page.goto(`http://localhost:5199/?variant=L&plot=${n}`);
    await page.waitForTimeout(1200);
    const farm = await img(page.locator('[data-shot=farm]'));
    const bed = await img(page.locator('[data-shot=bed]').last());
    const plot = await img(page.locator('[data-shot=plot]').filter({ hasText: 'Rate limit' }));
    rows += `<section><h2><span>P${n}</span> ${NAMES[n]}</h2><p>${NOTES[n]}</p><div class="pair"><figure><img src="${plot}" alt="${NAMES[n]}, one plot"><figcaption>One plot</figcaption></figure><figure><img src="${bed}" alt="${NAMES[n]}, a bed with bare plots"><figcaption>A bed with two bare plots</figcaption></figure></div><figure><img src="${farm}" alt="${NAMES[n]}, whole farm"><figcaption>Whole farm</figcaption></figure></section>`;
  }
  await browser.close();
  fs.writeFileSync(`${OUT}/index.html`, `<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Plot variants</title>
<meta name="claude:search" content="Four plot styles for the combined farm-first look: furrow strips, a patch per plot, one unbroken field, and soil mounds.">
<style>
  :root { color-scheme: light dark; --bg: #f6f1e4; --ink: #2b1d0e; --muted: #6b5638; --line: #d8c9a3; }
  @media (prefers-color-scheme: dark) { :root { --bg: #1d1810; --ink: #f3e8cf; --muted: #b9a67f; --line: #4a3d26; } }
  body { margin: 0; padding: 24px; font: 16px/1.5 system-ui, sans-serif; background: var(--bg); color: var(--ink); }
  main { max-width: 1200px; margin: 0 auto; }
  h1 { font-size: 30px; margin: 0 0 4px; } h2 { font-size: 20px; margin: 0; }
  h2 span { font-family: ui-monospace, monospace; border: 1px solid var(--line); border-radius: 6px; padding: 1px 7px; margin-right: 6px; }
  p { color: var(--muted); margin: 4px 0 12px; max-width: 70ch; }
  section { border-top: 1px solid var(--line); padding: 20px 0; }
  .pair { display: flex; gap: 16px; flex-wrap: wrap; align-items: flex-end; margin-bottom: 16px; }
  figure { margin: 0; } img { max-width: 100%; display: block; border-radius: 6px; } figcaption { font-size: 13px; color: var(--muted); margin-top: 4px; }
</style></head><body><main>
<h1>Plot variants</h1>
<p>Four ways to draw a plot in your combined look (variant L), after the picture you sent. Tell Claude the id you want, such as P2, or what to mix. All data on screen is invented.</p>
${rows}
</main></body></html>`);
  console.log('DONE', fs.statSync(`${OUT}/index.html`).size);
})().catch((e) => { console.error('FAILED', e.message.split('\n')[0]); process.exit(1); });
