const { firefox } = require(process.env.PLAYWRIGHT_CORE);
const fs = require('fs');

const key = process.argv[2];
const OUT = `/private/tmp/claude-501/s/031863391029/scratchpad/runs/${key}`;
const BASE = `http://localhost:5199/?variant=${key}`;
const size = { width: 1680, height: 950 };
const muiTabs = key === 'A' || key === 'F';
fs.mkdirSync(OUT, { recursive: true });

(async () => {
  const browser = await firefox.launch({ slowMo: 150 });
  const context = await browser.newContext({ viewport: size, recordVideo: { dir: OUT, size } });
  const page = await context.newPage();
  page.on('pageerror', (e) => console.log(`${key} PAGE ERROR:`, e.message));

  const pause = (ms = 700) => page.waitForTimeout(ms);
  const part = (name) => page.locator(`[data-shot=${name}]`);
  const shot = async (name, locator) => {
    if (!locator) { await page.screenshot({ path: `${OUT}/${name}.png` }); return; }
    if (!(await locator.count())) { console.log(`${key} SKIP ${name}: not in this design`); return; }
    await locator.first().screenshot({ path: `${OUT}/${name}.png` });
  };
  const card = (title) => part('card').filter({ hasText: title });
  const column = (state) => part('column').filter({ hasText: new RegExp(`${state} · \\d`) });
  const drag = async (title, state) => {
    const from = await card(title).first().boundingBox();
    const to = await column(state).first().boundingBox();
    await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
    await page.mouse.down();
    await page.mouse.move(to.x + to.width / 2, to.y + Math.min(to.height - 20, 160), { steps: 20 });
    await pause(300);
    await page.mouse.up();
    await pause(900);
  };
  const tab = async (mui, handmade) => {
    if (muiTabs) await page.getByRole('tab', { name: mui }).click();
    if (key === 'G') await page.locator('.px-tabs').getByRole('button', { name: handmade }).click();
    await pause();
  };
  const openItem = async (id) => { await page.goto(`${BASE}&item=${id}`); await pause(1200); };

  await page.goto(BASE);
  await pause(1500);
  await shot('01 Whole board');
  await shot('02 Top bar', part('topbar'));
  await shot('03 Column, busy (Working)', column('Working'));
  await shot('04 Column, one item (New)', column('New'));
  await shot('05 Card, plain', card('Add CSV export to reports'));
  await shot('06 Card, agents running in parallel', card('Rate limit the login endpoint'));
  await shot('07 Card, waiting on you', card('Cache avatar lookups'));
  await shot('08 Card, no agent', card('Trim startup logging'));
  await shot('09 Card, read-only (owned by someone else)', card('Rework onboarding copy'));
  await shot('10 Card, unresolved review threads', card('Dark mode for the dashboard'));

  await drag('Fix timezone drift in schedule view', 'Working');
  await shot('11 Dialog, start a run', page.getByRole('dialog'));
  await page.getByRole('button', { name: 'Cancel' }).click();
  await pause();
  await drag('Dark mode for the dashboard', 'Ready-for-merge');
  await shot('12 Dialog, publish confirm', page.getByRole('dialog'));
  await page.getByRole('button', { name: 'Confirm' }).click();
  await pause(250);
  await shot('13 Card, write pending', card('Dark mode for the dashboard'));
  await pause(1500);

  await page.getByLabel('next write fails').check();
  await drag('Add CSV export to reports', 'Ready-for-human');
  await pause(900);
  await shot('14 Toast, failed write', page.locator('[data-shot=toast], .MuiSnackbarContent-root'));
  await page.getByLabel('next write fails').uncheck();

  await page.goto(BASE);
  await pause(1200);
  if (key === 'B' || key === 'D') await page.getByRole('button', { name: 'Inbox' }).click();
  if (key === 'E') await page.getByRole('button', { name: /Mailbox/ }).click();
  await pause(900);
  await shot('15 Inbox, whole', part('inbox'));
  const entry = (title) => part('entry').filter({ hasText: title });
  await shot('16 Inbox entry, agent question', entry('Question from verify'));
  await shot('17 Inbox entry, run paused notice', entry('Run paused: stage failed'));
  await shot('18 Inbox entry, proposed thread reply', entry('Proposed reply to a review thread'));
  await shot('19 Inbox entry, teardown notice', entry('Worktree not clean'));
  await shot('20 Inbox entry, project warning', entry('Tracker auth check failed'));

  await openItem('105');
  await shot('21 Work item view, whole screen');
  await shot('22 Item header', part('item-header'));
  await shot('23 State button and run settings button', part('state-button'));
  if (key !== 'G') {
    await page.getByRole('button', { name: 'Move to ▾' }).click();
    await pause();
    await shot('24 Move-to menu', page.getByRole('menu'));
    await page.keyboard.press('Escape');
    await pause();
    await page.getByRole('button', { name: 'Run settings ▾' }).click();
    await pause();
    await shot('25 Run settings dropdown', page.locator('.MuiPopover-paper'));
    await page.keyboard.press('Escape');
    await pause();
  }
  await shot('26 Run bar, running', part('runbar'));
  await tab('Run log', /^Log$/);
  await shot('27 Live log with feedback box (parallel agents)', part('transcript'));

  await openItem('107');
  await shot('28 Run bar, paused after a failed stage', part('runbar'));
  await tab(/^Inbox/, /^Inbox \(/);
  await shot('29 Inbox inside the work item', part('inbox').last());

  await openItem('108');
  await shot('30 Description', part('description'));
  await shot('31 Parked findings', part('findings'));
  await tab(/^Threads/, /^Threads/);
  if (key !== 'G') { await page.getByRole('button', { name: /Show 1 resolved/ }).click(); await pause(); }
  await shot('32 Comment threads', part('threads'));

  await page.goto(BASE);
  await pause(1000);
  await page.getByLabel('reconnecting').check();
  await page.getByLabel('stale poll').check();
  await pause();
  await shot('33 Top bar, reconnecting and stale', part('topbar'));
  await shot('34 Whole board, stale');
  await page.getByLabel('reconnecting').uncheck();
  await page.getByLabel('stale poll').uncheck();
  await page.getByLabel('before first poll').check();
  await pause();
  await shot('35 Whole board, before the first poll');

  await context.close();
  fs.renameSync(await page.video().path(), `${OUT}/round.webm`);
  await browser.close();
  console.log(`${key} DONE: ${fs.readdirSync(OUT).filter((f) => f.endsWith('.png')).length} captures`);
})().catch((e) => { console.error(`${key} SCRIPT FAILED:`, e.message.split('\n')[0]); process.exit(1); });
