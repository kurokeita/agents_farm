import { expect, test } from "vitest";
import { EXTRAS, HATS, LOOKS, type Pose } from "./farmhandArt";
import {
	buildingAt,
	type FarmFacts,
	farmhandsAt,
	lookOf,
	nextScene,
	plotPhases,
	plotsShown,
	plotsWaitingOnDev,
	type Scene,
} from "./farmhands";
import { plotAt, restBedAt, shedAt } from "./scene";
import type { BusyFarmhand } from "./store";

const ids = (count: number) => Array.from({ length: count }, (_, id) => id);

function farm(
	plots: (number | null)[],
	busy: Partial<BusyFarmhand>[] = [],
	limit = 12,
	paused: boolean[] = [],
): FarmFacts {
	const agent = { farmhand: 0, project: 1, workItem: 40 };
	return {
		project: 1,
		plots,
		limit,
		paused,
		busy: busy.map((b) => ({
			...agent,
			waitingOnDev: false,
			planted: false,
			...b,
		})),
	};
}
const resting = (scene: Scene) =>
	[...scene.farmhands].filter(([, f]) => !f.post).map(([id]) => id);
const working = (scene: Scene) =>
	[...scene.farmhands].filter(([, f]) => f.post).map(([id]) => id);
const spot = (scene: Scene, id: number, now: number) => {
	const found = farmhandsAt(scene, now).find((f) => f.id === id);
	if (!found) throw new Error(`farmhand ${id} is not on this farm`);
	return found;
};
const place = (scene: Scene, id: number, now: number) => {
	const { x, y } = spot(scene, id, now);
	return { x, y };
};
const seen = (scene: Scene, now: number) =>
	farmhandsAt(scene, now).map((f) => f.id);
const isWalking = (scene: Scene, id: number, now: number) =>
	spot(scene, id, now).pose.startsWith("step");
/** Seconds until the farmhand first stands still. */
const walkTime = (scene: Scene, id: number, from: number) => {
	let now = from;
	while (isWalking(scene, id, now)) now += 0.01;
	return now - from;
};
const besidePlot = (plot: number, { x, y }: { x: number; y: number }) => {
	const { x: left, y: top, w, h } = plotAt(plot);
	return x >= left - 30 && x <= left + w && y >= top && y <= top + h + 18;
};

test("the rest bed holds every free farmhand of the whole factory", () => {
	const scene = nextScene(
		null,
		farm([40], [{ farmhand: 3 }, { farmhand: 5, project: 2, workItem: 8 }]),
		0,
	);
	expect(resting(scene)).toEqual([0, 1, 2, 4, 6, 7, 8, 9, 10, 11]);
	expect(working(scene)).toEqual([3]);
});

test("every farmhand up to the limit has its own place in the rest bed", () => {
	for (const limit of [1, 12, 13, 40]) {
		const scene = nextScene(null, farm([null], [], limit), 0);
		const bed = restBedAt(limit);
		const places = resting(scene).map((id) => place(scene, id, 0));
		expect(new Set(places.map((p) => `${p.x},${p.y}`)).size).toBe(limit);
		for (const { x, y } of places) {
			expect(x - 8).toBeGreaterThanOrEqual(bed.x);
			expect(x + 8).toBeLessThanOrEqual(bed.x + bed.w);
			expect(y - 18).toBeGreaterThanOrEqual(bed.y);
			expect(y).toBeLessThanOrEqual(bed.y + bed.h);
		}
	}
});

test("a farm opens with each working farmhand at its plot and no walk", () => {
	const busy = ids(4).map((farmhand) => ({ farmhand, planted: true }));
	const scene = nextScene(null, farm([7, 40], busy), 100);
	for (const id of ids(4)) {
		expect(isWalking(scene, id, 100)).toBe(false);
		expect(besidePlot(1, place(scene, id, 100))).toBe(true);
	}
	expect(new Set(ids(4).map((id) => place(scene, id, 100).y)).size).toBe(4);
});

