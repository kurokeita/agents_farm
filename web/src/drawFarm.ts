import { CROP_COLORS, CROPS } from "./cropArt";
import {
	BARN,
	BARN_GATE,
	fieldAt,
	marketAt,
	marketGateAt,
	type PlotView,
	plotAt,
	pondAt,
	type Rect,
	restBedAt,
	SCENE_WIDTH,
	sceneHeight,
	shedAt,
	shedGateAt,
} from "./scene";

export type Pen = CanvasRenderingContext2D;

export const SHADOW = "rgba(20,32,10,.35)";
const TRIM = "#f3ead8";
const POST = "#3a2616";
const RAIL = "#6f4c2c";
const DARK = "#2d1a10";
const STRAW = "#e0b64e";
const LEAF_DARK = "#1f4d1d";

export function box(
	g: Pen,
	x: number,
	y: number,
	w: number,
	h: number,
	color: string,
) {
	g.fillStyle = color;
	g.fillRect(Math.round(x), Math.round(y), Math.round(w), Math.round(h));
}

function oval(
	g: Pen,
	cx: number,
	cy: number,
	rx: number,
	ry: number,
	color: string,
) {
	for (let y = -ry; y <= ry; y++) {
		const half = Math.round(rx * Math.sqrt(Math.max(0, 1 - (y / ry) ** 2)));
		box(g, cx - half, cy + y, half * 2, 1, color);
	}
}

// Seeded, so the scene looks the same on every redraw.
function randomFrom(seed: number) {
	let state = seed;
	return () => {
		state = (state * 48271) % 2147483647;
		return state / 2147483647;
	};
}

function speckle(
	g: Pen,
	{ x, y, w, h }: Rect,
	size: number,
	spacing: number,
	colors: string[],
) {
	const random = randomFrom(x * 31 + y + 7);
	for (let i = 0; i < (w * h) / spacing; i++) {
		const color = colors[i % colors.length];
		box(g, x + random() * (w - size), y + random() * (h - 1), size, 1, color);
	}
}

function planks(g: Pen, { x, y, w, h }: Rect, colors: string[]) {
	for (let i = 0; i * 4 < w; i++) {
		box(g, x + i * 4, y, Math.min(4, w - i * 4), h, colors[i % 2]);
	}
}

function drawMeadow(g: Pen, height: number) {
	const meadow = { x: 0, y: 0, w: SCENE_WIDTH, h: height };
	box(g, 0, 0, SCENE_WIDTH, height, "#5d8c38");
	speckle(g, meadow, 1, 20, ["#527d31", "#6a9a41", "#74a849", "#4b732d"]);
	speckle(g, meadow, 2, 42, ["#6a9a41", "#527d31", "#74a849", "#4b732d"]);
	const random = randomFrom(5);
	const petals = ["#f4f1e8", "#f5c542", "#f59cc0", "#b9d9ff"];
	for (let i = 0; i < 110; i++) {
		const x = random() * SCENE_WIDTH;
		const y = random() * height;
		box(g, x, y, 1, 2, "#3f7a2a");
		box(g, x, y - 1, 1, 1, petals[i % 4]);
	}
}

function drawTree(g: Pen, x: number, y: number, r: number) {
	oval(g, x + 2, y + r, r + 1, 3, SHADOW);
	box(g, x - 2, y + r - 6, 4, 7, "#4a3222");
	const crown = [
		[0, 0, 1],
		[-0.5, 0.1, 0.65],
		[0.5, 0.1, 0.65],
		[0, -0.5, 0.65],
	];
	const light = [
		[-0.15, -0.2, 0.7],
		[-0.55, 0, 0.4],
		[0.4, -0.1, 0.4],
	];
	const leaves = (puffs: number[][], grow: number, color: string) => {
		for (const [dx, dy, size] of puffs) {
			const radius = r * size + grow;
			oval(g, x + dx * r, y + dy * r, radius, radius, color);
		}
	};
	leaves(crown, 1, LEAF_DARK);
	leaves(crown, 0, "#2f6b27");
	leaves(light, 0, "#3f8a31");
	oval(g, x - r * 0.3, y - r * 0.45, r * 0.3, r * 0.25, "#5aa63f");
}

