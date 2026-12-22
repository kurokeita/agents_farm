import { box, drawGrid, drawPlot, SHADOW } from "./drawFarm";
import { EXTRAS, HATS, LOOKS, type Pose, TRIM_COLORS } from "./farmhandArt";
import {
	buildingAt,
	farmhandsAt,
	lookOf,
	plotsWaitingOnDev,
	type Scene,
} from "./farmhands";
import { drawFish } from "./fish";
import { plotAt } from "./scene";

const SEED = [
	"dddddddd",
	"dggggggd",
	"dgwwgggd",
	"dggggggd",
	"dggggcgd",
	"dddddddd",
];
const SEED_COLORS = { d: "#5c3a1c", g: "#e9c34a", w: "#fff2a8", c: "#b5803f" };
const Z = ["zzz", ".z.", "zzz"];
const BUBBLE = [
	"ddddddddddd",
	"dwwwwwwwwwd",
	"dwwwwwwwwwd",
	"dwwwwdwwwwd",
	"dwwwwdwwwwd",
	"dwwwwdwwwwd",
	"dwwwwdwwwwd",
	"dwwwwwwwwwd",
	"dwwwwdwwwwd",
	"dwwwwwwwwwd",
	"ddddddddddd",
	"....dd.....",
	"....dd.....",
];
const BUBBLE_COLORS = { d: "#2b1d0e", w: "#ffc266" };

function shade(hex: string, amount: number) {
	const channels = [1, 3, 5].map((i) =>
		Math.min(255, Math.max(0, parseInt(hex.slice(i, i + 2), 16) + amount)),
	);
	return `rgb(${channels})`;
}

const tones = (color: string) => ({
	...TRIM_COLORS,
	c: color,
	d: shade(color, -46),
	l: shade(color, 51),
});

const sprites = new Map<string, HTMLCanvasElement>();

function spriteOf(farmhand: number, pose: Pose | "blink") {
	const key = `${farmhand} ${pose}`;
	const known = sprites.get(key);
	if (known) return known;
	const sprite = document.createElement("canvas");
	sprite.width = 16;
	sprite.height = 18;
	const g = sprite.getContext("2d");
	if (g) {
		const { look, hat, color, trim, extra } = lookOf(farmhand);
		const { colors, poses } = LOOKS[look];
		const body =
			pose === "blink"
				? [...poses.resting.slice(0, 9), ...poses.working.slice(9)]
				: poses[pose];
		const { rows, color: own = color } = HATS[hat];
		drawGrid(g, body, colors, 0, 18);
		drawGrid(g, EXTRAS[extra], tones(trim), 0, 16);
		const hatBottom = pose === "resting" ? 9 : 8;
		drawGrid(g, rows, { ...tones(own), r: trim }, 0, hatBottom);
	}
	sprites.set(key, sprite);
	return sprite;
}

export function drawFarmhands(
	canvas: HTMLCanvasElement,
	scene: Scene,
	limit: number,
	now: number,
) {
	const g = canvas.getContext("2d");
	if (!g) return;
	g.clearRect(0, 0, canvas.width, canvas.height);
	drawFish(g, limit, now);
	for (const { plot, progress } of buildingAt(scene, now)) {
		const { x, y, w, h } = plotAt(plot);
		g.save();
		g.beginPath();
		g.rect(x - 2, y - 2, w + 4, (h + 5) * progress);
		g.clip();
		drawPlot(g, plot, null);
		g.restore();
	}
	const nearestLast = farmhandsAt(scene, now).sort((a, b) => a.y - b.y);
	for (const { id, x, y, pose, carrying } of nearestLast) {
		const left = Math.round(x) - 8;
		const ground = Math.round(y);
		const asleep = pose === "resting";
		box(g, left + 1, ground, 13, 1, SHADOW);
		g.drawImage(spriteOf(id, pose), left, ground - (asleep ? 16 : 18));
		if (carrying) drawGrid(g, SEED, SEED_COLORS, left + 4, ground - 18);
		if (!asleep) continue;
		const drift = Math.floor((now * 3 + id) % 4);
		drawGrid(g, Z, { z: "#f4f1e8" }, left + 14, ground - 13 - drift);
		drawGrid(g, Z, { z: "#f4f1e8" }, left + 17, ground - 17 - drift);
	}
	const bounce = Math.round(Math.abs(Math.sin(now * 3)) * 2);
	for (const plot of plotsWaitingOnDev(scene)) {
		const { x, y, w } = plotAt(plot);
		drawGrid(g, BUBBLE, BUBBLE_COLORS, x + w - 6, y - 1 - bounce);
	}
}
