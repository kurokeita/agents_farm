import { box, drawGrid, drawLilyPads, type Pen } from "./drawFarm";
import { pondAt } from "./scene";

// A negative speed swims the other way around.
const FISH = [
	{ rx: 26, ry: 8, speed: 0.35, start: 0.6, color: "#f08a3c" },
	{ rx: 18, ry: 6, speed: -0.5, start: 1.85, color: "#f4f1e8" },
	{ rx: 25, ry: 5, speed: -0.28, start: 4.4, color: "#e9c34a" },
];
// One fish leaps in every period, in turn. The time is in seconds.
const LEAP_EVERY = 9;
const LEAP_AT = 4;
const LEAP_TIME = 0.9;
const LEAP_HEIGHT = 13;
const RIPPLE_TIME = 1.2;

const LEVEL = ["b..bb.", "bbbbeb", "b..bb."];
const RISING = ["..bb", ".beb", "bbb.", ".b.."];

function swimAt(limit: number, index: number, now: number) {
	const pond = pondAt(limit);
	const { rx, ry, speed, start } = FISH[index];
	const angle = start + now * speed;
	return {
		x: pond.x + pond.w / 2 + rx * Math.cos(angle),
		y: pond.y + pond.h / 2 + ry * Math.sin(angle),
		facesLeft: Math.sin(angle) * speed > 0,
	};
}

/** The fish and the ripples of their leaps. No fish leaps at 0, the time of reduced motion. */
export function pondLifeAt(limit: number, now: number) {
	const period = Math.floor(now / LEAP_EVERY);
	const leaper = period % FISH.length;
	const takeoff = period * LEAP_EVERY + LEAP_AT;
	const leap = (now - takeoff) / LEAP_TIME;
	return {
		fish: FISH.map((_, i) => {
			const inAir = i === leaper && leap > 0 && leap < 1;
			return {
				...swimAt(limit, i, now),
				height: inAir ? 4 * LEAP_HEIGHT * leap * (1 - leap) : 0,
				falling: inAir && leap > 0.5,
			};
		}),
		ripples: [takeoff, takeoff + LEAP_TIME].flatMap((starts) => {
			const age = (now - starts) / RIPPLE_TIME;
			if (age < 0 || age >= 1) return [];
			const { x, y } = swimAt(limit, leaper, starts);
			return [{ x, y, age }];
		}),
	};
}

export function drawFish(g: Pen, limit: number, now: number) {
	const { fish, ripples } = pondLifeAt(limit, now);
	const draw = (i: number) => {
		const { x, y, facesLeft, height, falling } = fish[i];
		let rows = height > 0 ? RISING : LEVEL;
		if (falling) rows = rows.toReversed();
		if (facesLeft) rows = rows.map((row) => [...row].reverse().join(""));
		const colors = { b: FISH[i].color, e: "#231815" };
		const left = Math.round(x - rows[0].length / 2);
		drawGrid(g, rows, colors, left, Math.round(y - height) + 2);
	};
	g.globalAlpha = 0.65;
	fish.forEach(({ height }, i) => {
		if (height === 0) draw(i);
	});
	for (const { x, y, age } of ripples) {
		const r = 2 + Math.round(age * 4);
		g.globalAlpha = 0.8 * (1 - age);
		box(g, x - r / 2, y - r / 2, r, 1, "#d8f0ff");
		box(g, x - r / 2, y + r / 2, r, 1, "#d8f0ff");
		box(g, x - r, y, 1, 1, "#d8f0ff");
		box(g, x + r, y, 1, 1, "#d8f0ff");
	}
	g.globalAlpha = 1;
	drawLilyPads(g, pondAt(limit));
	fish.forEach(({ height }, i) => {
		if (height > 0) draw(i);
	});
}