test("a farmhand works around and inside its plot", () => {
	const scene = nextScene(null, farm([40], [{}]), 0);
	const { x, y, w, h } = plotAt(0);
	const spots = ids(600).map((i) => place(scene, 0, i / 5));
	expect(spots.every((p) => besidePlot(0, p))).toBe(true);
	const inside = spots.filter(
		(p) => p.x > x && p.x < x + w && p.y > y && p.y < y + h,
	);
	expect(inside.length).toBeGreaterThan(0);
	expect(inside.length).toBeLessThan(spots.length);
});

test("the scene never shows more farmhands than the limit", () => {
	const busy = ids(3).map((farmhand) => ({ farmhand: farmhand + 9 }));
	for (const limit of [12, 4, 3]) {
		const scene = nextScene(null, farm([40], busy, limit), 0);
		expect(seen(scene, 0)).toHaveLength(limit);
	}
});

test("a new agent's farmhand walks straight from the rest bed to its plot", () => {
	const before = nextScene(null, farm([40]), 0);
	const scene = nextScene(before, farm([40], [{ farmhand: 2 }]), 10);
	expect(place(scene, 2, 10)).toEqual(place(before, 2, 10));
	expect(isWalking(scene, 2, 10.1)).toBe(true);
	const time = walkTime(scene, 2, 10);
	expect(time).toBeLessThanOrEqual(3.01);
	expect(besidePlot(0, place(scene, 2, 10 + time))).toBe(true);
	const shed = shedAt(12);
	const lowest = Math.max(
		...ids(300).map((i) => place(scene, 2, 10 + i / 100).y),
	);
	expect(lowest).toBeLessThan(shed.y);
});

test("a Plant walk fetches the seed at the shed and carries it to the plot", () => {
	const before = nextScene(null, farm([40]), 0);
	const scene = nextScene(before, farm([40], [{ planted: true }]), 0);
	const steps = ids(700).map((i) => spot(scene, 0, i / 100));
	const pickUp = steps.findIndex((s) => s.carrying);
	const shed = shedAt(12);
	expect(pickUp).toBeGreaterThan(0);
	expect(pickUp).toBeLessThanOrEqual(371);
	expect(steps[pickUp].x - (shed.x + shed.w)).toBeLessThan(12);
	expect(steps[pickUp].y).toBeGreaterThan(shed.y);
	expect(isWalking(scene, 0, pickUp / 100 - 0.6)).toBe(false);
	const time = pickUp / 100 + walkTime(scene, 0, pickUp / 100);
	expect(time - pickUp / 100).toBeLessThanOrEqual(3.01);
	expect(besidePlot(0, place(scene, 0, time))).toBe(true);
	expect(spot(scene, 0, time + 0.7).carrying).toBe(true);
	expect(spot(scene, 0, time + 0.9).carrying).toBe(false);
});

const changes = (scene: Scene, from: number) => {
	const seenPhases: { at: number; phases: string }[] = [];
	for (let now = from; now < from + 12; now += 0.01) {
		const phases = plotPhases(scene, now).join();
		if (seenPhases.at(-1)?.phases !== phases)
			seenPhases.push({ at: now, phases });
	}
	return seenPhases;
};

test("a seed for an empty plot grows only after the farmhand has planted it", () => {
	const before = nextScene(null, farm([null]), 0);
	const scene = nextScene(before, farm([40], [{ planted: true }]), 0);
	const [soil, crop, ...more] = changes(scene, 0);
	expect([soil.phases, crop.phases, more]).toEqual(["unplanted", "shown", []]);
	expect(besidePlot(0, place(scene, 0, crop.at - 0.75))).toBe(true);
	expect(spot(scene, 0, crop.at - 0.1).carrying).toBe(true);
	expect(buildingAt(scene, crop.at - 0.1)).toEqual([]);
});