function drawForest(g: Pen, height: number) {
	const random = randomFrom(11);
	const trees: Rect[] = [];
	const plant = (x: number, y: number) => {
		const r = Math.round(9 + random() * 3);
		trees.push({ x: Math.round(x), y: Math.round(y), w: r, h: r });
	};
	for (let x = 4; x < SCENE_WIDTH; x += 15) {
		plant(x + random() * 6, 6 + random() * 5);
		plant(x + random() * 6, height - 8 - random() * 5);
	}
	for (let y = 22; y < height - 16; y += 16) {
		plant(5 + random() * 5, y + random() * 5);
		plant(SCENE_WIDTH - 6 - random() * 5, y + random() * 5);
	}
	trees.sort((a, b) => a.y - b.y);
	for (const tree of trees) drawTree(g, tree.x, tree.y, tree.w);
}

function drawPath(g: Pen, path: Rect) {
	const { x, y, w, h } = path;
	box(g, x - 1, y - 1, w + 2, h + 2, "#7f6a3d");
	box(g, x, y, w, h, "#b69866");
	speckle(g, path, 2, 9, ["#9a7f50", "#cdb07c"]);
}

function drawBarn(g: Pen) {
	const { x, y, w, h } = BARN;
	const middle = x + w / 2;
	const wall = { x, y: y + 20, w, h: h - 20 };
	oval(g, middle + 3, y + h + 1, w / 2 + 6, 4, SHADOW);
	box(g, wall.x, wall.y, wall.w, wall.h, "#3a1410");
	planks(g, { x: x + 1, y: wall.y, w: w - 2, h: wall.h - 1 }, [
		"#b74c34",
		"#a8432f",
	]);
	box(g, x + 1, wall.y, 2, wall.h - 1, "#efe4cf");
	box(g, x + w - 3, wall.y, 2, wall.h - 1, "#d6c8ad");
	for (let row = 0; row < 20; row++) {
		const inset = Math.round((20 - row) * 0.9);
		const color = row % 3 === 2 ? "#3d1b15" : "#6a3024";
		box(g, x - 3 + inset, y + row, w + 6 - inset * 2, 1, color);
	}
	box(g, x - 3, wall.y - 1, w + 6, 1, TRIM);
	box(g, middle - 6, y + 7, 12, 9, TRIM);
	box(g, middle - 5, y + 8, 10, 7, DARK);
	box(g, middle - 5, y + 12, 10, 3, STRAW);

	const door = { x: middle - 12, y: wall.y + 5, w: 24, h: wall.h - 6 };
	box(g, door.x - 1, door.y - 1, door.w + 2, door.h + 1, TRIM);
	box(g, door.x, door.y, door.w, door.h, "#7a2c1f");
	for (let row = 0; row < door.h; row++) {
		const across = Math.round((row / door.h) * (door.w - 1));
		box(g, door.x + across, door.y + row, 1, 1, TRIM);
		box(g, door.x + door.w - 1 - across, door.y + row, 1, 1, TRIM);
	}
	for (const bale of [x - 12, x + w + 3]) {
		box(g, bale, y + h - 9, 10, 9, "#7a5a1a");
		box(g, bale + 1, y + h - 8, 8, 7, STRAW);
		box(g, bale + 1, y + h - 8, 8, 2, "#f0cf7a");
		box(g, bale + 4, y + h - 8, 1, 7, "#a8782a");
	}
}

