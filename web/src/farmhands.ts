import { EXTRAS, FARMHAND_COLORS, HATS, LOOKS, type Pose } from "./farmhandArt";
import {
	BARN,
	BARN_GATE,
	BED_PITCH,
	BEDS_PER_ROW,
	COLUMN_PITCH,
	fieldAt,
	marketAt,
	marketGateAt,
	PLOTS_PER_ROW,
	plotAt,
	restBedAt,
	shedAt,
	shedGateAt,
} from "./scene";
import type { Farmhands } from "./store";

// Times are in seconds. A place is the art pixel between a farmhand's feet.
type Place = { x: number; y: number };
type Leg = { path: Place[]; seconds: number; carrying?: boolean };
type Post = {
	workItem: number;
	plot: number;
	/** Counts the farmhands of one plot, so each has its own place beside it. */
	rank: number;
	waitingOnDev: boolean;
};
type Farmhand = {
	/** The plot it works on, or null when it is in the rest bed or on its way there. */
	post: Post | null;
	/** Has an agent but no plot any more: it walks off and does not show at rest. */
	plotless: boolean;
	legs: Leg[];
	start: number;
};

export type Scene = {
	farmhands: Map<number, Farmhand>;
	plots: number;
	paused: boolean[];
	/**
	 * Plots that are gone from the farm but still shown until a farmhand has destroyed them.
	 * `left` is the part that stands at `starts`. Without a free farmhand, a plot waits.
	 */
	destroying: Destroying[];
	planting: Planting[];
};

/** A seed on its way. The part of the plot that `left` does not cover is built once it `arrives`. */
type Planting = { plot: number; by: number; left: number; arrives: number };

type Destroying = {
	plot: number;
	by: number | null;
	starts: number;
	left: number;
};

export type PlotPhase = "unbuilt" | "unplanted" | "shown" | "gone";

export type FarmFacts = Farmhands & {
	project: number;
	plots: (number | null)[];
	/** By plot, whether its run is paused. No farmhand is there to show it. */
	paused: boolean[];
	fromMarket?: number[];
};

const SPEED = 110;
const LONGEST_LEG = 3;
const DESTROY = 1.2;
const TAKE_SEED = 0.7;
const BUILD = 1;
const PLANT = 0.8;
const BEAT = 5;

// Every upright lane meets this row lane: the barn's path, which runs on above the second row of plots.
const ROW_LANE = BARN_GATE + 4;
const BED_LANE = BARN.x + BARN.w / 2;
const SHED_LANE = 151;
const FIRST_COLUMN_LANE = plotAt(0).x - 11;

// Between 0 and 1, and always the same for the same two numbers.
function noise(a: number, b: number): number {
	const wave = Math.sin(a * 127.1 + b * 311.7 + 370) * 43758.5453;
	return wave - Math.floor(wave);
}

/** The number is the seed, so a farmhand looks the same on every farm and after a restart. */
export function lookOf(farmhand: number) {
	const pick = <T>(from: T[], trait: number) =>
		from[Math.floor(noise(farmhand, trait) * from.length)];
	const hats = Object.keys(HATS);
	return {
		look: pick(Object.keys(LOOKS), 1),
		// 37 shares no factor with 62, so no hat comes back before all of them are worn.
		hat: hats[(farmhand * 37 + 5) % hats.length],
		color: pick(FARMHAND_COLORS, 2),
		trim: pick(FARMHAND_COLORS, 3),
		extra: pick(Object.keys(EXTRAS), 4),
	};
}

export function freeFarmhands({ limit, busy }: Farmhands): number[] {
	const taken = new Set(busy.map((b) => b.farmhand));
	return Array.from({ length: limit }, (_, id) => id)
		.filter((id) => !taken.has(id))
		.slice(0, Math.max(0, limit - busy.length));
}

function bedOf(farmhand: number): Place {
	const { x, y } = restBedAt(0);
	return {
		x: x + 11 + (farmhand % BEDS_PER_ROW) * BED_PITCH,
		y: y + 22 + Math.floor(farmhand / BEDS_PER_ROW) * BED_PITCH,
	};
}

function besidePlot(plot: number, rank: number): Place {
	const { x, y } = plotAt(plot);
	return { x: x - 11, y: y + 8 + (rank % 5) * 10 };
}