test("with no empty plot the farmhand builds one first and then plants the seed", () => {
	const before = nextScene(null, farm([7]), 0);
	const agent = { planted: true };
	const scene = nextScene(before, farm([7, 40], [agent]), 0);
	const [hidden, built, crop, ...more] = changes(scene, 0);
	expect([hidden, built, crop].map((c) => c.phases)).toEqual([
		"shown,unbuilt",
		"shown,unplanted",
		"shown,shown",
	]);
	expect(more).toEqual([]);
	expect(besidePlot(1, place(scene, 0, built.at - 0.95))).toBe(true);
	expect(spot(scene, 0, built.at - 0.5).carrying).toBe(false);
	expect(spot(scene, 0, built.at + 0.1).carrying).toBe(true);
	expect(buildingAt(scene, built.at - 1.1)).toEqual([]);
	const [half] = buildingAt(scene, built.at - 0.5);
	expect(half.plot).toBe(1);
	expect(half.progress).toBeCloseTo(0.5, 1);
});

test("a snapshot that changes nothing leaves the planting going", () => {
	const before = nextScene(null, farm([7]), 0);
	const facts = farm([7, 40], [{ planted: true }]);
	const planting = nextScene(before, facts, 0);
	expect(nextScene(planting, facts, 0.5)).toEqual(planting);
});

test("a plot that was never built just goes when its run is refused", () => {
	const before = nextScene(null, farm([7]), 0);
	const planting = nextScene(before, farm([7, 40], [{ planted: true }]), 0);
	const refused = nextScene(planting, farm([7]), 1);
	expect(plotPhases(refused, 1)).toEqual(["shown"]);
	expect(resting(refused)).toHaveLength(12);
	expect(ids(12).filter((id) => isWalking(refused, id, 1.05))).toEqual([0]);
});

test("without motion a planted seed is there at once", () => {
	const before = nextScene(null, farm([7]), 0, true);
	const facts = farm([7, 40], [{ planted: true }]);
	const scene = nextScene(before, facts, 0, true);
	expect(plotPhases(scene, 0)).toEqual(["shown", "shown"]);
});

test("walks stay in the lanes: they are square to them and cross no plot", () => {
	const items = ids(14).map((i) => i + 1);
	const before = nextScene(null, farm(items), 0);
	for (const workItem of items) {
		for (const planted of [false, true]) {
			const scene = nextScene(before, farm(items, [{ workItem, planted }]), 0);
			let last = place(scene, 0, 0);
			for (let now = 0; isWalking(scene, 0, now); now += 0.005) {
				const { x, y } = place(scene, 0, now);
				const turned =
					Math.abs(x - last.x) > 0.01 && Math.abs(y - last.y) > 0.01;
				if (turned) {
					const corner = place(scene, 0, now + 0.005);
					expect(corner.x === x || corner.y === y).toBe(true);
				}
				last = { x, y };
				for (const plot of ids(items.length)) {
					const { x: left, y: top, w, h } = plotAt(plot);
					const over =
						x + 8 > left && x - 8 < left + w && y > top && y - 18 < top + h;
					expect(over, `plot ${plot} on the way to ${workItem}`).toBe(false);
				}
			}
		}
	}
});

test("farmhands walk at one speed until a leg would last over three seconds", () => {
	const items = ids(40).map((i) => i + 1);
	const before = nextScene(null, farm(items), 0);
	const speedTo = (workItem: number) => {
		const scene = nextScene(before, farm(items, [{ workItem }]), 0);
		const a = place(scene, 0, 0.1);
		const b = place(scene, 0, 0.15);
		return (Math.abs(a.x - b.x) + Math.abs(a.y - b.y)) / 0.05;
	};
	expect(speedTo(1)).toBeCloseTo(speedTo(5));
	expect(speedTo(40)).toBeGreaterThan(speedTo(1));
	const far = nextScene(before, farm(items, [{ workItem: 40 }]), 0);
	expect(walkTime(far, 0, 0)).toBeCloseTo(3, 1);
});

