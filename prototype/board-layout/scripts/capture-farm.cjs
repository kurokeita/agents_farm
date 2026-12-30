const { firefox } = require(process.env.PLAYWRIGHT_CORE);
const fs = require('fs');

const key = process.argv[2];
const HAND = ['K', 'L', 'M', 'N'].includes(key);
const OUT = `${process.argv[3]}/${key}`;
const BASE = `http://localhost:5199/?variant=${key}`;
const size = { width: 1680, height: 950 };
fs.mkdirSync(OUT, { recursive: true });

(async () => {
  const browser = await firefox.launch({ slowMo: 150 });
  const context = await browser.newContext({ viewport: size, recordVideo: { dir: OUT, size } });
  const page = await context.newPage();
  page.on('pageerror', (e) => console.log(`${key} PAGE ERROR:`, e.message));

  const pause = (ms = 700) => page.waitForTimeout(ms);
  const part = (name) => page.locator(`[data-shot=${name}]`);
  const dialog = () => page.getByRole('dialog').last();
  const shot = async (name, locator) => {
    if (!locator) { await page.screenshot({ path: `${OUT}/${name}.png` }); return; }
    if (!(await locator.count())) { console.log(`${key} SKIP ${name}: not in this design`); return; }
    await locator.first().screenshot({ path: `${OUT}/${name}.png` });
  };
  const plot = (title) => part('plot').filter({ hasText: title });
  const tab = async (mui, handmade) => {
    if (key === 'J') await page.getByRole('tab', { name: mui }).click();
    if (HAND) await page.locator('.px-tabs').getByRole('button', { name: handmade }).click();
    await pause();
  };
  const openItem = async (id) => { await page.goto(`${BASE}&item=${id}`); await pause(1200); };

  await page.goto(BASE);
  await pause(1500);
  await shot('01 Whole farm');
  await shot('02 Top bar', part('topbar'));
  await shot('03 Seed bag button', part('bag-button'));
  await shot('04 Warehouse button', part('warehouse-button'));
  await shot('05 Bed or pen, busy (Working)', part('bed').filter({ hasText: 'Working' }));
  await shot('06 Plot, agents running in parallel', plot('Rate limit the login endpoint'));
  await shot('07 Plot, waiting on you', plot('Cache avatar lookups'));
  await shot('08 Plot, no agent', plot('Trim startup logging'));
  await shot('09 Plot, drafted with unresolved threads', plot('Dark mode for the dashboard'));
  await shot('10 Plot, ready to merge', plot('Sort the audit log by actor'));
  await shot('11 Empty plot', part('empty-plot'));

  await part('bag-button').click();
  await pause(900);
  await shot('12 Seed bag, whole screen');
  await shot('13 Seed bag board', dialog());
  await shot('14 Seed bag column (New)', part('bag-column').filter({ hasText: /New · \d/ }));
  const seed = (title) => part('seed').filter({ hasText: title });
  await shot('15 Seed, plantable for triage', seed('Add CSV export to reports'));
  await shot('16 Seed, needs info', seed('Export fails on an empty report'));
  await shot('17 Seed, ready for human', seed('Decide retention policy for audit log'));
  await shot('18 Seed, ready for agent', seed('Fix timezone drift in schedule view'));
  await seed('Add CSV export to reports').getByRole('button', { name: /Plant/ }).click();
  await pause(900);
  await shot('39 Dialog, plant asks triage or work', dialog());
  await page.getByRole('button', { name: /Start work/ }).click();
  await pause();
  await page.getByRole('button', { name: 'Cancel' }).click();
  await pause();
  await seed('Fix timezone drift in schedule view').getByRole('button', { name: /Plant/ }).click();
  await pause(900);
  await shot('19 Dialog, start a run from a seed', dialog());
  await page.getByRole('button', { name: 'Start run' }).click();
  await pause(200);
  await page.goto(BASE);
  await pause(1000);
  await part('bag-button').click();
  await seed('Add a health check endpoint').getByRole('button', { name: /Plant/ }).click();
  await page.getByRole('button', { name: 'Start run' }).click();
  if (HAND) await page.getByRole('button', { name: 'Close the bag' }).click();
  else { await pause(350); await page.mouse.click(8, 300); }
  await shot('20 Plot, just planted (write pending)', plot('Add a health check endpoint'));
  await pause(1500);
  await shot('21 Whole farm after planting');

  await part('warehouse-button').click();
  await pause(900);
  await shot('22 Warehouse', dialog());
  if (HAND) await page.getByRole('button', { name: 'Close the warehouse' }).click();
  else await page.mouse.click(8, 300);
  await pause();

  if (key === 'N') {
    await shot('40 Rest bed', part('rest-bed'));
    await shot('41 Toolbar', part('toolbar'));
    await page.getByRole('button', { name: /Farmhands/ }).click();
    await pause();
    await shot('42 Farmhands setting', part('hands-setting'));
    await page.getByRole('spinbutton').first().fill('10');
    await pause();
    await page.getByRole('button', { name: 'Close' }).click();
    await shot('43 Whole farm, all farmhands busy');
    await page.getByRole('button', { name: /Edit project/ }).click();
    await pause();
    await shot('44 Project settings', part('project-form'));
    await page.getByRole('button', { name: 'Cancel' }).click();
    await page.getByRole('button', { name: /Inbox \(/ }).click();
  }
  if (key === 'H') await page.getByRole('button', { name: 'Letterbox' }).click();
  if (key === 'I') await page.getByRole('button', { name: /Mailbox/ }).click();
  await pause(900);
  await shot('23 Inbox, whole', part('inbox'));
  await shot('24 Inbox entry, agent question', part('entry').filter({ hasText: 'Question from verify' }));
  await shot('25 Inbox entry, proposed thread reply', part('entry').filter({ hasText: 'Proposed reply to a review thread' }));

  await openItem('105');
  await shot('26 Work item view, whole screen');
  await shot('27 Item header', part('item-header'));
  await shot('28 State button row', part('state-button'));
  await page.getByRole('button', { name: 'Move to ▾' }).click();
  await pause();
  await shot('29 Move-to menu', page.getByRole('menu'));
  await page.keyboard.press('Escape');
  if (HAND) await page.getByRole('button', { name: 'Move to ▾' }).click();
  await pause();
  await shot('30 Run bar, running', part('runbar'));
  await tab('Run log', /^Log$/);
  await shot('31 Live log with feedback box (parallel agents)', part('transcript'));

  await openItem('107');
  await shot('32 Run bar, paused after a failed stage', part('runbar'));

  await openItem('108');
  await shot('33 Description', part('description'));
  await shot('34 Parked findings', part('findings'));
  await tab(/^Threads/, /^Threads/);
  await shot('35 Comment threads', part('threads'));
  await page.goto(`${BASE}&item=108`);
  await pause(1000);
  await page.getByRole('button', { name: 'Move to ▾' }).click();
  await page.getByRole('menuitem', { name: /Ready-for-merge/ }).click();
  await pause(900);
  await shot('36 Dialog, publish confirm', dialog());
  await page.getByRole('button', { name: 'Cancel' }).click();

  await page.goto(BASE);
  await pause(1000);
  await page.getByLabel('reconnecting').check();
  await page.getByLabel('stale poll').check();
  await pause();
  await shot('37 Whole farm, stale and reconnecting');
  await page.getByLabel('reconnecting').uncheck();
  await page.getByLabel('stale poll').uncheck();
  await page.getByLabel('before first poll').check();
  await pause();
  await shot('38 Whole farm, before the first poll');

  await context.close();
  fs.renameSync(await page.video().path(), `${OUT}/round.webm`);
  await browser.close();
  console.log(`${key} DONE: ${fs.readdirSync(OUT).filter((f) => f.endsWith('.png')).length} captures`);
})().catch((e) => { console.error(`${key} SCRIPT FAILED:`, e.message.split('\n')[0]); process.exit(1); });