function shedDoor(limit: number): Place {
	const { x, w } = shedAt(limit);
	return { x: x + w + 8, y: shedGateAt(limit) + 2 };
}

function marketDoor(limit: number): Place {
	const { x, w } = marketAt(limit);
	return { x: x + w + 8, y: marketGateAt(limit) + 2 };
}

/** The upright lane that a place opens onto. A farmhand in the row lane is already on its way. */
function laneOf({ x, y }: Place, limit: number): number {
	if (y === ROW_LANE) return x;
	if (x >= fieldAt(0, limit).x) {
		const column = Math.floor((x - FIRST_COLUMN_LANE) / COLUMN_PITCH);
		return (
			FIRST_COLUMN_LANE +
			Math.min(Math.max(column, 0), PLOTS_PER_ROW - 1) * COLUMN_PITCH
		);
	}
	const bed = restBedAt(limit);
	return x === SHED_LANE || y > bed.y + bed.h ? SHED_LANE : BED_LANE;
}

function lengthOf(path: Place[]): number {
	return path
		.slice(1)
		.reduce(
			(sum, p, i) => sum + Math.hypot(p.x - path[i].x, p.y - path[i].y),
			0,
		);
}

function walk(from: Place, to: Place, limit: number): Leg {
	const out = laneOf(from, limit);
	const back = laneOf(to, limit);
	const rowLane = [
		{ x: out, y: ROW_LANE },
		{ x: back, y: ROW_LANE },
	];
	const path = [
		from,
		{ x: out, y: from.y },
		...(out === back ? [] : rowLane),
		{ x: back, y: to.y },
		to,
	];
	return { path, seconds: Math.min(lengthOf(path) / SPEED, LONGEST_LEG) };
}

const stay = (at: Place, seconds = 0): Leg => ({ path: [at], seconds });

function along(path: Place[], part: number): Place {
	let left = lengthOf(path) * part;
	for (let i = 1; i < path.length; i++) {
		const [a, b] = [path[i - 1], path[i]];
		const step = lengthOf([a, b]);
		if (left < step) {
			const t = left / step;
			return { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t };
		}
		left -= step;
	}
	return path[path.length - 1];
}

/** Every few seconds a working farmhand moves to another spot around or inside its plot. */
function roam(farmhand: number, plot: number, from: Place, age: number) {
	const { x, y, w, h } = plotAt(plot);
	const spot = (beat: number): Place =>
		beat <= 0
			? from
			: {
					x: x - 11 + noise(farmhand, beat * 2 + 10) * (w + 3),
					y: y + 8 + noise(farmhand, beat * 2 + 11) * (h - 8),
				};
	const beat = Math.floor(age / BEAT);
	const moved = Math.min(1, (age / BEAT - beat) / 0.3);
	return {
		at: along([spot(beat - 1), spot(beat)], moved),
		walking: beat > 0 && moved < 1,
	};
}

export type Shown = Place & {
	id: number;
	pose: Pose | "blink";
	carrying: boolean;
};

function farmhandAt(
	id: number,
	{ post, legs, start }: Farmhand,
	now: number,
): Shown {
	const step: Pose = Math.floor(now * 8) % 2 ? "stepRight" : "stepLeft";
	const flap: Pose = Math.sin(now * 5 + id) > 0 ? "wingsUp" : "working";
	const busy = (now + id) % 4 < 0.15 ? "blink" : flap;
	let age = now - start;
	for (const { path, seconds, carrying = false } of legs) {
		if (age < seconds) {
			const pose = path.length > 1 ? step : busy;
			return { id, ...along(path, age / seconds), pose, carrying };
		}
		age -= seconds;
	}
	const end = legs[legs.length - 1].path.slice(-1)[0];
	const there = { id, ...end, carrying: false };
	if (!post) return { ...there, pose: "resting" };
	if (post.waitingOnDev) return { ...there, pose: "waiting" };
	const { at, walking } = roam(id, post.plot, end, age);
	return { ...there, ...at, pose: walking ? step : busy };
}

const hasArrived = ({ legs, start }: Farmhand, now: number) =>
	now - start >= legs.reduce((sum, leg) => sum + leg.seconds, 0);

