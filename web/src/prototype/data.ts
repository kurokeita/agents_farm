// PROTOTYPE, never merge. Fake data for the phone layout variants: no backend, no stream.
// Every GET is answered from here and every write answers "ok" and changes nothing.
import type {
	InboxEntry,
	Poll,
	Project,
	Run,
	Snapshot,
	WorkItem,
} from "../store";
import type { LoggedEvent } from "../transcript";

const widgets: Project = {
	id: 1,
	name: "agents_farm",
	tracker: "github",
	trackerUrl: "https://github.com/acme/widgets",
	clonePath: "/work/widgets",
	repoUrl: "https://github.com/acme/widgets.git",
	qualityGateCommands: [],
	branchNameTemplate: "{kind}/{id}-{slug}",
	environmentVariables: [],
	instructionFiles: ["docs/agents/style.md"],
	workingDirectories: [".", "web"],
	defaultWorkingDirectory: ".",
	browserSkill: "verify",
	worktreeSetup: null,
	worktreeTeardown: null,
	areaPath: "",
	iteration: "current",
	team: "",
};
// 36 or more characters: the name that makes the page scroll sideways at 360 px today.
const gadgets: Project = {
	...widgets,
	id: 2,
	name: "ACME",
};
const more: Project[] = [
	"reporting.acme.dp",
	"reporting.acme.api",
	"reporting.acme.mcp",
	"reporting.kit.dp",
	"reporting.kit.api",
	"reporting.kit.mcp",
].map((name, i) => ({ ...widgets, id: i + 3, name }));

const item = (
	number: number,
	title: string,
	state: WorkItem["state"],
	changes: Partial<WorkItem> = {},
): WorkItem => ({
	number,
	title,
	url: `https://github.com/acme/widgets/issues/${number}`,
	kind: "Issue",
	body: "Say **goodbye** when the visitor leaves.\n\n- [ ] in the footer\n- [ ] in the title\n\n```ts\nconst farewell = (name: string) => `Goodbye, ${name}!`;\n```\n\n| Place | Text |\n| --- | --- |\n| footer | Goodbye |\n| title | See you |",
	bodyFormat: "markdown",
	labels: ["farewell"],
	assignees: ["me"],
	inProgress: false,
	state,
	owner: "mine",
	agentActive: false,
	pending: false,
	unresolvedThreads: null,
	...changes,
});

export const run = (
	id: number,
	state: Run["state"],
	stages: Run["stages"],
	changes: Partial<Run> = {},
): Run => ({
	id,
	stage: stages.at(-1)?.stage ?? "triage",
	stages,
	reviewers: 3,
	browserChecks: false,
	rework: false,
	state,
	interrupted: false,
	lastEventAt: Date.now() - 40_000,
	port: null,
	feedback: [],
	...changes,
});

const poll: Poll = {
	status: "ok",
	reading: false,
	removalBlockers: [],
	workItems: [
		item(31, "Let the farewell rhyme", "new", {
			owner: "unassigned",
			assignees: [],
		}),
		item(32, "Say hello in the footer too", "new"),
		item(33, "Crash when the name is empty", "needs-info"),
		item(34, "Pick the color of the goodbye banner", "ready-for-human"),
		item(35, "Add a farewell to the settings page", "ready-for-agent"),
		item(36, "Translate the farewell", "ready-for-agent"),
		item(37, "Farewell in the mobile app", "ready-for-agent", {
			owner: "other",
			assignees: ["sam"],
		}),
		item(
			38,
			"A work item whose title goes on and on because somebody pasted the whole error message into it: TypeError: Cannot read properties of undefined (reading 'farewell')",
			"ready-for-agent",
		),
		item(41, "Farewell in the mobile app header", "ready-for-merge", {
			owner: "other",
			assignees: ["sam"],
		}),
		item(42, "Count the goodbyes of a day", "ready-for-merge", {
			owner: "other",
			assignees: ["kim"],
		}),
		item(43, "Play a sound with the goodbye", "ready-for-merge", {
			owner: "unassigned",
			assignees: [],
		}),
		item(7, "Add a farewell", "working", { agentActive: true }),
		item(12, "Greet returning visitors by name", "triaging", {
			agentActive: true,
		}),
		item(15, "Wave when the page closes", "drafted", { unresolvedThreads: 2 }),
		item(21, "Remember the last goodbye", "working"),
		item(18, "Farewell in dark mode", "done"),
		item(2, "Set up the repository", "done"),
		item(3, "Add the first greeting", "done"),
		item(5, "Greeting in the title", "done"),
	],
	plots: [7, 12, 15, 21, 18],
	runs: {
		7: [
			run(
				3,
				"running",
				[
					{ stage: "setup", agents: [10] },
					{ stage: "verify", agents: [11] },
					{ stage: "implement", agents: [12] },
				],
				{ port: 4731, feedback: ["Keep the old greeting as it is."] },
			),
		],
		12: [run(4, "running", [{ stage: "triage", agents: [14] }])],
		15: [
			run(5, "finished", [
				{ stage: "setup", agents: [15] },
				{ stage: "implement", agents: [16] },
				{ stage: "review", agents: [17, 18, 19] },
				{ stage: "judge", agents: [20] },
				{ stage: "draft-pr", agents: [24] },
				{ stage: "summary", agents: [25] },
			]),
		],
		21: [
			run(6, "paused", [
				{ stage: "setup", agents: [26] },
				{ stage: "implement", agents: [27] },
				{ stage: "review", agents: [21, 22, 23] },
			]),
		],
		36: [run(8, "waiting", [])],
	},
	worktrees: {
		7: { tearingDown: false, waiting: false },
		15: { tearingDown: false, waiting: false },
		21: { tearingDown: false, waiting: false },
		18: { tearingDown: true, waiting: false },
	},
};

