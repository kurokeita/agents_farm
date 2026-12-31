import { writeFileSync } from "node:fs";
import { platform } from "node:os";
import { expect, type Locator, test } from "@playwright/test";
import { type Farm, ghCalls, issue, startFarm } from "./farm";

const working = {
	...issue,
	number: 8,
	title: "Greet twice",
	labels: { nodes: [] },
};
const says = (text: string) => ({
	type: "assistant",
	message: { content: [{ type: "text", text }] },
});
const token = (text: string) => ({
	type: "stream_event",
	event: { type: "content_block_delta", delta: { type: "text_delta", text } },
});
const group = { model: "opus", effort: null };
const settings = {
	reviewerCount: 0,
	browserChecks: false,
	judging: group,
	doing: group,
	instructionFiles: [],
};

let host: Farm["host"];
let post: Farm["post"];
let close: Farm["close"];
let at: Farm["at"];

test.beforeEach(async () => {
	const growing = Array.from({ length: 250 }, (_, i) => `growing line ${i}\n`);
	const output = Array.from({ length: 80 }, (_, i) => `output ${i}`).join("\n");
	const result = { type: "tool_result", tool_use_id: "a", content: output };
	const lines = [
		...Array.from({ length: 60 }, (_, i) => says(`Finished message ${i}`)),
		...growing.map(token),
		says(growing.join("")),
		{ type: "user", message: { content: [result] } },
		{ type: "result" },
	];
	const farm = await startFarm((at) => {
		writeFileSync(at("replay"), lines.map((l) => JSON.stringify(l)).join("\n"));
		return {
			gh: ghCalls([issue, working]),
			claude: { replay: at("replay"), until: at("go"), delay: 25 },
		};
	});
	({ host, post, close, at } = farm);
	await farm.addProject();
});
test.afterEach(() => close());

const fromEnd = (log: Locator) =>
	log.evaluate((e) => e.scrollHeight - e.scrollTop - e.clientHeight);

test("the run settings that Start work opens lie above the detail pane", async ({
	page,
}) => {
	await page.goto(`${host.base}/projects/1/work-items/8`);
	const pane = page.getByRole("dialog", { name: "Greet twice" });
	await pane.getByRole("button", { name: "Start work" }).click();
	const settings = page.getByRole("dialog", { name: "Start work on #8" });

	await settings.getByRole("combobox", { name: "Reviewers" }).click();
	await page.getByRole("option", { name: "5" }).click();
	await expect(
		settings.getByRole("combobox", { name: "Reviewers" }),
	).toHaveText("5");
	await settings.getByRole("button", { name: "Start run" }).click({
		trial: true,
	});
	await settings.getByRole("button", { name: "Cancel" }).click();

	await expect(settings).toBeHidden();
	await expect(pane).toBeVisible();
});

test("the Move to menu and its confirm open above the detail pane", async ({
	page,
}) => {
	await page.goto(`${host.base}/projects/1/work-items/7`);
	const trigger = page.getByRole("button", { name: "Move to… #7" });
	await trigger.click();
	await page.getByRole("menuitem", { name: "Send back to the bag" }).click();
	const confirm = page.getByRole("dialog", {
		name: "Send #7 back to the bag?",
	});
	await confirm.getByRole("button", { name: "Cancel" }).click();
	await expect(confirm).toBeHidden();
	await expect(trigger).toBeFocused();
});

test("a variable row fits the project dialog at every width, its controls equally high", async ({
	page,
}) => {
	await page.goto(host.base);
	await page.getByRole("button", { name: "Edit project" }).click();
	const dialog = page.getByRole("dialog", { name: "Edit project" });
	await dialog.getByRole("button", { name: "Add variable" }).click();
	const row = dialog
		.getByRole("textbox", { name: "Variable 1 name" })
		.locator("..");
	for (const [width, height] of [
		[360, 640],
		[1920, 1080],
		[2560, 1440],
	]) {
		await page.setViewportSize({ width, height });
		const heights = await row
			.locator("> *")
			.evaluateAll((all) => all.map((e) => e.getBoundingClientRect().height));
		expect(heights).toEqual(Array(3).fill(heights[0]));
		const hidden = await dialog.evaluate((e) => e.scrollWidth - e.clientWidth);
		expect(hidden, `hidden at ${width} px`).toBe(0);
	}
});

