import { create } from "zustand";

export type WorktreeEntry = {
	kind: "script" | "skill";
	/** The path of a script is relative to the clone. */
	name: string;
	/** Of a script only. */
	arguments: string;
};

export type Project = {
	id: number;
	name: string;
	tracker: "github" | "azure_devops";
	trackerUrl: string;
	clonePath: string;
	repoUrl: string;
	qualityGateCommands: string[];
	branchNameTemplate: string;
	environmentVariables: { name: string; value: string }[];
	/** Relative to the clone. */
	instructionFiles: string[];
	/** Relative to the clone, whose root is `.`. */
	workingDirectories: string[];
	/** One of them. Null only when there are none. */
	defaultWorkingDirectory: string | null;
	/** Null leaves browser checks off in every run. */
	browserSkill: string | null;
	/** Null gives a run a plain worktree. */
	worktreeSetup: WorktreeEntry | null;
	/** Null removes the worktree, and its branch when no commit is lost. */
	worktreeTeardown: WorktreeEntry | null;
	/** This and the next two are of an Azure DevOps project only. */
	areaPath: string;
	iteration: "current" | "any" | { under: string };
	/** Empty is the default team of the Azure DevOps project. */
	team: string;
};

export type Group = {
	model: "fable" | "opus" | "sonnet" | "haiku";
	/** Null leaves it to the CLI. */
	effort: "low" | "medium" | "high" | "xhigh" | "max" | null;
};

export type RunDefaults = {
	reviewerCount: number;
	browserChecks: boolean;
	judging: Group;
	doing: Group;
};

export type RunSettings = RunDefaults & {
	instructionFiles: string[];
	/** Null is the root of the worktree. */
	startDirectory: string | null;
	addedDirectories: string[];
};

export type Stage =
	| "triage"
	| "setup"
	| "verify"
	| "implement"
	| "browser-check"
	| "simplify"
	| "review"
	| "judge"
	| "fix"
	| "final-browser-check"
	| "draft-pr"
	/** The first Fix of a rework run. */
	| "rework"
	| "push"
	| "summary"
	| "teardown";

export type Run = {
	id: number;
	stage: Stage;
	/** The stages the run has reached, in run order. Only Review can have several agents. */
	stages: { stage: Stage; agents: number[] }[];
	/** 0 leaves Review, Judge and Fix out. */
	reviewers: number;
	browserChecks: boolean;
	rework: boolean;
	/** A waiting run waits for a farmhand. */
	state: "waiting" | "running" | "paused" | "stopped" | "finished";
	/** The dev's Pause or Stop ended an agent, so a paused run goes on with Resume. */
	interrupted: boolean;
	lastEventAt: number | null;
	/** Where the run's app listens, or null when its worktree has no setup or is gone. */
	port: number | null;
	/** What the dev sent and no agent has read, oldest first. */
	feedback: string[];
};

export const isOver = (run: Run) =>
	run.state === "stopped" || run.state === "finished";

export const isWaitingPlant = (run: Run) =>
	run.state === "waiting" && run.stages.length === 0;

/** Work that is only in the worktree or the clone, one line each. */
export type Unsaved = {
	uncommitted: string[];
	/** Commits that go with the worktree. A branch keeps those in `commits`. */
	lost: string[];
	commits: string[];
};

export type TranscriptSize = { runs: number; bytes: number };

export type WorkItem = {
	number: number;
	title: string;
	url: string;
	kind: string;
	/** As the tracker holds it, so never safe to show unsanitized. */
	body: string;
	bodyFormat: "markdown" | "html";
	labels: string[];
	assignees: string[];
	/** On the tracker, whatever its state here is. */
	inProgress: boolean;
	state:
		| "new"
		| "needs-info"
		| "ready-for-agent"
		| "ready-for-human"
		| "triaging"
		| "working"
		| "drafted"
		| "ready-for-merge"
		| "done";
	owner: "mine" | "unassigned" | "other";
	agentActive: boolean;
	pending: boolean;
	/** Null without an open pull request that a run of the factory opened. */
	unresolvedThreads: number | null;
};

export type Poll = {
	status: "waiting" | "failed" | "ok";
	workItems: WorkItem[] | null;
	plots: (number | null)[];
	/** The runs by work item number, newest first. Known before the first poll returns. */
	runs: Record<string, Run[]>;
	/**
	 * The work items that have a worktree of a working run, or a teardown that is not over.
	 * `waiting` is that teardown's wait for a farmhand. `waitsFor` names the projects whose first
	 * good poll an unasked teardown waits for.
	 */
	worktrees: Record<
		string,
		{ tearingDown: boolean; waiting: boolean; waitsFor?: string[] }
	>;
	/** Why the project cannot be removed yet, one line each. */
	removalBlockers: string[];
	/** The project is being polled now, on its timer or for a press of Refresh. */
	reading: boolean;
};