export function farmhandsAt({ farmhands }: Scene, now: number): Shown[] {
	return [...farmhands]
		.filter(([, f]) => !(f.plotless && hasArrived(f, now)))
		.map(([id, f]) => farmhandAt(id, f, now));
}

export function plotsWaitingOnDev({ farmhands, paused }: Scene): Set<number> {
	const posts = [...farmhands.values()].flatMap(({ post }) => post ?? []);
	const asking = posts.filter((p) => p.waitingOnDev).map((p) => p.plot);
	return new Set([
		...asking,
		...paused.flatMap((is, plot) => (is ? plot : [])),
	]);
}

const standing = ({ starts, left }: Destroying, now: number) =>
	left - Math.max(0, now - starts) / DESTROY;

const builtAt = ({ arrives, left }: Planting) => arrives + (1 - left) * BUILD;
const plantedAt = (seed: Planting) => builtAt(seed) + PLANT;

export function plotsShown({ plots, destroying }: Scene, now: number): number {
	const still = destroying.filter((d) => standing(d, now) > 0);
	return Math.max(plots, ...still.map((d) => d.plot + 1));
}

export function plotPhases(scene: Scene, now: number): PlotPhase[] {
	return Array.from({ length: plotsShown(scene, now) }, (_, plot) => {
		const seed = scene.planting.find(
			(p) => p.plot === plot && plantedAt(p) > now,
		);
		if (seed) {
			return seed.left < 1 && now < builtAt(seed) ? "unbuilt" : "unplanted";
		}
		if (plot < scene.plots) return "shown";
		const going = scene.destroying.find((d) => d.plot === plot);
		const part = going ? standing(going, now) : 0;
		if (part <= 0) return "gone";
		return part < 1 ? "unbuilt" : "shown";
	});
}

/** Each plot being built, and still there while its seed is planted, or being destroyed. */
export function buildingAt({ planting, destroying }: Scene, now: number) {
	const growing = planting
		.filter((p) => p.left < 1 && now < plantedAt(p))
		.map(({ plot, arrives, left }) => ({
			plot,
			progress: Math.min(1, left + Math.max(0, now - arrives) / BUILD),
		}));
	const shrinking = destroying
		.map((d) => ({ plot: d.plot, progress: standing(d, now) }))
		.filter((d) => d.progress < 1);
	return [...growing, ...shrinking].filter((p) => p.progress > 0);
}

/** Everybody where they belong and nobody walking, as a farm opens. */
function inPlace(scene: Scene, now: number): Scene {
	const farmhands = [...scene.farmhands]
		.filter(([, f]) => !f.plotless)
		.map(([id, f]): [number, Farmhand] => {
			const at = f.post ? besidePlot(f.post.plot, f.post.rank) : bedOf(id);
			return [id, { ...f, legs: [stay(at)], start: now }];
		});
	return {
		...scene,
		farmhands: new Map(farmhands),
		destroying: [],
		planting: [],
	};
}