function drawShed(g: Pen, { x, y, w, h }: Rect) {
	const middle = x + w / 2;
	oval(g, middle + 2, y + h, w / 2 + 3, 3, SHADOW);
	box(g, x, y + 10, w, h - 10, POST);
	planks(g, { x: x + 1, y: y + 10, w: w - 2, h: h - 11 }, [
		"#a5683c",
		"#8f5a34",
	]);
	for (let row = 0; row < 11; row++) {
		const color = row % 3 === 2 ? "#4a3222" : "#6b4a2b";
		box(g, x - 3 + row, y + row, w + 6 - row * 2, 1, color);
	}
	box(g, middle - 6, y + 18, 12, h - 19, DARK);
	oval(g, middle, y + h - 6, 4, 5, "#c9a66b");
	box(g, middle - 2, y + h - 12, 4, 2, "#8a6a3f");
}

// PROTOTYPE: the Market's stall, a counter with crates under a striped awning.
function drawStall(g: Pen, { x, y, w, h }: Rect) {
	oval(g, x + w / 2 + 2, y + h, w / 2 + 3, 3, SHADOW);
	box(g, x + 1, y + 8, 2, h - 8, POST);
	box(g, x + w - 3, y + 8, 2, h - 8, POST);
	for (let left = -2; left < w + 2; left += 6) {
		const color = (left + 2) % 12 ? "#f2ead8" : "#c0473a";
		box(g, x + left, y, Math.min(6, w + 2 - left), 9, color);
	}
	box(g, x - 2, y + 9, w + 4, 1, "#7a2c24");
	box(g, x, y + h - 12, w, 12, POST);
	planks(g, { x: x + 1, y: y + h - 11, w: w - 2, h: 10 }, [
		"#a5683c",
		"#8f5a34",
	]);
	["#d9534f", "#e8b93c", "#6fae3d", "#e07b39"].forEach((crop, i) => {
		box(g, x + 5 + i * 12, y + h - 16, 9, 4, "#7a5a1a");
		box(g, x + 6 + i * 12, y + h - 18, 7, 2, crop);
	});
}

function drawFence(g: Pen, { x, y, w, h }: Rect, gates: number[] = []) {
	const post = (px: number, py: number) => {
		box(g, px - 1, py - 6, 3, 8, POST);
		box(g, px, py - 5, 1, 6, "#a37446");
	};
	for (const side of [y, y + h]) {
		box(g, x, side - 4, w, 1, "#8a6038");
		box(g, x, side - 2, w, 1, RAIL);
	}
	box(g, x, y, 1, h, RAIL);
	box(g, x + w, y, 1, h, RAIL);
	for (let px = x; px <= x + w; px += 12) {
		post(px, y);
		post(px, y + h);
	}
	for (let py = y + 12; py < y + h; py += 12) {
		if (gates.every((gate) => Math.abs(py - gate) > 9)) post(x, py);
		post(x + w, py);
	}
}

function drawRestBed(g: Pen, bed: Rect) {
	const { x, y, w, h } = bed;
	box(g, x, y, w, h, "#c2a35a");
	speckle(g, bed, 3, 7, ["#d8bb6c", "#a4843f", "#e6cc84", "#b99a55"]);
	drawFence(g, { x: x - 2, y, w: w + 4, h });
}

function drawPond(g: Pen, pond: Rect) {
	const rx = pond.w / 2;
	const ry = pond.h / 2;
	const cx = pond.x + rx;
	const cy = pond.y + ry;
	oval(g, cx, cy + 1, rx + 4, ry + 3, "#8e7a4c");
	oval(g, cx, cy + 1, rx + 2, ry + 2, "#3d5a22");
	oval(g, cx, cy, rx, ry, "#2f6fa8");
	oval(g, cx, cy + 1, rx - 1, ry - 1, "#3f8fd0");
	oval(g, cx - 4, cy - 2, rx - 10, ry - 6, "#5aa9e0");
}

export const LILY_PADS = [
	[-14, 4],
	[12, -3],
	[5, 7],
];

