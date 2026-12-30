// THROWAWAY PROTOTYPE. All data is invented and lives in memory.

export const STATES = ['New', 'Needs-info', 'Ready-for-agent', 'Ready-for-human', 'Triaging', 'Working', 'Drafted', 'Ready-for-merge', 'Done'] as const;
export type State = (typeof STATES)[number];

// Placeholder names: the real eleven stages are in the Pipeline stages ticket.
export const STAGES = ['Verify', 'Branch', 'Implement', 'Browser check', 'Simplify', 'Security scan', 'Review', 'Judge', 'Fix', 'Draft PR', 'Summary'];

export type Run = { status: 'active' | 'paused'; stage: string; agents: string[]; last: string; why?: string };
export type Thread = { where: 'item' | 'pr'; file?: string; resolved?: boolean; comments: { who: string; text: string }[] };
export type Item = {
  id: string; project: string; title: string; kind: string; state: State; owner: string;
  run?: Run; findings?: string[]; threads?: Thread[];
};
export type Entry = {
  id: string; project: string; item?: string; title: string; text: string; options?: string[];
  kind: 'question' | 'notice' | 'reply' | 'teardown' | 'warning';
};

const TAGS: Record<string, string[]> = {
  '101': ['reports', 'api'], '102': ['bug', 'schedule'], '103': ['audit', 'policy'], '113': ['bug', 'reports'],
  '114': ['api', 'ops'], '115': ['ops'], '110': ['deps'], '122': ['deps', 'ops'], '123': ['ui'], '124': ['api', 'ops'],
  '2201': ['ui', 'perf'], '2202': ['bug', 'ui'],
};
export const tagsOf = (item: Item) => TAGS[item.id] ?? [];

export const PROJECTS = [
  { id: 'garden-api', tracker: 'GitHub', warning: false },
  { id: 'orchard-web', tracker: 'Azure DevOps', warning: true },
];

const prThreads: Thread[] = [
  { where: 'item', comments: [{ who: 'sam', text: 'Can this also cover the weekly report?' }, { who: 'you', text: 'Yes, same exporter.' }] },
  { where: 'item', comments: [{ who: 'ravi', text: 'Design link added to the description.' }] },
  { where: 'pr', file: 'src/theme/palette.ts:42', comments: [{ who: 'sam', text: 'This contrast ratio fails AA on the muted text.' }] },
  { where: 'pr', file: 'src/theme/toggle.tsx:17', comments: [{ who: 'ravi', text: 'Persist the choice, or it resets on reload.' }, { who: 'sam', text: '+1' }] },
  { where: 'pr', file: 'src/app.tsx:8', resolved: true, comments: [{ who: 'sam', text: 'Unused import.' }, { who: 'you', text: 'Removed.' }] },
];

export const ITEMS: Item[] = [
  { id: '101', project: 'garden-api', title: 'Add CSV export to reports', kind: 'Feature', state: 'New', owner: 'you', threads: prThreads.slice(0, 2) },
  { id: '102', project: 'garden-api', title: 'Fix timezone drift in schedule view', kind: 'Bug', state: 'Ready-for-agent', owner: 'you' },
  { id: '103', project: 'garden-api', title: 'Decide retention policy for audit log', kind: 'Feature', state: 'Ready-for-human', owner: 'you' },
  { id: '104', project: 'garden-api', title: 'Paginate the activity feed', kind: 'Feature', state: 'Triaging', owner: 'you', run: { status: 'active', stage: 'Triage', agents: ['triage'], last: '4s' } },
  { id: '105', project: 'garden-api', title: 'Rate limit the login endpoint', kind: 'Feature', state: 'Working', owner: 'you', run: { status: 'active', stage: 'Review', agents: ['reviewer-1', 'reviewer-2', 'reviewer-3'], last: '12s' } },
  { id: '106', project: 'garden-api', title: 'Migrate settings to the new schema', kind: 'Task', state: 'Working', owner: 'you', run: { status: 'active', stage: 'Verify', agents: ['verify'], last: '6m', why: 'Asked you a question' } },
  { id: '107', project: 'garden-api', title: 'Cache avatar lookups', kind: 'Feature', state: 'Working', owner: 'you', run: { status: 'paused', stage: 'Implement', agents: ['implement'], last: '41m', why: 'Stage failed: quality gate `cargo test` exited 101' } },
  { id: '111', project: 'garden-api', title: 'Rework onboarding copy', kind: 'Task', state: 'Working', owner: 'sam' },
  { id: '112', project: 'garden-api', title: 'Trim startup logging', kind: 'Task', state: 'Working', owner: 'you' },
  { id: '108', project: 'garden-api', title: 'Dark mode for the dashboard', kind: 'Feature', state: 'Drafted', owner: 'you', threads: prThreads, findings: ['Toggle has no keyboard focus ring (confidence 62)', 'Palette duplicates two tokens (confidence 55)', 'No test for the persisted choice (confidence 71)'] },
  { id: '109', project: 'garden-api', title: 'Remove legacy webhook handler', kind: 'Task', state: 'Ready-for-merge', owner: 'you', threads: prThreads.slice(2, 3) },
  { id: '110', project: 'garden-api', title: 'Bump the HTTP client', kind: 'Task', state: 'Done', owner: 'you' },
  { id: '113', project: 'garden-api', title: 'Export fails on an empty report', kind: 'Bug', state: 'Needs-info', owner: 'you' },
  { id: '114', project: 'garden-api', title: 'Add a health check endpoint', kind: 'Feature', state: 'Ready-for-agent', owner: 'you' },
  { id: '115', project: 'garden-api', title: 'Tidy the env var names', kind: 'Task', state: 'New', owner: 'you' },
  { id: '116', project: 'garden-api', title: 'Flaky upload test', kind: 'Bug', state: 'Triaging', owner: 'you', run: { status: 'active', stage: 'Triage', agents: ['triage'], last: '20s' } },
  { id: '117', project: 'garden-api', title: 'Retry failed webhooks', kind: 'Feature', state: 'Working', owner: 'you', run: { status: 'active', stage: 'Implement', agents: ['implement'], last: '2m' } },
  { id: '118', project: 'garden-api', title: 'Keyboard shortcuts for the feed', kind: 'Feature', state: 'Working', owner: 'you', run: { status: 'active', stage: 'Browser check', agents: ['browser'], last: '9s' } },
  { id: '121', project: 'garden-api', title: 'Split the settings module', kind: 'Task', state: 'Working', owner: 'you', run: { status: 'active', stage: 'Simplify', agents: ['simplify'], last: '31s' } },
  { id: '119', project: 'garden-api', title: 'Compress report downloads', kind: 'Feature', state: 'Drafted', owner: 'you' },
  { id: '120', project: 'garden-api', title: 'Sort the audit log by actor', kind: 'Feature', state: 'Ready-for-merge', owner: 'you' },
  { id: '122', project: 'garden-api', title: 'Upgrade the linter', kind: 'Task', state: 'Done', owner: 'you' },
  { id: '123', project: 'garden-api', title: 'Fix a typo in the footer', kind: 'Bug', state: 'Done', owner: 'you' },
  { id: '124', project: 'garden-api', title: 'Add request ids to logs', kind: 'Feature', state: 'Done', owner: 'you' },
  { id: '2201', project: 'orchard-web', title: 'Lazy load the map tiles', kind: 'PBI', state: 'New', owner: 'you' },
  { id: '2202', project: 'orchard-web', title: 'Crash on empty search', kind: 'Bug', state: 'Ready-for-agent', owner: 'you' },
];