test("a finished agent's farmhand is free at once and walks the same way back", () => {
	const empty = nextScene(null, farm([40]), 0);
	const out = nextScene(empty, farm([40], [{}]), 0);
	const time = walkTime(out, 0, 0);
	const back = nextScene(out, farm([40]), time);
	expect(resting(back)).toContain(0);
	for (const part of [0.1, 0.4, 0.7, 0.95]) {
		const there = place(out, 0, time * part);
		const again = place(back, 0, time + time * (1 - part));
		expect(again.x).toBeCloseTo(there.x, 0);
		expect(again.y).toBeCloseTo(there.y, 0);
	}
	expect(spot(back, 0, time + 4)).toEqual(spot(empty, 0, time + 4));
	expect(spot(back, 0, time + 4).pose).toBe("resting");
});

test("a farmhand stays through a stage change while others join and leave", () => {
	const crew = (...hands: number[]) =>
		farm(
			[40],
			hands.map((farmhand) => ({ farmhand })),
		);
	const one = nextScene(null, crew(0), 0);
	const three = nextScene(one, crew(0, 1, 2), 20);
	expect(place(three, 0, 20.1)).toEqual(place(one, 0, 20.1));
	expect([1, 2].map((id) => isWalking(three, id, 20.1))).toEqual([true, true]);
	const fewer = nextScene(three, crew(0, 2), 40);
	expect(place(fewer, 2, 40.1)).toEqual(place(three, 2, 40.1));
	expect(resting(fewer)).toContain(1);
	expect(isWalking(fewer, 1, 40.1)).toBe(true);
});

test("the most reviewers a run can have each get a place of their own", () => {
	const busy = ids(5).map((farmhand) => ({ farmhand, waitingOnDev: true }));
	const scene = nextScene(null, farm([40], busy), 0);
	const places = ids(5).map((id) => JSON.stringify(place(scene, id, 1)));
	expect(new Set(places).size).toBe(5);
});

test("a farmhand that waits stands still on its plot until its run goes on", () => {
	const works = nextScene(null, farm([40], [{}]), 0);
	const waits = nextScene(works, farm([40], [{ waitingOnDev: true }]), 33);
	for (const now of [33, 40, 90]) {
		expect(spot(waits, 0, now).pose).toBe("waiting");
		expect(place(waits, 0, now)).toEqual(place(works, 0, 33));
	}
	expect([...plotsWaitingOnDev(works)]).toEqual([]);
	expect([...plotsWaitingOnDev(waits)]).toEqual([0]);
	const again = nextScene(waits, farm([40], [{}]), 90);
	expect([...plotsWaitingOnDev(again)]).toEqual([]);
	expect(place(again, 0, 90)).toEqual(place(works, 0, 33));
	expect(spot(again, 0, 90).pose).not.toBe("waiting");
});

test("on a pause the farmhand walks back, and on a Resume one walks straight in", () => {
	const works = nextScene(null, farm([40], [{}]), 0);
	const paused = nextScene(works, farm([40], [], 12, [true]), 10);
	expect(resting(paused)).toContain(0);
	expect(isWalking(paused, 0, 10.1)).toBe(true);
	expect(spot(paused, 0, 15).pose).toBe("resting");
	expect(plotPhases(paused, 15)).toEqual(["shown"]);
	expect([...plotsWaitingOnDev(paused)]).toEqual([0]);
	const resumed = nextScene(paused, farm([40], [{ farmhand: 3 }]), 20);
	expect(working(resumed)).toEqual([3]);
	expect(isWalking(resumed, 3, 20.1)).toBe(true);
	expect(ids(700).some((i) => spot(resumed, 3, 20 + i / 100).carrying)).toBe(
		false,
	);
	expect(besidePlot(0, place(resumed, 3, 29))).toBe(true);
	expect([...plotsWaitingOnDev(resumed)]).toEqual([]);
});