export type BusyFarmhand = {
	farmhand: number;
	project: number;
	workItem: number;
	/** Its agent has an open Question. */
	waitingOnDev: boolean;
	/** The first agent of a run that Plant started, so it fetches the seed on its way. */
	planted: boolean;
};

export type Farmhands = { limit: number; busy: BusyFarmhand[] };

type EntryBase = {
	id: number;
	project: number;
	/** Null for a Notice about the project itself, as are the run, its stage and its agent. */
	workItem: number | null;
	run: number | null;
	stage: string | null;
	agent: number | null;
	createdAt: number;
	title: string;
	/** Markdown from the agent or a CLI, so never safe to show unsanitized. */
	body: string;
};

export type QuestionEntry = EntryBase & {
	kind: "question";
	options: { label: string; description: string }[];
	multiSelect: boolean;
};

export type RunCommand = "pause" | "stop" | "retry" | "continue" | "setup";

export type NoticeEntry = EntryBase & {
	kind: "notice";
	reason: string;
	actions: (RunCommand | "dismiss" | "teardown")[];
};

export type ReplyEntry = EntryBase & {
	kind: "reply";
	/** Of the review thread, whose first comment is the `body`. */
	url: string;
	reply: string;
	/** A post failed or the factory ended during it, so the thread can have it already. */
	mayBePosted: boolean;
};

export type InboxEntry = QuestionEntry | NoticeEntry | ReplyEntry;

export type Snapshot = {
	farm: {
		projects: Project[];
		polls: Record<string, Poll>;
		farmhands: Farmhands;
	};
	/** The oldest first. */
	inbox: InboxEntry[];
	trackerWrites: boolean;
	maxFarmhands: number;
	runDefaults: RunDefaults;
	tabTitlePrefix: string;
	hideOthers: boolean;
	/** The saved ones, by project. */
	filters: Record<string, Partial<Record<FilteredPanel, Filter>>>;
};

export type FilteredPanel = "seed-bag" | "warehouse";

export type Filter = {
	tags: string[];
	match: "or" | "and";
	/** Any part of the work item id. */
	id: string;
};

export type Draft = { chosen: string[]; text: string };

export type PaneTab = "overview" | "transcript" | "inbox" | "threads";

type FarmState = Snapshot & {
	live: boolean;
	path: string;
	paneTab: PaneTab;
	/** Unsent answers by inbox entry, so they outlive the panel or tab they were made in. */
	drafts: Record<number, Draft>;
	/** Unsent feedback by run, so it outlives the detail pane. */
	feedbackDrafts: Record<number, string>;
	/** Shown until they are saved, so a snapshot in between undoes none. By `project/panel`. */
	unsavedFilters: Record<string, UnsavedFilter | undefined>;
};

export type UnsavedFilter = { filter: Filter; error?: string };

export const useFarm = create<FarmState>(() => ({
	farm: { projects: [], polls: {}, farmhands: { limit: 0, busy: [] } },
	inbox: [],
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
	live: false,
	path: location.pathname,
	paneTab: "overview",
	drafts: {},
	feedbackDrafts: {},
	unsavedFilters: {},
}));

export const saveDraft = (entry: number, draft: Draft) =>
	useFarm.setState((s) => ({ drafts: { ...s.drafts, [entry]: draft } }));

export const saveFeedbackDraft = (run: number, text: string) =>
	useFarm.setState((s) => ({
		feedbackDrafts: { ...s.feedbackDrafts, [run]: text },
	}));

export function navigate(path: string, paneTab?: PaneTab) {
	if (path !== useFarm.getState().path) {
		history.pushState(null, "", path);
		useFarm.setState({ path, paneTab: "overview" });
	}
	if (paneTab) useFarm.setState({ paneTab });
}

// The address names the open project, so a reload or a copied link opens the same one.
useFarm.subscribe((state) => {
	const active = activeProject(state);
	if (active && route(state.path).project !== active.id) {
		const path = `/projects/${active.id}`;
		history.replaceState(null, "", path);
		useFarm.setState({ path });
	}
});

