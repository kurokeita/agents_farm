import { CROP_COLORS, CROPS } from "./cropArt";
import {
	BARN,
	fieldAt,
	type GrowthStep,
	type PlotView,
	plotAt,
	REST_BED,
	type Rect,
	SCALE,
	SCENE_WIDTH,
	SHED,
	sceneHeight,
	signAt,
	signTitle,
} from "./scene";

type Pen = CanvasRenderingContext2D;

const INK = "#2b1d0e";
const PAPER = "#f4e4bc";
const WOOD = ["#a06a3a", "#8f5c30"];
const WOOD_DARK = "#5f3c1e";
const BARN_RED = ["#b5452f", "#a53c28"];
const ROOF = ["#6e4630", "#5d3a27"];
const STRAW = ["#d9b95c", "#c7a448", "#ecd07c"];
const GRASS = ["#4f8033", "#669c43", "#78ad4e"];
const SOIL = ["#7a4e2b", "#6a4224"];

function box(
	g: Pen,
	x: number,
	y: number,
	w: number,
	h: number,
	color: string,
) {
	g.fillStyle = color;
	g.fillRect(x, y, w, h);
}

function speckle(g: Pen, area: Rect, colors: string[], spacing: number) {
	const count = Math.floor((area.w * area.h) / spacing);
	let seed = 1;
	const next = (limit: number) => {
		seed = (seed * 48271) % 2147483647;
		return seed % limit;
	};
	for (let i = 0; i < count; i++) {
		const x = area.x + next(area.w - 1);
		const y = area.y + next(area.h);
		box(g, x, y, 2, 1, colors[i % colors.length]);
	}
}

function planks(
	g: Pen,
	x: number,
	y: number,
	w: number,
	h: number,
	colors: string[],
) {
	for (let i = 0; i < w; i += 4) {
		box(g, x + i, y, Math.min(4, w - i), h, colors[(i / 4) % colors.length]);
	}
}

function roof(g: Pen, x: number, y: number, w: number, h: number) {
	for (let row = 0; row < h; row++) {
		const inset = h - 1 - row;
		box(g, x + inset, y + row, w - inset * 2, 1, INK);
		box(
			g,
			x + inset + 1,
			y + row,
			w - inset * 2 - 2,
			1,
			ROOF[Math.floor(row / 3) % 2],
		);
	}
	box(g, x, y + h, w, 2, INK);
}

function drawBarn(g: Pen) {
	const { x, y, w, h } = BARN;
	const wall = y + 24;
	box(g, x + 3, wall, w - 6, y + h - wall, INK);
	planks(g, x + 4, wall, w - 8, y + h - wall - 1, BARN_RED);
	roof(g, x, y, w, 22);
	box(g, x + w / 2 - 6, y + 9, 12, 9, PAPER);
	box(g, x + w / 2 - 5, y + 10, 10, 7, INK);
	box(g, x + w / 2 - 5, y + 14, 10, 3, STRAW[0]);

	const door = { x: x + w / 2 - 14, y: y + h - 29, w: 28, h: 28 };
	box(g, door.x - 1, door.y - 1, door.w + 2, door.h + 1, PAPER);
	box(g, door.x, door.y, door.w, door.h, "#7d2b1c");
	for (let i = 0; i < door.h; i++) {
		box(g, door.x + i, door.y + i, 1, 1, PAPER);
		box(g, door.x + door.w - 1 - i, door.y + i, 1, 1, PAPER);
	}
	box(g, door.x + door.w / 2 - 1, door.y, 2, door.h, PAPER);
}

function drawShed(g: Pen) {
	const { x, y, w, h } = SHED;
	box(g, x + 3, y + 14, w - 6, h - 14, INK);
	planks(g, x + 4, y + 14, w - 8, h - 15, WOOD);
	roof(g, x, y, w, 12);
	box(g, x + 7, y + 19, 14, h - 20, INK);
	box(g, x + 26, y + 26, 12, 11, INK);
	box(g, x + 27, y + 27, 10, 9, STRAW[2]);
	box(g, x + 28, y + 24, 8, 2, INK);
	box(g, x + 31, y + 29, 2, 5, CROP_COLORS.s);
	box(g, x + 29, y + 29, 2, 1, CROP_COLORS.l);
	box(g, x + 33, y + 30, 2, 1, CROP_COLORS.l);
}