/** The scene after a snapshot. Without a previous scene, or with reduced motion, nobody walks. */
export function nextScene(
	previous: Scene | null,
	{ project, plots, paused, limit, busy, fromMarket = [] }: FarmFacts,
	now: number,
	reducedMotion = false,
): Scene {
	const farmhands = new Map<number, Farmhand>();
	const before = (id: number) => previous?.farmhands.get(id);
	const placeOf = (id: number): Place => {
		const farmhand = before(id);
		if (!farmhand) return bedOf(id);
		const { x, y } = farmhandAt(id, farmhand, now);
		return { x, y };
	};
	const goHome = (id: number, plotless = false) =>
		farmhands.set(id, {
			post: null,
			plotless,
			legs: [walk(placeOf(id), bedOf(id), limit)],
			start: now,
		});

	const arriving: { id: number; planted: boolean; post: Omit<Post, "rank"> }[] =
		[];
	for (const { farmhand: id, workItem, waitingOnDev, planted, ...b } of busy) {
		if (b.project !== project) continue;
		const plot = plots.indexOf(workItem);
		const known = before(id);
		if (plot < 0) {
			if (known?.post) goHome(id, true);
			else if (known?.plotless) farmhands.set(id, known);
		} else if (known?.post?.workItem !== workItem || known.post.plot !== plot) {
			arriving.push({ id, planted, post: { workItem, plot, waitingOnDev } });
		} else if (known.post.waitingOnDev === waitingOnDev) {
			farmhands.set(id, known);
		} else {
			const next = { ...known, post: { ...known.post, waitingOnDev } };
			const stop = { legs: [stay(placeOf(id))], start: now };
			farmhands.set(id, hasArrived(known, now) ? { ...next, ...stop } : next);
		}
	}
	const phases = previous ? plotPhases(previous, now) : [];
	const partial = previous ? buildingAt(previous, now) : [];
	const partLeft = (plot: number) => {
		const isWhole = phases[plot] === "shown" || phases[plot] === "unplanted";
		if (isWhole) return 1;
		return partial.find((p) => p.plot === plot)?.progress ?? 0;
	};
	const planting = (previous?.planting ?? []).filter(
		(p) =>
			plantedAt(p) > now &&
			farmhands.get(p.by)?.post?.plot === p.plot &&
			!arriving.some((a) => a.id === p.by),
	);
	for (const { id, planted, post } of arriving) {
		const ranks = [...farmhands.values()]
			.filter((f) => f.post?.plot === post.plot)
			.map((f) => f.post?.rank);
		let rank = 0;
		while (ranks.includes(rank)) rank++;
		const from = placeOf(id);
		const goal = besidePlot(post.plot, rank);
		const door = fromMarket.includes(post.workItem)
			? marketDoor(limit)
			: shedDoor(limit);
		let legs = [walk(from, goal, limit)];
		if (planted) {
			const fetch = walk(from, door, limit);
			const bring = { ...walk(door, goal, limit), carrying: true };
			const left = partLeft(post.plot);
			legs = [
				fetch,
				stay(door, TAKE_SEED),
				bring,
				stay(goal, (1 - left) * BUILD),
				{ ...stay(goal, PLANT), carrying: true },
			];
			const arrives = now + fetch.seconds + TAKE_SEED + bring.seconds;
			planting.push({ plot: post.plot, by: id, left, arrives });
		}
		farmhands.set(id, {
			post: { ...post, rank },
			plotless: false,
			legs,
			start: now,
		});
	}

	const leavers = new Map<number, number>();
	const free = freeFarmhands({ limit, busy });
	for (const id of free) {
		const known = before(id);
		if (known?.post) {
			if (hasArrived(known, now)) leavers.set(known.post.plot, id);
			goHome(id);
		} else {
			const asleep = { post: null, legs: [stay(bedOf(id))], start: now };
			farmhands.set(id, { ...(known ?? asleep), plotless: false });
		}
	}

	const destroying: Scene["destroying"] = [];
	for (const d of previous?.destroying ?? []) {
		if (d.by === null || !free.includes(d.by) || standing(d, now) <= 0)
			continue;
		if (d.plot < plots.length) goHome(d.by);
		else destroying.push(d);
	}
	for (let plot = plots.length; plot < phases.length; plot++) {
		const left = partLeft(plot);
		if (left === 0) continue;
		if (destroying.some((d) => d.plot === plot)) continue;
		const idle = free.filter(
			(id) =>
				(before(id)?.post?.plot ?? 0) < plots.length &&
				!destroying.some((d) => d.by === id),
		);
		const rested = idle.find((id) => {
			const farmhand = farmhands.get(id);
			return farmhand && hasArrived(farmhand, now);
		});
		const leaver = leavers.get(plot);
		const by = leaver ?? rested ?? idle[0];
		if (by === undefined) {
			destroying.push({ plot, by: null, starts: Infinity, left });
			continue;
		}
		const from = placeOf(by);
		const spot =
			leaver === undefined
				? besidePlot(plot, 0)
				: { x: laneOf(from, limit), y: from.y };
		const legs = [
			walk(from, spot, limit),
			stay(spot, left * DESTROY),
			walk(spot, bedOf(by), limit),
		];
		farmhands.set(by, { post: null, plotless: false, legs, start: now });
		destroying.push({ plot, by, starts: now + legs[0].seconds, left });
	}
	const scene = {
		farmhands,
		plots: plots.length,
		paused,
		destroying,
		planting,
	};
	return previous && !reducedMotion ? scene : inPlace(scene, now);
}