test("a farmhand told to wait on its way in first walks to its plot", () => {
	const empty = nextScene(null, farm([40]), 0);
	const out = nextScene(empty, farm([40], [{}]), 0);
	const waits = nextScene(out, farm([40], [{ waitingOnDev: true }]), 0.5);
	expect(place(waits, 0, 0.6)).toEqual(place(out, 0, 0.6));
	expect(spot(waits, 0, 30).pose).toBe("waiting");
	expect(besidePlot(0, place(waits, 0, 30))).toBe(true);
});

test("a farmhand still walking back turns around in its lane for a new plot", () => {
	const works = nextScene(null, farm([40, 41], [{}]), 0);
	const back = nextScene(works, farm([40, 41]), 1);
	const turned = place(back, 0, 1.5);
	for (const planted of [false, true]) {
		const agent = { workItem: 41, planted };
		const again = nextScene(back, farm([40, 41], [agent]), 1.5);
		expect(place(again, 0, 1.5)).toEqual(turned);
		expect(ids(700).some((i) => spot(again, 0, 1.5 + i / 100).carrying)).toBe(
			planted,
		);
		expect(besidePlot(1, place(again, 0, 9))).toBe(true);
	}
});

test("a farmhand whose plot vanishes on its way turns back from where it is", () => {
	const empty = nextScene(null, farm([40, 41]), 0);
	const agent = { workItem: 41 };
	const out = nextScene(empty, farm([40, 41], [agent]), 0);
	const gone = nextScene(out, farm([40]), 0.8);
	expect(place(gone, 0, 0.8)).toEqual(place(out, 0, 0.8));
	expect(place(gone, 0, 1.6).x).toBeCloseTo(place(empty, 0, 0).x, 0);
	expect(place(gone, 0, 1.6).y).toBeCloseTo(place(empty, 0, 0).y, 0);
});

test("a leaving farmhand steps into the lane and then destroys the last plot", () => {
	const works = nextScene(null, farm([40, 41], [{ workItem: 41 }]), 0);
	const leaves = nextScene(works, farm([40]), 33);
	const lane = plotAt(1).x;
	expect(plotsShown(leaves, 33)).toBe(2);
	let now = 33;
	while (plotsShown(leaves, now) === 2) now += 0.05;
	expect(now).toBeLessThan(36);
	expect(place(leaves, 0, now).x).toBeLessThan(lane - 7);
	expect(besidePlot(1, place(leaves, 0, now - 0.1))).toBe(true);
	expect(spot(leaves, 0, 40).pose).toBe("resting");
});

test("a resting farmhand comes to destroy a plot that no farmhand leaves", () => {
	const before = nextScene(null, farm([40, 41, 42]), 0);
	const after = nextScene(before, farm([40]), 0);
	expect(plotsShown(after, 0.5)).toBe(3);
	expect(resting(after)).toHaveLength(12);
	expect(ids(12).filter((id) => isWalking(after, id, 0.5))).toHaveLength(2);
	expect(plotsShown(after, 5)).toBe(1);
	expect(ids(12).some((id) => isWalking(after, id, 9))).toBe(false);
});

test("a destroyed plot shrinks away, and what is left waits when its farmhand is called off", () => {
	const before = nextScene(null, farm([40, 41], [], 1), 0);
	const razing = nextScene(before, farm([40], [], 1), 0);
	let gone = 0;
	while (plotsShown(razing, gone) === 2) gone += 0.01;
	expect(plotPhases(razing, gone - 1.25)).toEqual(["shown", "shown"]);
	expect(buildingAt(razing, gone - 1.25)).toEqual([]);
	expect(plotPhases(razing, gone - 0.6)).toEqual(["shown", "unbuilt"]);
	const left = [1.15, 0.6, 0.05].map((t) => buildingAt(razing, gone - t)[0]);
	expect(left.map((p) => p.plot)).toEqual([1, 1, 1]);
	[0.95, 0.5, 0.05].forEach((part, i) => {
		expect(left[i].progress).toBeCloseTo(part, 1);
	});
	expect(buildingAt(razing, gone)).toEqual([]);
	const called = nextScene(razing, farm([40], [{}], 1), gone - 0.6);
	expect(buildingAt(called, 90)[0].progress).toBeCloseTo(0.5, 1);
	const back = nextScene(called, farm([40], [], 1), 90);
	expect(buildingAt(back, 90)[0].progress).toBeCloseTo(0.5, 1);
	expect(plotsShown(back, 99)).toBe(1);
	const planted = [{ workItem: 50, planted: true }];
	const reused = nextScene(razing, farm([40, 50], planted, 1), gone - 0.6);
	expect(buildingAt(reused, gone)[0].progress).toBeCloseTo(0.5, 1);
	expect(plotPhases(reused, gone + 12)).toEqual(["shown", "shown"]);
});

