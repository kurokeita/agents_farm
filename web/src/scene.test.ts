import { expect, test } from "vitest";
import { CROPS } from "./cropArt";
import {
	BARN,
	buildingAt,
	plotAt,
	plotViews,
	REST_BED,
	SHED,
	sceneHeight,
	signTitle,
} from "./scene";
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

test("the barn opens the warehouse and the shed opens the seed bag", () => {
	const center = (b: { x: number; y: number; w: number; h: number }) =>
		buildingAt(b.x + b.w / 2, b.y + b.h / 2);
	expect(center(BARN)).toBe("warehouse");
	expect(center(SHED)).toBe("seeds");
	expect(center(REST_BED)).toBeNull();
	expect(center(plotAt(0))).toBeNull();
});

test("all thirteen growth steps have their own drawing", () => {
	const drawings = Object.values(CROPS).map((crop) => JSON.stringify(crop));
	expect(drawings).toHaveLength(13);
	expect(new Set(drawings).size).toBe(13);
});

test("a sign title wraps on a word and cuts what does not fit two lines", () => {
	expect(signTitle("#1 Short", 12)).toEqual(["#1 Short", ""]);
	expect(signTitle("#1 Add the barn door", 12)).toEqual([
		"#1 Add the",
		"barn door",
	]);
	expect(signTitle("#1 Add the barn door and roof", 12)).toEqual([
		"#1 Add the",
		"barn door a…",
	]);
	expect(signTitle("Donaudampfschifffahrt", 12)).toEqual([
		"Donaudampfsc",
		"hifffahrt",
	]);
});