const inbox: InboxEntry[] = [
	{
		id: 40,
		kind: "question",
		project: 1,
		workItem: 12,
		run: 4,
		stage: "triage",
		agent: 14,
		createdAt: Date.now() - 600_000,
		title: "Which visitors count as returning?",
		body: "The issue says **returning visitors**. The code knows two kinds.",
		options: [
			{ label: "Signed in before", description: "Anyone with an account" },
			{
				label: "Seen this browser",
				description: "A cookie from an earlier visit, signed in or not",
			},
		],
		multiSelect: false,
	},
	{
		id: 41,
		kind: "notice",
		project: 1,
		workItem: 21,
		run: 6,
		stage: "review",
		agent: 22,
		createdAt: Date.now() - 300_000,
		title: "Run paused: review failed",
		body: "Reviewer 2 ended with no findings file.\n\n```\nerror: could not read /work/widgets/.review/2.json\n```",
		reason: "failed",
		actions: ["retry", "stop"],
	},
	{
		id: 42,
		kind: "reply",
		project: 1,
		workItem: 15,
		run: 5,
		stage: "rework",
		agent: null,
		createdAt: Date.now() - 120_000,
		title: "Proposed reply on src/farewell.ts:9",
		body: "Why does it wave **twice**?",
		url: "https://github.com/acme/widgets/pull/9#discussion_a",
		reply: "It waved once per listener. One listener now, so one wave.",
		mayBePosted: false,
	},
	{
		id: 43,
		kind: "notice",
		project: 2,
		workItem: null,
		run: null,
		stage: null,
		agent: null,
		createdAt: Date.now() - 60_000,
		title: "Poll failed",
		body: "`gh` answered: HTTP 502.",
		reason: "poll-failed",
		actions: ["dismiss"],
	},
];

export const snapshot: Snapshot = {
	farm: {
		projects: [widgets, gadgets, ...more],
		polls: {
			1: poll,
			2: {
				...poll,
				status: "failed",
				workItems: [],
				plots: [],
				runs: {},
				worktrees: {},
			},
			...Object.fromEntries(
				more.map((p) => [
					p.id,
					{ ...poll, workItems: [], plots: [], runs: {}, worktrees: {} },
				]),
			),
		},
		farmhands: {
			limit: 4,
			busy: [
				{
					farmhand: 1,
					project: 1,
					workItem: 7,
					waitingOnDev: false,
					planted: false,
				},
				{
					farmhand: 2,
					project: 1,
					workItem: 12,
					waitingOnDev: true,
					planted: true,
				},
			],
		},
	},
	inbox,
	trackerWrites: true,
	maxFarmhands: 24,
	runDefaults: {
		reviewerCount: 3,
		browserChecks: false,
		judging: { model: "opus", effort: null },
		doing: { model: "sonnet", effort: null },
	},
	tabTitlePrefix: "Agents Farm",
	hideOthers: false,
	filters: {},
};