test("an emptied plot stays until a farmhand is free to destroy it", () => {
	const busy = [{ farmhand: 0 }];
	const before = nextScene(null, farm([40, 41], busy, 1), 0);
	const waits = nextScene(before, farm([40], busy, 1), 5);
	expect(plotPhases(waits, 500)).toEqual(["shown", "shown"]);
	const freed = nextScene(waits, farm([40], [], 1), 500);
	expect(plotsShown(freed, 500.5)).toBe(2);
	expect(plotsShown(freed, 510)).toBe(1);
});

test("one free farmhand destroys the plots that wait one after the other", () => {
	const before = nextScene(null, farm([40, 41, 42], [], 1), 0);
	const facts = farm([40], [], 1);
	const first = nextScene(before, facts, 0);
	expect(plotPhases(first, 20)).toEqual(["shown", "gone", "shown"]);
	const second = nextScene(first, facts, 20);
	expect(plotPhases(second, 20)).toEqual(["shown", "gone", "shown"]);
	expect(plotPhases(second, 40)).toEqual(["shown"]);
});

test("a new agent takes the farmhand off the plot it was about to destroy", () => {
	const before = nextScene(null, farm([40, 41], [], 1), 0);
	const razing = nextScene(before, farm([40], [], 1), 0);
	expect(plotsShown(razing, 0.5)).toBe(2);
	const called = nextScene(razing, farm([40], [{}], 1), 0.5);
	expect(plotsShown(called, 0.5)).toBe(2);
	expect(place(called, 0, 0.5)).toEqual(place(razing, 0, 0.5));
});

test("a snapshot that changes nothing leaves a plot's destruction going", () => {
	const before = nextScene(null, farm([40, 41]), 0);
	const razing = nextScene(before, farm([40]), 0);
	const same = nextScene(razing, farm([40]), 0.5);
	expect(same).toEqual(razing);
});

test("work in progress without an agent gets its plot with no walk", () => {
	const before = nextScene(null, farm([null]), 0);
	const after = nextScene(before, farm([40, 41]), 1);
	expect(plotsShown(after, 1)).toBe(2);
	expect(ids(12).some((id) => isWalking(after, id, 1.1))).toBe(false);
});

test("a farmhand that gets free on another farm is simply in the rest bed", () => {
	const elsewhere = { project: 2, workItem: 8 };
	const before = nextScene(null, farm([null], [elsewhere]), 0);
	expect(seen(before, 0)).not.toContain(0);
	const after = nextScene(before, farm([null]), 5);
	expect(spot(after, 0, 5).pose).toBe("resting");
	const gone = nextScene(after, farm([null], [elsewhere]), 6);
	expect(seen(gone, 6)).not.toContain(0);
});

test("a farmhand whose plot goes before its agent ends walks off and is not at rest", () => {
	const agent = [{ workItem: 41 }];
	const empty = nextScene(null, farm([40, 41]), 0);
	const out = nextScene(empty, farm([40, 41], agent), 0);
	const plotless = nextScene(out, farm([40], agent), 0.8);
	expect(place(plotless, 0, 0.8)).toEqual(place(out, 0, 0.8));
	expect(isWalking(plotless, 0, 0.9)).toBe(true);
	expect(seen(plotless, 5)).not.toContain(0);
	const freed = nextScene(plotless, farm([40]), 0.9);
	expect(place(freed, 0, 1)).toEqual(place(plotless, 0, 1));
	expect(spot(freed, 0, 5).pose).toBe("resting");
	expect(spot(nextScene(plotless, farm([40]), 5), 0, 5).pose).toBe("resting");
});