export function upsertProject(project: Project) {
	useFarm.setState((s) => {
		const others = s.farm.projects.filter((p) => p.id !== project.id);
		const projects = [...others, project].sort((a, b) => a.id - b.id);
		return { farm: { ...s.farm, projects } };
	});
}

function route(path: string) {
	const match = /^\/projects\/(\d+)(?:\/work-items\/(\d+))?$/.exec(path);
	return { project: Number(match?.[1]), workItem: Number(match?.[2]) };
}

export function activeProject({ farm, path }: FarmState): Project | undefined {
	const id = route(path).project;
	return farm.projects.find((p) => p.id === id) ?? farm.projects[0];
}

export function workItemInPane(state: FarmState): number | undefined {
	const { project, workItem } = route(state.path);
	return activeProject(state)?.id === project && workItem
		? workItem
		: undefined;
}

export async function request<T>(
	url: string,
	method?: "POST" | "PUT",
	data?: object,
): Promise<{ body?: T; error?: string; status?: number }> {
	try {
		const res = await fetch(
			url,
			method && {
				method,
				headers: { "content-type": "application/json" },
				body: JSON.stringify(data),
			},
		);
		const body = await res.json();
		return res.ok ? { body } : { error: body.error, status: res.status };
	} catch {
		return { error: "Could not reach the factory." };
	}
}

export type StartCommand = "triage" | "work";

/** The texts in it are other people's or an agent's, so never safe to show unsanitized. */
export type LeftToFix = {
	findings: {
		run: number;
		number: number;
		title: string;
		file: string;
		line: number | null;
		body: string;
		score: number;
		verdict: "confirmed" | "refuted" | "unchecked";
		/** Why the run did not fix it. */
		reason: string;
	}[];
	/** An addressed one has a pushed fix of a rework run, but nobody has resolved it. */
	threads: (ReviewThread & { addressed: boolean })[];
};

export type ReviewThread = {
	id: string;
	url: string;
	/** Null for one on the whole pull request. */
	file: string | null;
	line: number | null;
	comments: { author: string; body: string }[];
};

/** Either what was read or why it could not be. */
export type Part<T> = { read?: T[]; error?: string };

/** The texts in it are other people's, so never safe to show unsanitized. */
export type ThreadsOfItem = {
	comments: Part<{
		author: string;
		body: string;
		format: WorkItem["bodyFormat"];
		url: string;
	}>;
	/** `unread` is how many more comments the tracker has. */
	pullRequests: ({ url: string } & Part<
		ReviewThread & { resolved: boolean; unread: number }
	>)[];
};

/** Null is what the tracker does not tell. */
export type RelatedItem = {
	number: number;
	url: string;
	title: string | null;
	kind: string | null;
	state: string | null;
	closed: boolean;
};

/** `unread` is how many more the tracker has. */
export type RelatedOfKind = {
	kind: string;
	items: RelatedItem[];
	unread: number;
};

export type ReworkRow =
	{ finding: { run: number; number: number } } | { thread: { id: string } };

export type Rework = {
	settings: RunSettings;
	rows: (ReworkRow & { instruction: string; details: boolean })[];
	instructions: string;
};

export type MoveAction =
	| "ready-for-agent"
	| "ready-for-human"
	| "new"
	| "publish"
	| "unpublish"
	| "send-back";

export async function postCommand(
	projectId: number | undefined,
	number: number,
	command:
		| StartCommand
		| "rework"
		| "refresh"
		| "move"
		| "teardown"
		| "delete-transcripts",
	data: RunSettings | Rework | { action?: MoveAction } = {},
) {
	const url = `/api/projects/${projectId}/work-items/${number}/${command}`;
	return (await request(url, "POST", data)).error;
}

export const commandRun = async (
	run: number,
	command: RunCommand,
	data: { note?: string },
) => (await request(`/api/runs/${run}/${command}`, "POST", data)).error;

export const sendFeedback = async (run: number, text: string, now: boolean) =>
	(await request(`/api/runs/${run}/feedback`, "POST", { text, now })).error;

export const answerQuestion = async (entry: number, answers: string[]) =>
	(await request(`/api/inbox/${entry}/answer`, "POST", { answers })).error;

export const dismissNotice = async (entry: number) =>
	(await request(`/api/inbox/${entry}/dismiss`, "POST", {})).error;

export const postReply = async (entry: number, reply: string) =>
	(await request(`/api/inbox/${entry}/post`, "POST", { reply })).error;

export const skipReply = async (entry: number) =>
	(await request(`/api/inbox/${entry}/skip`, "POST", {})).error;
