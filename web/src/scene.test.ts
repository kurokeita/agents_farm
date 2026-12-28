import { expect, test } from "vitest";
import { CROPS } from "./cropArt";
import { item } from "./fixtures";
import {
	fieldAt,
	plotAt,
	plotViews,
	pondAt,
	restBedAt,
	sceneHeight,
	shedAt,
} from "./scene";
import type { Run, WorkItem } from "./store";

const workItem = (number: number, state: WorkItem["state"]) =>
	item({ number, title: `Item ${number}`, state, owner: "mine" });

test("a triage run shows the triage crop, pending until its writes are through", () => {
	const triaging = workItem(5, "triaging");
	const views = plotViews(
		{
			status: "ok",
			plots: [5, 6, 8],
			runs: {},
			worktrees: {},
			removalBlockers: [],
			reading: false,
			workItems: [
				{ ...triaging, agentActive: true },
				{ ...triaging, number: 6, pending: true },
				{ ...triaging, number: 8, agentActive: true },
			],
		},
		[8],
	);
	expect(views).toEqual([
		{
			step: "triage",
			title: "#5 Item 5",
			state: "Triaging · agent active",
			faded: false,
			waitingOnDev: false,
		},
		{
			step: "triage",
			title: "#6 Item 5",
			state: "Writing to tracker…",
			faded: true,
			waitingOnDev: false,
		},
		{
			step: "triage",
			title: "#8 Item 5",
			state: "Triaging · waiting on you",
			faded: false,
			waitingOnDev: true,
		},
	]);
});

test("a work item on its way back to the bag keeps its plot until its writes are through", () => {
	const views = plotViews(
		{
			status: "ok",
			plots: [5],
			runs: {},
			worktrees: {},
			removalBlockers: [],
			reading: false,
			workItems: [{ ...workItem(5, "new"), pending: true }],
		},
		[],
	);
	expect(views).toEqual([
		{
			step: null,
			title: "#5",
			state: "Writing to tracker…",
			faded: false,
			waitingOnDev: false,
		},
	]);
});

test("the sign of a seed that is torn down says whether the teardown waits or runs", () => {
	const views = plotViews(
		{
			status: "ok",
			plots: [5, 6, 7],
			runs: {},
			worktrees: {
				"5": { tearingDown: true, waiting: true },
				"6": { tearingDown: true, waiting: false },
				"7": { tearingDown: true, waiting: false },
			},
			removalBlockers: [],
			reading: false,
			workItems: [
				workItem(5, "new"),
				workItem(6, "needs-info"),
				workItem(7, "new"),
			],
		},
		[7],
	);
	expect(views).toMatchObject([
		{ title: "#5 Item 5", state: "Teardown waits for a farmhand" },
		{ title: "#6 Item 6", state: "Being torn down" },
		{ state: "Being torn down · waiting on you", waitingOnDev: true },
	]);
});

test("the plot of a work item that someone else took says that it is read-only", () => {
	const idle = { tearingDown: false, waiting: false };
	const theirs = (number: number, state: WorkItem["state"]) => ({
		...workItem(number, state),
		owner: "other" as const,
	});
	const views = plotViews(
		{
			status: "ok",
			plots: [5, 6, 7],
			runs: {},
			worktrees: { "5": idle, "6": idle, "7": { ...idle, tearingDown: true } },
			removalBlockers: [],
			reading: false,
			workItems: [
				theirs(5, "working"),
				theirs(6, "needs-info"),
				theirs(7, "new"),
			],
		},
		[],
	);
	expect(views).toMatchObject([
		{ step: "verify", title: "#5 Item 5", state: "Working · read-only" },
		{ step: null, title: "#6 Item 6", state: "Read-only" },
		{ step: null, title: "#7 Item 7", state: "Being torn down" },
	]);
});

test("each plot shows the growth step and the sign of its own work item", () => {
	const views = plotViews(
		{
			status: "ok",
			plots: [9, null, 4, 7],
			runs: {},
			worktrees: {},
			removalBlockers: [],
			reading: false,
			workItems: [
				workItem(4, "drafted"),
				workItem(7, "ready-for-merge"),
				workItem(9, "working"),
				workItem(12, "new"),
			],
		},
		[],
	);
	expect(views).toMatchObject([
		{ step: "verify", title: "#9 Item 9", state: "Working · no agent" },
		null,
		{ step: "drafted", title: "#4 Item 4", state: "Drafted" },
		{ step: "ready-for-merge", title: "#7 Item 7", state: "Ready-for-merge" },
	]);
});