test("the live transcript stays pinned to its end while the last message grows", async ({
	page,
}) => {
	const external: string[] = [];
	page.on("request", (r) => {
		if (!r.url().startsWith(host.base)) external.push(r.url());
	});
	await page.emulateMedia({ reducedMotion: "reduce" });
	await page.goto(host.base);
	const seeds = page.locator(".toolbar").getByRole("button", { name: /Seed/ });
	await expect(seeds).toHaveText(/1/);
	expect(await post("/1/work-items/7/triage", settings)).toBe(200);

	const plot = page.getByRole("button", { name: /#7 Add a farewell/ });
	await plot.click({ position: { x: 120, y: 20 } });
	const pane = page.getByRole("dialog", { name: "Add a farewell" });
	await expect(pane.getByText("goodbye")).toBeVisible();
	await expect(pane.getByRole("link", { name: /Mockup/ })).toBeVisible();
	await expect(page).toHaveURL(/\/projects\/1\/work-items\/7$/);

	const overview = pane.getByRole("tab", { name: "Overview" });
	await overview.focus();
	await page.keyboard.press("ArrowRight");
	await page.keyboard.press("Enter");
	const log = pane.getByRole("log");
	await expect(log).toContainText("growing line 5\n");
	// The box shrinks in the frame in which the message grows. It waits for a late line, since the
	// scroll to the end that opening the tab started goes on for up to 5 s and hides a lost end.
	await log.evaluate((log: HTMLElement) => {
		const growth = new MutationObserver(() => {
			if (!log.textContent?.includes("growing line 235\n")) return;
			growth.disconnect();
			log.style.flex = `0 0 ${log.offsetHeight - 40}px`;
		});
		const all = { subtree: true, childList: true, characterData: true };
		growth.observe(log, all);
	});
	const heights: number[] = [];
	for (let sample = 0; sample < 12; sample++) {
		await expect.poll(() => fromEnd(log)).toBeLessThan(5);
		heights.push(await log.evaluate((e) => e.scrollHeight));
		await page.waitForTimeout(100);
	}
	expect(heights[11]).toBeGreaterThan(heights[0] + 200);
	await expect(log).toContainText("growing line 249", { timeout: 15_000 });
	await expect(log).toHaveAttribute("style", /flex/);
	await expect.poll(() => fromEnd(log)).toBeLessThan(5);
	await log.evaluate((log) => log.removeAttribute("style"));
	await expect.poll(() => fromEnd(log)).toBeLessThan(5);

	const height = () => log.evaluate((e) => e.clientHeight);
	const full = await height();
	await pane.getByRole("textbox", { name: "Feedback" }).fill("Be brief.");
	await page.keyboard.press("Enter");
	await expect.poll(height).toBeLessThan(full);
	await expect.poll(() => fromEnd(log)).toBeLessThan(5);

	await page.reload();
	await pane.getByRole("tab", { name: "Transcript" }).click();
	await expect(log).toContainText("growing line 249");
	await expect.poll(() => fromEnd(log)).toBeLessThan(5);
	expect((await log.innerText()).match(/growing line 249/g)).toHaveLength(1);

	const result = log.getByRole("button", { name: "Result output 0" });
	const top = async () => (await result.boundingBox())?.y ?? Number.NaN;
	const folded = await top();
	await result.focus();
	await page.keyboard.press("Enter");
	await expect(log).toContainText("output 79");
	await page.waitForTimeout(200);
	expect(Math.abs((await top()) - folded)).toBeLessThan(5);
	await page.keyboard.press("Enter");
	await expect(log).not.toContainText("output 79");
	await expect.poll(() => fromEnd(log)).toBeLessThan(5);

	// The list still scrolls to its end for some frames after it mounts.
	await pane.getByRole("tab", { name: "Overview" }).click();
	const moved = await pane.evaluate(async (pane) => {
		const frame = () => new Promise(requestAnimationFrame);
		pane.querySelector<HTMLElement>("[role=tab]:nth-child(2)")?.click();
		let row: HTMLElement | undefined;
		while (!row) {
			await frame();
			row = [...pane.querySelectorAll<HTMLElement>(".fold")].pop();
		}
		const button = row;
		const list = pane.querySelector("[role=log]") as HTMLElement;
		const top = () =>
			button.getBoundingClientRect().top - list.getBoundingClientRect().top;
		const before = top();
		button.click();
		for (let i = 0; i < 20; i++) await frame();
		return Math.abs(top() - before);
	});
	expect(moved).toBeLessThan(5);

	await log.focus();
	await page.keyboard.press("Home");
	await expect(log).toContainText("triage started");

	await page.mouse.click(300, 400);
	await expect(pane).toBeHidden();
	await expect(page).toHaveURL(/\/projects\/1$/);
	expect(external).toEqual([]);
});

test("a row that arrives as the box grows leaves the live transcript at its end", async ({
	page,
}) => {
	// The gaps let each scroll to the end finish. One still under way would bring a lost end back.
	const gap = Array(2).fill({ type: "system", subtype: "status" });
	const lines = [
		...Array.from({ length: 60 }, (_, i) => says(`Finished message ${i}`)),
		...Array.from({ length: 150 }, (_, i) => [says(`Row ${i}`), ...gap]).flat(),
		{ type: "result" },
	];
	writeFileSync(at("replay"), lines.map((l) => JSON.stringify(l)).join("\n"));
	await page.goto(`${host.base}/projects/1/work-items/7`);
	const pane = page.getByRole("dialog", { name: "Add a farewell" });
	await expect(pane).toBeVisible();
	expect(await post("/1/work-items/7/triage", settings)).toBe(200);
	await pane.getByRole("tab", { name: "Transcript" }).click();
	const log = pane.getByRole("log");
	await expect(log).toContainText(/Row \d/);
	await expect.poll(() => fromEnd(log)).toBeLessThan(5);

	// Many times, since only some rows arrive in that frame, and an end once lost stays lost.
	await log.evaluate(async (log: HTMLElement) => {
		// Ever longer, so the box does not keep to the rhythm of the rows.
		const wait = (i: number) => new Promise((done) => setTimeout(done, 80 + i));
		for (let i = 0; i < 30; i++) {
			log.style.flex = `0 0 ${log.offsetHeight - 40}px`;
			await wait(i);
			log.removeAttribute("style");
			// Reading the layout moves the scroll position before the list hears of the new size.
			log.getBoundingClientRect();
			await wait(i);
		}
	});
	await expect.poll(() => fromEnd(log)).toBeLessThan(5);
});

const homeKeys = ["Home", ...(platform() === "darwin" ? ["Meta+ArrowUp"] : [])];
test("one press of Home or End crosses a long transcript that was never shown", async ({
	page,
}) => {
	const long = "some words of an agent ".repeat(30);
	const lines = [
		...Array.from({ length: 100 }, (_, i) => says(`Message ${i} ${long}`)),
		{ type: "result" },
	];
	writeFileSync(at("replay"), lines.map((l) => JSON.stringify(l)).join("\n"));
	await page.goto(`${host.base}/projects/1/work-items/7`);
	const pane = page.getByRole("dialog", { name: "Add a farewell" });
	await expect(pane).toBeVisible();
	expect(await post("/1/work-items/7/triage", settings)).toBe(200);
	const log = pane.getByRole("log");
	const open = async () => {
		await pane.getByRole("tab", { name: "Transcript" }).click();
		await expect(log).toContainText("Message 99 ");
		await expect.poll(() => fromEnd(log)).toBeLessThan(5);
	};
	await open();
	// Only a fresh page has rows that the list has not measured yet.
	await page.reload();
	await open();

	await log.focus();
	// Low enough that the pane around the list scrolls too.
	await page.setViewportSize({ width: 1280, height: 400 });
	const top = (of: Locator) => of.evaluate((e) => e.scrollTop);
	await pane.evaluate((e) => e.scrollTo(0, e.scrollHeight));
	const paneTop = await top(pane);
	expect(paneTop).toBeGreaterThan(20);
	for (const key of homeKeys) {
		await page.keyboard.press(key);
		await expect.poll(() => top(log)).toBe(0);
		await expect(log).toContainText("triage started");
		await page.waitForTimeout(300);
		// A glide of the browser to the end that was still under way would go on from the start.
		expect(await top(log), `the list after ${key}`).toBe(0);
		expect(await top(pane), `the pane after ${key}`).toBe(paneTop);
		await page.keyboard.press("End");
		await expect.poll(() => fromEnd(log)).toBeLessThan(5);
	}

	// A glide of Page Up or Page Down that is under way goes on after the jump as well.
	const end = await top(log);
	await page.keyboard.press("PageUp");
	await expect.poll(() => top(log)).toBeLessThan(end - 20);
	await page.keyboard.press("End");
	await page.waitForTimeout(600);
	expect(await fromEnd(log), "End in a glide").toBeLessThan(5);
	await page.keyboard.press("Home");
	await expect.poll(() => top(log)).toBe(0);
	for (const key of ["PageDown", "ArrowDown", "End"]) {
		await page.keyboard.press(key);
		// Often enough to see the glide of Arrow Down, which is over within about 150 ms.
		await expect.poll(() => top(log), { intervals: [10] }).toBeGreaterThan(0);
		await page.keyboard.press("Home");
		await page.waitForTimeout(600);
		expect(await top(log), `Home just after ${key}`).toBe(0);
	}
});

// Only macOS scrolls to the end with Cmd+Down.
const endKeys = ["End", ...(platform() === "darwin" ? ["Meta+ArrowDown"] : [])];
for (const key of endKeys) {
	test(`${key} follows the live transcript again`, async ({ page }) => {
		await page.goto(`${host.base}/projects/1/work-items/7`);
		const pane = page.getByRole("dialog", { name: "Add a farewell" });
		await expect(pane).toBeVisible();
		expect(await post("/1/work-items/7/triage", settings)).toBe(200);
		await pane.getByRole("tab", { name: "Transcript" }).click();
		const log = pane.getByRole("log");
		await expect(log).toContainText("growing line 5\n");
		const height = () => log.evaluate((e) => e.scrollHeight);
		const scrollUp = (top = 0) =>
			expect(async () => {
				await log.evaluate((e, top) => e.scrollTo(0, top), top);
				await page.waitForTimeout(100);
				expect(await fromEnd(log)).toBeGreaterThan(300);
			}).toPass();

		await scrollUp();
		await log.focus();
		await page.keyboard.press(key);
		await expect.poll(() => fromEnd(log)).toBeLessThan(5);
		const before = await height();
		await expect.poll(height).toBeGreaterThan(before + 200);
		await expect.poll(() => fromEnd(log)).toBeLessThan(5);

		// A box that grows in the frame in which the text does, as when the agent has read feedback.
		// Several times, since only some of them meet in one frame, and an end once lost stays lost.
		await log.evaluate(async (log: HTMLElement) => {
			const wait = () => new Promise((done) => setTimeout(done, 100));
			for (let i = 0; i < 12; i++) {
				log.style.flex = `0 0 ${log.offsetHeight - 40}px`;
				await wait();
				log.removeAttribute("style");
				await wait();
			}
		});
		await expect.poll(() => fromEnd(log)).toBeLessThan(5);

		// Not from the end, where the key does nothing if it comes before the glide to the top begins.
		await scrollUp(500);
		await page.keyboard.press("Home");
		await page.waitForTimeout(30);
		await page.keyboard.press(key);
		await page.waitForTimeout(500);
		await expect.poll(() => fromEnd(log)).toBeLessThan(5);

		await scrollUp();
		await page.keyboard.press(`Shift+${key}`);
		await page.waitForTimeout(300);
		expect(await log.evaluate((e) => e.scrollTop)).toBeLessThan(5);
	});
}
