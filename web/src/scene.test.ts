import { expect, test } from "vitest";
import { CROPS } from "./cropArt";
import { plotAt, plotViews, SHED, sceneHeight } from "./scene";
import type { WorkItem } from "./store";

function workItem(
	number: number,
	state: WorkItem["state"],
	noAgent = false,
): WorkItem {
	return {
		number,
		title: `Item ${number}`,
		url: "",
		labels: [],
		assignees: [],
		state,
		owner: "mine",
		noAgent,
	};
}

test("each plot shows the growth step and the sign of its own work item", () => {
	const views = plotViews({
		status: "ok",
		plots: [9, null, 4, 7],
		workItems: [
			workItem(4, "drafted"),
			workItem(7, "ready-for-merge"),
			workItem(9, "working", true),
			workItem(12, "new"),
		],
	});
	expect(views).toEqual([
		{ step: "verify", title: "#9 Item 9", state: "Working · no agent" },
		null,
		{ step: "drafted", title: "#4 Item 4", state: "Drafted" },
		{ step: "ready-for-merge", title: "#7 Item 7", state: "Ready-for-merge" },
	]);
});

test("a stored plot shows its number before the first poll returns", () => {
	expect(
		plotViews({ status: "waiting", plots: [null, 41], workItems: null }),
	).toEqual([
		null,
		{ step: null, title: "#41", state: "Waiting for the tracker" },
	]);
});

test("a project with no poll yet shows one empty plot", () => {
	expect(plotViews(undefined)).toEqual([null]);
});

test("four plots to a row, and the scene grows downward", () => {
	const spots = [0, 1, 2, 3, 4].map(plotAt);
	expect(new Set(spots.slice(0, 4).map((p) => p.y)).size).toBe(1);
	expect(spots[4].x).toBe(spots[0].x);
	expect(spots[4].y).toBeGreaterThan(spots[0].y);
	expect(sceneHeight(40)).toBeGreaterThan(plotAt(39).y + plotAt(39).h);
	expect(sceneHeight(1)).toBeGreaterThan(SHED.y + SHED.h);
});

test("all thirteen growth steps have their own drawing", () => {
	const drawings = Object.values(CROPS).map((crop) => JSON.stringify(crop));
	expect(drawings).toHaveLength(13);
	expect(new Set(drawings).size).toBe(13);
});