function drawFence(g: Pen, { x, y, w, h }: Rect) {
	for (const rail of [y + 2, y + 5, y + h - 3, y + h]) {
		box(g, x, rail, w, 1, WOOD_DARK);
	}
	box(g, x, y + 2, 2, h, WOOD_DARK);
	box(g, x + w - 2, y + 2, 2, h, WOOD_DARK);
	const post = (px: number, py: number) => {
		box(g, px, py, 4, 8, INK);
		box(g, px + 1, py + 1, 2, 6, WOOD[0]);
	};
	for (let i = 0; i <= 18; i++) {
		const px = x - 1 + Math.round((i * (w - 2)) / 18);
		post(px, y);
		post(px, y + h - 5);
	}
	for (let py = y + 14; py < y + h - 10; py += 14) {
		post(x - 1, py);
		post(x + w - 3, py);
	}
}

function drawRestBed(g: Pen) {
	const { x, y, w, h } = REST_BED;
	box(g, x, y, w, h, INK);
	box(g, x + 1, y + 1, w - 2, h - 2, WOOD[0]);
	box(g, x + 3, y + 3, w - 6, h - 6, INK);
	const straw = { x: x + 4, y: y + 4, w: w - 8, h: h - 8 };
	box(g, straw.x, straw.y, straw.w, straw.h, STRAW[0]);
	speckle(g, straw, STRAW, 5);
}

function drawCrop(g: Pen, step: GrowthStep, centerX: number, ground: number) {
	const { rows, fruit } = CROPS[step];
	const left = centerX - Math.floor(rows[0].length / 2);
	rows.forEach((row, y) => {
		[...row].forEach((pixel, x) => {
			const color = pixel === "f" ? fruit : CROP_COLORS[pixel];
			if (color) box(g, left + x, ground - rows.length + y, 1, 1, color);
		});
	});
}

function drawPlot(g: Pen, index: number, view: PlotView) {
	const { x, y, w, h } = plotAt(index);
	box(g, x, y, w, h, INK);
	box(g, x + 1, y + 1, w - 2, h - 2, SOIL[0]);
	for (let furrow = y + 4; furrow < y + h - 2; furrow += 5) {
		box(g, x + 2, furrow, w - 4, 2, SOIL[1]);
	}
	if (!view?.step) return;
	const crated = view.step === "drafted" || view.step === "ready-for-merge";
	for (const offset of crated ? [w / 2] : [11, w / 2, w - 11]) {
		drawCrop(g, view.step, x + offset, y + h - 6);
	}
}

const SIGN_COLUMNS = 28;
const SIGN_LINE = 7;

function drawSign(g: Pen, index: number, view: NonNullable<PlotView>) {
	const { x, y, w, h } = signAt(index);
	box(g, x + w / 2 - 2, y - 4, 4, 4, INK);
	box(g, x, y, w, h, INK);
	box(g, x + 1, y + 1, w - 2, h - 2, PAPER);
	const lines = [...signTitle(view.title, SIGN_COLUMNS), view.state];
	g.fillStyle = INK;
	g.textBaseline = "middle";
	lines.forEach((line, i) => {
		g.font = `${i === 2 ? "bold " : ""}4px ui-monospace, "SF Mono", Menlo, monospace`;
		g.fillText(line, x + 3, y + 4.5 + i * SIGN_LINE, w - 6);
	});
}

export function drawFarm(canvas: HTMLCanvasElement, plots: PlotView[]) {
	const g = canvas.getContext("2d");
	if (!g) return;
	const height = sceneHeight(plots.length);
	const scale = SCALE * Math.ceil(devicePixelRatio);
	canvas.width = SCENE_WIDTH * scale;
	canvas.height = height * scale;
	g.scale(scale, scale);

	const meadow = { x: 0, y: 0, w: SCENE_WIDTH, h: height };
	box(g, 0, 0, SCENE_WIDTH, height, "#5a8f3a");
	speckle(g, meadow, GRASS, 40);
	drawRestBed(g);
	drawBarn(g);
	drawShed(g);
	drawFence(g, fieldAt(plots.length));
	plots.forEach((view, i) => {
		drawPlot(g, i, view);
		if (view) drawSign(g, i, view);
	});
}