test("the sign counts the unresolved threads unless a run has something to say", () => {
	const drafted = { ...workItem(4, "drafted"), unresolvedThreads: 2 };
	const merging = { ...workItem(7, "ready-for-merge"), unresolvedThreads: 0 };
	const views = plotViews(
		{
			status: "failed",
			plots: [4, 5, 7],
			runs: {},
			worktrees: {},
			removalBlockers: [],
			reading: false,
			workItems: [drafted, { ...drafted, number: 5 }, merging],
		},
		[5],
	);
	expect(views).toMatchObject([
		{ state: "Drafted · 2 unresolved" },
		{ state: "Drafted · waiting on you" },
		{ state: "Ready-for-merge" },
	]);
});

test("an unfinished run's stage sets the crop, and the sign still shows the state", () => {
	const run = (stage: Run["stage"], state: Run["state"]): Run => ({
		id: 3,
		stage,
		stages: [{ stage, agents: [5] }],
		reviewers: 3,
		browserChecks: false,
		rework: false,
		state,
		interrupted: false,
		lastEventAt: null,
		port: null,
		feedback: [],
	});
	const views = plotViews(
		{
			status: "ok",
			plots: [4, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18],
			worktrees: {},
			removalBlockers: [],
			reading: false,
			runs: {
				"11": [run("review", "running")],
				"12": [run("judge", "running")],
				"13": [run("fix", "running")],
				"14": [run("judge", "waiting")],
				"15": [run("browser-check", "running")],
				"16": [run("final-browser-check", "running")],
				"17": [run("rework", "waiting")],
				"18": [run("push", "running")],
				"4": [run("summary", "running"), run("triage", "finished")],
				"7": [run("simplify", "paused")],
				"8": [run("draft-pr", "stopped")],
				"9": [run("setup", "running")],
				"10": [run("teardown", "running")],
			},
			workItems: [
				workItem(4, "drafted"),
				workItem(7, "working"),
				workItem(8, "working"),
				workItem(9, "working"),
				workItem(10, "drafted"),
				workItem(11, "working"),
				workItem(12, "working"),
				workItem(13, "working"),
				workItem(14, "working"),
				workItem(15, "working"),
				workItem(16, "working"),
				workItem(17, "drafted"),
				workItem(18, "ready-for-merge"),
			],
		},
		// The Notice of a failed run stays open while its Retry stage waits.
		[14],
	);
	expect(views).toMatchObject([
		{ step: "summary", state: "Drafted" },
		{ step: "simplify", state: "Working · paused", waitingOnDev: true },
		{ step: "verify", state: "Working · no agent" },
		{ step: "verify", state: "Working · no agent" },
		{ step: "drafted", state: "Drafted" },
		{ step: "review" },
		{ step: "judge" },
		{ step: "fix" },
		{
			step: "judge",
			state: "Working · waiting for a farmhand",
			waitingOnDev: false,
		},
		{ step: "browser-check" },
		{ step: "final-browser-check" },
		{ step: "fix", state: "Drafted · waiting for a farmhand" },
		{ step: "draft-pr", state: "Ready-for-merge" },
	]);
});

test("a stored plot shows its number before the first poll returns", () => {
	expect(
		plotViews(
			{
				status: "waiting",
				plots: [null, 41],
				workItems: null,
				runs: {},
				worktrees: {},
				removalBlockers: [],
				reading: true,
			},
			[],
		),
	).toMatchObject([
		null,
		{ step: null, title: "#41", state: "Waiting for the tracker" },
	]);
});

test("a project with no poll yet shows one empty plot", () => {
	expect(plotViews(undefined, [])).toEqual([null]);
});

test("four plots to a row, and the scene grows downward", () => {
	const spots = [0, 1, 2, 3, 4].map(plotAt);
	expect(new Set(spots.slice(0, 4).map((p) => p.y)).size).toBe(1);
	expect(spots[4].x).toBe(spots[0].x);
	expect(spots[4].y).toBeGreaterThan(spots[0].y);
	expect(sceneHeight(40, 12)).toBeGreaterThan(plotAt(39).y + plotAt(39).h);
});

test("the rest bed wraps into more rows and pushes the pond and the shed down", () => {
	expect(restBedAt(12).h).toBe(restBedAt(1).h);
	for (const limit of [12, 13, 30, 62]) {
		const bed = restBedAt(limit);
		const pond = pondAt(limit);
		const shed = shedAt(limit);
		expect(bed.h).toBeGreaterThanOrEqual(Math.ceil(limit / 6) * 20);
		expect(pond.y).toBeGreaterThan(bed.y + bed.h);
		expect(shed.y).toBeGreaterThan(pond.y + pond.h);
		const field = fieldAt(1, limit);
		expect(field.y + field.h).toBeGreaterThan(shed.y + shed.h);
		expect(sceneHeight(1, limit)).toBeGreaterThan(field.y + field.h);
	}
});

test("all thirteen growth steps have their own drawing", () => {
	const drawings = Object.values(CROPS).map((crop) => JSON.stringify(crop));
	expect(drawings).toHaveLength(13);
	expect(new Set(drawings).size).toBe(13);
});
