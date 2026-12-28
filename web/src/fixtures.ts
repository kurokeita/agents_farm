import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { expect } from "vitest";
import {
	type NoticeEntry,
	type Poll,
	type Project,
	type ReplyEntry,
	type Run,
	type RunDefaults,
	type RunSettings,
	useFarm,
	type WorkItem,
} from "./store";

export const widgets: Project = {
	id: 1,
	name: "Widgets",
	tracker: "github",
	trackerUrl: "https://github.com/acme/widgets",
	clonePath: "/work/widgets",
	repoUrl: "https://github.com/acme/widgets.git",
	qualityGateCommands: [],
	branchNameTemplate: "{kind}/{id}-{slug}",
	environmentVariables: [],
	instructionFiles: [],
	workingDirectories: [],
	defaultWorkingDirectory: null,
	browserSkill: null,
	worktreeSetup: null,
	worktreeTeardown: null,
	areaPath: "",
	iteration: "current",
	team: "",
};
export const gadgets: Project = { ...widgets, id: 2, name: "Gadgets" };

export const runDefaults: RunDefaults = {
	reviewerCount: 3,
	browserChecks: false,
	judging: { model: "opus", effort: null },
	doing: { model: "sonnet", effort: null },
};
export const runSettings: RunSettings = {
	...runDefaults,
	instructionFiles: [],
	startDirectory: null,
	addedDirectories: [],
};

export const running: Run = {
	id: 3,
	stage: "triage",
	stages: [{ stage: "triage", agents: [5] }],
	reviewers: 0,
	browserChecks: false,
	rework: false,
	state: "running",
	interrupted: false,
	lastEventAt: null,
	port: null,
	feedback: [],
};

export const pausedNotice: NoticeEntry = {
	id: 5,
	kind: "notice",
	project: 1,
	workItem: 7,
	run: 3,
	stage: "triage",
	agent: 4,
	createdAt: 2,
	title: "Run paused: triage failed",
	body: "No access to the **logs**.",
	reason: "failed",
	actions: ["retry", "stop"],
};

export const proposedReply: ReplyEntry = {
	id: 8,
	kind: "reply",
	project: 1,
	workItem: 7,
	run: 3,
	stage: "rework",
	agent: null,
	createdAt: 3,
	title: "Proposed reply on src/farewell.ts:9",
	body: "Say it **twice**.",
	url: "https://github.com/acme/widgets/pull/9#discussion_a",
	reply: "It says it twice now.",
	mayBePosted: false,
};

export const pollBrings = (changes: Partial<Poll>) =>
	act(() =>
		useFarm.setState((s) => ({
			farm: {
				...s.farm,
				polls: { "1": { ...s.farm.polls["1"], ...changes } },
			},
		})),
	);

export async function choose(label: string, option: string) {
	fireEvent.click(screen.getByRole("combobox", { name: label }));
	const chosen = await screen.findByRole("option", { name: option });
	fireEvent.pointerDown(chosen);
	fireEvent.click(chosen);
	await waitFor(() => expect(screen.queryAllByRole("option")).toEqual([]));
}

export const jsonPost = {
	method: "POST",
	headers: { "content-type": "application/json" },
	body: "{}",
};

export function item({
	number = 7,
	...changes
}: Partial<WorkItem> = {}): WorkItem {
	return {
		number,
		title: "Add a farewell",
		url: `https://github.com/acme/widgets/issues/${number}`,
		kind: "Issue",
		body: "",
		bodyFormat: "markdown",
		labels: [],
		assignees: [],
		inProgress: false,
		state: "new",
		owner: "unassigned",
		agentActive: false,
		pending: false,
		unresolvedThreads: null,
		...changes,
	};
}