export const INBOX: Entry[] = [
  { id: 'e1', project: 'garden-api', item: '106', kind: 'question', title: 'Question from verify', text: 'The item says "migrate all settings". Two tables still use the old schema. Migrate both, or only user_settings?', options: ['Both tables', 'Only user_settings'] },
  { id: 'e2', project: 'garden-api', item: '107', kind: 'notice', title: 'Run paused: stage failed', text: 'Implement failed: quality gate `cargo test` exited 101. The run waits for you.' },
  { id: 'e3', project: 'garden-api', item: '108', kind: 'reply', title: 'Proposed reply to a review thread', text: 'Good catch. The muted text now uses the 600 shade, which passes AA at 4.6:1.' },
  { id: 'e4', project: 'garden-api', item: '110', kind: 'teardown', title: 'Worktree not clean', text: 'The item is Done, but its worktree has 2 uncommitted files, so teardown did not run.' },
  { id: 'e5', project: 'orchard-web', kind: 'warning', title: 'Tracker auth check failed', text: '`az` login expired for orchard-web. Data is stale. This clears itself on the next good poll.' },
];

export const transcript = (agent: string) =>
  Array.from({ length: 40 }, (_, i) =>
    i % 7 === 0 ? `[${agent}] assistant: Checking the next file for the same pattern.`
    : i % 7 === 3 ? `[${agent}] tool_use: Grep "rate_limit" src/`
    : i % 7 === 5 ? `[${agent}] tool_result: 3 matches in 2 files`
    : `[${agent}] assistant: Step ${i} looks consistent with the plan.`);

const EARLY: State[] = ['New', 'Needs-info', 'Ready-for-agent', 'Ready-for-human', 'Triaging', 'Working'];

export function checkMove(item: Item, to: State): { ok: boolean; why?: string; confirm?: string; startsRun?: boolean } {
  const from = item.state;
  if (from === to) return { ok: false };
  if (item.owner !== 'you') return { ok: false, why: `Read-only: owned by ${item.owner}` };
  if (from === 'Done') return { ok: false, why: 'Done items do not move' };
  if (from === 'Drafted') return to === 'Ready-for-merge' ? { ok: true, confirm: 'Publish the draft pull request? Reviewers get notified.' } : { ok: false, why: 'A Drafted item only moves to Ready-for-merge' };
  if (from === 'Ready-for-merge') return to === 'Drafted' ? { ok: true } : { ok: false, why: 'A Ready-for-merge item only moves back to Drafted' };
  if (!EARLY.includes(to)) return { ok: false, why: `Only an agent drafts, and you merge in the tracker. ${to} takes no drops.` };
  if (to === 'Triaging' || to === 'Working') return { ok: true, startsRun: true, confirm: from === 'New' && to === 'Working' ? 'This skips triage.' : undefined };
  if (to === 'New' && (from === 'Triaging' || from === 'Working')) return { ok: true, confirm: 'This stops the run and releases your claim on the item.' };
  return { ok: true };
}