test("a farmhand on its way to destroy a plot turns back when the plot is used again", () => {
	const before = nextScene(null, farm([40, 41], [], 1), 0);
	const destroying = nextScene(before, farm([40], [], 1), 0);
	const again = nextScene(destroying, farm([40, 50], [], 1), 0.5);
	expect(place(again, 0, 0.5)).toEqual(place(destroying, 0, 0.5));
	expect(place(again, 0, 1)).toEqual(place(before, 0, 0));
	expect(plotsShown(again, 9)).toBe(2);
});

test("another free farmhand takes over when the one destroying a plot is called away", () => {
	const before = nextScene(null, farm([40, 41]), 0);
	const destroying = nextScene(before, farm([40]), 0);
	const elsewhere = [{ project: 2, workItem: 8 }];
	const after = nextScene(destroying, farm([40], elsewhere), 0.5);
	expect(seen(after, 0.5)).not.toContain(0);
	expect(seen(after, 0.6).filter((id) => isWalking(after, id, 0.6))).toEqual([
		1,
	]);
	expect(plotsShown(after, 0.6)).toBe(2);
	expect(plotsShown(after, 5)).toBe(1);
});

test("without motion everybody is in place at once and keeps that place", () => {
	const two = [{ farmhand: 0 }, { farmhand: 1 }];
	const before = nextScene(null, farm([40, 41], two), 0, true);
	const after = nextScene(before, farm([40], [two[1]]), 0, true);
	expect(place(after, 1, 0)).toEqual(place(before, 1, 0));
	expect(plotsShown(after, 0)).toBe(1);
	const alone = nextScene(null, farm([null]), 0);
	expect(place(after, 0, 0)).toEqual(place(alone, 0, 0));
	expect(seen(after, 0).some((id) => isWalking(after, id, 0))).toBe(false);
});

test("every look has the same poses on the same 16 by 12 body", () => {
	expect(Object.keys(LOOKS)).toEqual(["turnip", "duckling", "bee", "mole"]);
	const poses: Pose[] = [
		"resting",
		"stepLeft",
		"stepRight",
		"working",
		"wingsUp",
		"waiting",
	];
	for (const { colors, poses: drawn } of Object.values(LOOKS)) {
		expect(Object.keys(drawn)).toEqual(poses);
		expect(new Set(Object.values(drawn).map(String)).size).toBe(poses.length);
		for (const rows of Object.values(drawn)) {
			expect(rows).toHaveLength(12);
			expect(rows[0].slice(0, 10)).toBe(".....ooooo");
			for (const row of rows) {
				expect(row).toHaveLength(16);
				for (const pixel of row)
					expect([".", ...Object.keys(colors)]).toContain(pixel);
			}
		}
	}
});

test("62 hats fit the 16 by 8 hat grid and no two are drawn alike", () => {
	const hats = Object.values(HATS).map((hat) => hat.rows);
	expect(hats).toHaveLength(62);
	expect(new Set(hats.map(String)).size).toBe(62);
	expect(Object.keys(EXTRAS)).toHaveLength(4);
	for (const rows of hats) {
		expect(rows.length).toBeLessThanOrEqual(8);
		for (const row of rows) expect(row).toHaveLength(16);
	}
});

test("a farmhand's look follows from its number alone", () => {
	expect(lookOf(7)).toEqual(lookOf(7));
	expect(new Set(ids(12).map((id) => lookOf(id).look)).size).toBe(4);
	const dealt = ids(12).map((id) => Object.keys(LOOKS)[id % 4]);
	expect(ids(12).map((id) => lookOf(id).look)).not.toEqual(dealt);
});

test("the hat alone tells 62 farmhands apart", () => {
	expect(new Set(ids(62).map((id) => lookOf(id).hat)).size).toBe(62);
});
