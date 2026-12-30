import { isOver, type Poll, type Run, type WorkItem } from "./store";

export type GrowthStep =
	| "triage"
	| "verify"
	| "implement"
	| "browser-check"
	| "simplify"
	| "review"
	| "judge"
	| "fix"
	| "final-browser-check"
	| "draft-pr"
	| "summary"
	| "drafted"
	| "ready-for-merge";

export type PlotView = {
	step: GrowthStep | null;
	title: string;
	state: string;
	faded: boolean;
	waitingOnDev: boolean;
} | null;

export type Rect = { x: number; y: number; w: number; h: number };

// Every size is in art pixels, one canvas pixel each. `.world` in pixel.css repeats SCENE_WIDTH.
export const SCENE_WIDTH = 540;
export const BARN: Rect = { x: 46, y: 34, w: 68, h: 58 };

export const BEDS_PER_ROW = 6;
export const BED_PITCH = 20;
export const PLOTS_PER_ROW = 4;
const ROW_PITCH = 68;
export const COLUMN_PITCH = 88;
const FIELD_Y = 26;
const FIELD_MARGIN = 10;

export function restBedAt(limit: number): Rect {
	const rows = Math.max(2, Math.ceil(limit / BEDS_PER_ROW));
	return { x: 20, y: 130, w: 122, h: rows * BED_PITCH + 12 };
}

export function pondAt(limit: number): Rect {
	const bed = restBedAt(limit);
	return { x: 44, y: bed.y + bed.h + 29, w: 72, h: 30 };
}

export function shedAt(limit: number): Rect {
	const pond = pondAt(limit);
	return { x: 56, y: pond.y + pond.h + 27, w: 48, h: 36 };
}

// PROTOTYPE: the Market, a stall under the seed bag's shed.
export function marketAt(limit: number): Rect {
	const shed = shedAt(limit);
	return { x: 52, y: shed.y + shed.h + 32, w: 56, h: 30 };
}

export const BARN_GATE = BARN.y + BARN.h + 10;
export const shedGateAt = (limit: number) => shedAt(limit).y + 24;
export const marketGateAt = (limit: number) => marketAt(limit).y + 20;

export function plotAt(index: number): Rect {
	return {
		x: 182 + (index % PLOTS_PER_ROW) * COLUMN_PITCH,
		y: 48 + Math.floor(index / PLOTS_PER_ROW) * ROW_PITCH,
		w: 56,
		h: 30,
	};
}

export function plotWithSignAt(index: number): Rect {
	const plot = plotAt(index);
	return { x: plot.x - 18, y: plot.y, w: 78, h: plot.h + 20 };
}

export function fieldAt(plotCount: number, limit: number): Rect {
	const shed = marketAt(limit);
	// The field reaches down past the market, so every path always leads into it.
	const besideShed = shed.y + shed.h - FIELD_Y - FIELD_MARGIN;
	const rows = Math.max(
		Math.ceil(besideShed / ROW_PITCH),
		Math.ceil(plotCount / PLOTS_PER_ROW),
	);
	return {
		x: 160,
		y: FIELD_Y,
		w: PLOTS_PER_ROW * COLUMN_PITCH + FIELD_MARGIN,
		h: rows * ROW_PITCH + FIELD_MARGIN,
	};
}

export function sceneHeight(plotCount: number, limit: number): number {
	const field = fieldAt(plotCount, limit);
	return field.y + field.h + 40;
}

const IN_PROGRESS: Partial<
	Record<WorkItem["state"], { step: GrowthStep; label: string }>
> = {
	triaging: { step: "triage", label: "Triaging" },
	// With no run, Working proves only that work began, so the crop shows the first working stage.
	working: { step: "verify", label: "Working" },
	drafted: { step: "drafted", label: "Drafted" },
	"ready-for-merge": { step: "ready-for-merge", label: "Ready-for-merge" },
};

/** Undefined where the crop shows the step of the local state. */
function stepOf(stage: Run["stage"] | undefined): GrowthStep | undefined {
	switch (stage) {
		case "setup":
		case "teardown":
			return undefined;
		case "rework":
			return "fix";
		case "push":
			return "draft-pr";
		default:
			return stage;
	}
}

export const isPaused = (poll: Poll | undefined, number: number) =>
	poll?.runs[number]?.some((r) => r.state === "paused") ?? false;

function signText(
	item: WorkItem,
	label: string,
	run: Run | undefined,
	waitingOnDev: boolean,
) {
	if (item.pending) return "Writing to tracker…";
	if (run?.state === "paused") return `${label} · paused`;
	if (waitingOnDev) return `${label} · waiting on you`;
	if (run?.state === "waiting") return `${label} · waiting for a farmhand`;
	if (item.agentActive) return `${label} · agent active`;
	if (item.owner === "other") return `${label} · read-only`;
	if (item.unresolvedThreads)
		return `${label} · ${item.unresolvedThreads} unresolved`;
	return item.state === "working" ? `${label} · no agent` : label;
}

/** `itemsWaitingOnDev` holds work item numbers, and null for what is about no work item. */
export function plotViews(
	poll: Poll | undefined,
	itemsWaitingOnDev: (number | null)[],
): PlotView[] {
	return (poll?.plots ?? [null]).map((number) => {
		if (number === null) return null;
		const paused = isPaused(poll, number);
		const run = poll?.runs[number]?.find((r) => !isOver(r));
		const waitingOnDev =
			paused ||
			(run?.state !== "waiting" && itemsWaitingOnDev.includes(number));
		const item = poll?.workItems?.find((w) => w.number === number);
		const growth = item && IN_PROGRESS[item.state];
		const worktree = poll?.worktrees[number];
		const readOnly = item?.owner === "other";
		if (
			item &&
			!growth &&
			!item.pending &&
			(worktree?.tearingDown || readOnly)
		) {
			let state = "Read-only";
			if (worktree?.tearingDown)
				state = worktree.waiting
					? "Teardown waits for a farmhand"
					: "Being torn down";
			return {
				step: null,
				title: `#${number} ${item.title}`,
				state: waitingOnDev ? `${state} · waiting on you` : state,
				faded: false,
				waitingOnDev,
			};
		}
		if (!growth) {
			return {
				step: null,
				title: `#${number}`,
				state: item?.pending
					? "Writing to tracker…"
					: "Waiting for the tracker",
				faded: false,
				waitingOnDev,
			};
		}
		return {
			step: stepOf(run?.stage) ?? growth.step,
			title: `#${number} ${item.title}`,
			state: signText(item, growth.label, run, waitingOnDev),
			faded: item.pending,
			waitingOnDev,
		};
	});
}