const longOutput = Array.from(
	{ length: 40 },
	(_, i) => `test farewell::case_${i} ... ok`,
).join("\n");

const events: LoggedEvent[] = [
	{ type: "stage-start" } as const,
	{
		type: "message",
		role: "factory",
		text: "You are the implement agent of a factory run.\nWork item #7: Add a farewell.",
	} as const,
	{
		type: "thinking",
		text: "The footer component renders the greeting. The farewell belongs beside it, behind the same flag.",
	} as const,
	{
		type: "tool-call",
		id: "a",
		name: "Bash",
		input: {
			command: "cargo test farewell",
			description: "Run the farewell tests",
		},
	} as const,
	{ type: "tool-result", id: "a", content: longOutput, error: false } as const,
	{
		type: "message",
		role: "assistant",
		text: "The tests pass. I added `farewell()` to src/farewell.ts and call it from the footer. A_very_long_identifier_without_any_break_that_must_still_wrap_on_a_phone_screen_instead_of_scrolling_sideways.",
	} as const,
	{
		type: "message",
		role: "dev",
		text: "Keep the old greeting as it is.",
	} as const,
	{
		type: "tool-call",
		id: "b",
		name: "Edit",
		input: { file_path: "src/footer.ts" },
	} as const,
	{
		type: "tool-result",
		id: "b",
		content: "error: old_string not found",
		error: true,
	} as const,
	{
		type: "text",
		text: "The footer changed under me, reading it again",
	} as const,
].map((event, line) => ({ line, event }));

const thread = (id: string, line: number, resolved: boolean) => ({
	id,
	url: `https://github.com/acme/widgets/pull/9#discussion_${id}`,
	file: "src/farewell.ts",
	line,
	comments: [
		{ author: "sam", body: "Why does it wave **twice**?" },
		{ author: "me", body: "One listener per mount. Looking." },
	],
	resolved,
	unread: resolved ? 0 : 2,
});

const answers: [RegExp, unknown][] = [
	[/\/transcript$/, { earlier: [], events, lastEventAt: Date.now() - 40_000 }],
	[
		/\/threads$/,
		{
			comments: {
				read: [
					{
						author: "sam",
						body: "Can it also say goodbye in the **title**?",
						format: "markdown",
						url: "https://github.com/acme/widgets/issues/15#issuecomment-1",
					},
				],
			},
			pullRequests: [
				{
					url: "https://github.com/acme/widgets/pull/9",
					read: [
						thread("a", 9, false),
						thread("b", 31, false),
						thread("c", 2, true),
					],
				},
			],
		},
	],
	[
		/\/related$/,
		[
			{
				kind: "Blocked by",
				items: [
					{
						number: 3,
						url: "https://github.com/acme/widgets/issues/3",
						title: "Add the first greeting",
						kind: "Issue",
						state: "closed",
						closed: true,
					},
				],
				unread: 0,
			},
		],
	],
	[
		/\/unsaved$/,
		{
			uncommitted: [" M src/farewell.ts"],
			lost: [],
			commits: ["a1b2c3d fix: wave once"],
		},
	],
	[
		/\/rework$/,
		{
			findings: [
				{
					run: 5,
					number: 1,
					title: "The farewell is not translated",
					file: "src/farewell.ts",
					line: 4,
					body: "Every other string goes through `t()`.",
					score: 70,
					verdict: "confirmed",
					reason: "Below the fix threshold",
				},
			],
			threads: [{ ...thread("a", 9, false), addressed: false }],
		},
	],
];

export function fakeTheFactory() {
	window.fetch = async (input) => {
		const url = String(input);
		const body = answers.find(([route]) => route.test(url))?.[1] ?? {};
		await new Promise((done) => setTimeout(done, 150));
		return new Response(JSON.stringify(body), {
			headers: { "content-type": "application/json" },
		});
	};
}

export const VARIANTS = {
	now: "v1 as it is",
	tabs: "Bottom tab bar",
	sheets: "Farm hero + sheets",
} as const;
export type Variant = keyof typeof VARIANTS;
// The phone layout is decided: the usage prototype sits in it.
export const variant: Variant = "sheets";
document.documentElement.dataset.variant = variant;
