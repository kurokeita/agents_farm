import type { Poll, WorkItem } from "./store";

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
} | null;

export type Rect = { x: number; y: number; w: number; h: number };

// Every size is in art pixels; the canvas shows one art pixel as SCALE CSS pixels.
export const SCALE = 3;
export const SCENE_WIDTH = 440;
export const BARN: Rect = { x: 18, y: 18, w: 70, h: 60 };
export const REST_BED: Rect = { x: 12, y: 100, w: 82, h: 44 };
export const SHED: Rect = { x: 30, y: 168, w: 46, h: 38 };

const PLOTS_PER_ROW = 4;
const PLOT_PITCH = 78;

export function plotAt(index: number): Rect {
	return {
		x: 122 + (index % PLOTS_PER_ROW) * PLOT_PITCH,
		y: 34 + Math.floor(index / PLOTS_PER_ROW) * PLOT_PITCH,
		w: 58,
		h: 28,
	};
}

export function signAt(index: number): Rect {
	const plot = plotAt(index);
	return { x: plot.x - 8, y: plot.y + plot.h + 3, w: 74, h: 23 };
}

export function fieldAt(plotCount: number): Rect {
	const rows = Math.ceil(plotCount / PLOTS_PER_ROW);
	return { x: 108, y: 20, w: 324, h: rows * PLOT_PITCH + 6 };
}

export function sceneHeight(plotCount: number): number {
	const field = fieldAt(plotCount);
	return Math.max(SHED.y + SHED.h, field.y + field.h) + 16;
}

export function buildingAt(x: number, y: number): "warehouse" | "seeds" | null {
	const inside = (r: Rect) =>
		x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
	if (inside(BARN)) return "warehouse";
	if (inside(SHED)) return "seeds";
	return null;
}

const IN_PROGRESS: Partial<
	Record<WorkItem["state"], { step: GrowthStep; label: string }>
> = {
	// With no run, Working proves only that work began, so the crop shows the first working stage.
	working: { step: "verify", label: "Working" },
	drafted: { step: "drafted", label: "Drafted" },
	"ready-for-merge": { step: "ready-for-merge", label: "Ready-for-merge" },
};

export function plotViews(poll: Poll | undefined): PlotView[] {
	return (poll?.plots ?? [null]).map((number) => {
		if (number === null) return null;
		const item = poll?.workItems?.find((w) => w.number === number);
		const growth = item && IN_PROGRESS[item.state];
		if (!growth) {
			return {
				step: null,
				title: `#${number}`,
				state: "Waiting for the tracker",
			};
		}
		return {
			step: growth.step,
			title: `#${number} ${item.title}`,
			state: item.noAgent ? `${growth.label} · no agent` : growth.label,
		};
	});
}

export function signTitle(title: string, width: number): [string, string] {
	if (title.length <= width) return [title, ""];
	const space = title.lastIndexOf(" ", width);
	const end = space > 0 ? space : width;
	const rest = title.slice(end).trim();
	return [
		title.slice(0, end),
		rest.length <= width ? rest : `${rest.slice(0, width - 1)}…`,
	];
}
