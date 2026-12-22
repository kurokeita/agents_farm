import { expect, test } from "vitest";
import { LILY_PADS } from "./drawFarm";
import { pondLifeAt } from "./fish";
import { pondAt } from "./scene";

const LIMIT = 6;
const seconds = Array.from({ length: 1200 }, (_, i) => i / 10);

test("the fish swim inside the pond and face the way they go", () => {
	const pond = pondAt(LIMIT);
	const inPond = (x: number, y: number) =>
		((x - pond.x - pond.w / 2) / (pond.w / 2)) ** 2 +
		((y - pond.y - pond.h / 2) / (pond.h / 2)) ** 2;
	for (const now of seconds) {
		const later = pondLifeAt(LIMIT, now + 0.001).fish;
		pondLifeAt(LIMIT, now).fish.forEach(({ x, y, facesLeft }, i) => {
			for (const nose of [x - 4, x + 4]) {
				expect(inPond(nose, y)).toBeLessThan(1);
			}
			const moved = later[i].x - x;
			if (Math.abs(moved) > 1e-5) expect(facesLeft).toBe(moved < 0);
		});
	}
});

test("every fish leaps in its turn, one at a time, and leaves ripples", () => {
	const leaps: number[] = [];
	let before: number[] = [];
	for (const now of seconds.filter((now) => now < 54)) {
		const { fish, ripples } = pondLifeAt(LIMIT, now);
		const inAir = fish.flatMap(({ height }, i) => (height > 0 ? [i] : []));
		expect(inAir.length).toBeLessThanOrEqual(1);
		if (inAir.length && !before.length) {
			leaps.push(inAir[0]);
			expect(ripples).toHaveLength(1);
		}
		if (!inAir.length && before.length) expect(ripples).toHaveLength(2);
		before = inAir;
	}
	expect(leaps).toEqual([0, 1, 2, 0, 1, 2]);
});

test("the still pond of reduced motion shows every fish in the water, clear of the lily pads", () => {
	const pond = pondAt(LIMIT);
	const { fish, ripples } = pondLifeAt(LIMIT, 0);
	for (const { x, y } of fish) {
		for (const [dx, dy] of LILY_PADS) {
			const beside = Math.abs(x - pond.x - pond.w / 2 - dx) >= 7;
			const aboveOrBelow = Math.abs(y - pond.y - pond.h / 2 - dy) >= 4;
			expect(beside || aboveOrBelow).toBe(true);
		}
	}
	expect(fish.map(({ height }) => height)).toEqual([0, 0, 0]);
	expect(ripples).toEqual([]);
});