export function drawLilyPads(g: Pen, pond: Rect) {
	const cx = pond.x + pond.w / 2;
	const cy = pond.y + pond.h / 2;
	for (const [dx, dy] of LILY_PADS) {
		oval(g, cx + dx, cy + dy, 4, 2, LEAF_DARK);
		oval(g, cx + dx, cy + dy, 3, 1, "#4f9a3a");
	}
}

export function drawGrid(
	g: Pen,
	rows: string[],
	colors: Record<string, string>,
	left: number,
	ground: number,
) {
	rows.forEach((row, y) => {
		[...row].forEach((pixel, x) => {
			const color = colors[pixel];
			if (color) box(g, left + x, ground - rows.length + y, 1, 1, color);
		});
	});
}

export function drawPlot(g: Pen, index: number, view: PlotView) {
	const { x, y, w, h } = plotAt(index);
	const [soil, ridge, furrow] = view
		? ["#6b4a2c", "#8a6038", "#553720"]
		: ["#5a3d27", "#674830", "#4a301d"];
	box(g, x - 1, y, w + 2, h + 1, "#2f1d10");
	box(g, x, y - 1, w, h + 3, "#2f1d10");
	box(g, x, y, w, h + 1, "#4f3420");
	box(g, x, y, w, h, soil);
	for (let row = y + 2; row < y + h - 2; row += 7) {
		box(g, x + 1, row, w - 2, 2, ridge);
		box(g, x + 1, row + 2, w - 2, 2, furrow);
	}
	for (let i = 0; i < 12; i++) {
		const color = i % 2 ? "#3f2915" : "#9a7650";
		const px = x + 2 + ((i * 17) % (w - 4));
		box(g, px, y + 1 + ((i * 11) % (h - 2)), 1, 1, color);
	}
	if (!view?.step) return;
	for (let row = 0; row < 4; row++) {
		for (let column = 0; column < 6; column++) {
			const left = x + 4 + column * 9 + (row % 2) * 2;
			drawGrid(g, CROPS[view.step], CROP_COLORS, left, y + 4 + row * 7);
		}
	}
}

/** An undefined plot is still to be built: the field leaves it out. */
export function drawFarm(
	canvas: HTMLCanvasElement,
	plots: (PlotView | undefined)[],
	limit: number,
) {
	const g = canvas.getContext("2d");
	if (!g) return;
	const height = sceneHeight(plots.length, limit);
	canvas.width = SCENE_WIDTH;
	canvas.height = height;

	const built = plots.findLastIndex((view) => view !== undefined) + 1;
	const field = fieldAt(built, limit);
	const bed = restBedAt(limit);
	const shed = shedAt(limit);
	const lane = BARN.x + BARN.w / 2 - 5;
	const shedGate = shedGateAt(limit);
	const shedSide = shed.x + shed.w;
	drawMeadow(g, height);
	drawPath(g, {
		x: lane,
		y: BARN.y + BARN.h,
		w: 10,
		h: bed.y - BARN.y - BARN.h,
	});
	drawPath(g, { x: lane, y: BARN_GATE - 4, w: field.x + 7 - lane, h: 9 });
	drawPath(g, {
		x: shedSide,
		y: shedGate - 4,
		w: field.x + 6 - shedSide,
		h: 8,
	});
	const market = marketAt(limit);
	const marketGate = marketGateAt(limit);
	drawPath(g, {
		x: market.x + market.w,
		y: marketGate - 4,
		w: field.x + 6 - market.x - market.w,
		h: 8,
	});
	drawRestBed(g, bed);
	drawPond(g, pondAt(limit));
	drawBarn(g);
	drawShed(g, shed);
	drawStall(g, market);
	drawFence(g, field, [BARN_GATE, shedGate, marketGate]);
	plots.forEach((view, i) => {
		if (view === undefined) return;
		g.globalAlpha = view?.faded ? 0.5 : 1;
		drawPlot(g, i, view);
	});
	g.globalAlpha = 1;
	drawForest(g, height);
}
