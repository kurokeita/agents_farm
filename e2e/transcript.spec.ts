import { execFileSync } from "node:child_process";
import {
	mkdirSync,
	mkdtempSync,
	readFileSync,
	rmSync,
	symlinkSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { expect, type Locator, test } from "@playwright/test";
import { type Host, startHost, stop } from "./processes";

const repo = "acme/widgets";
const issue = {
	number: 7,
	title: "Add a farewell",
	url: `https://github.com/${repo}/issues/7`,
	body: "Say **goodbye**.\n\n![Mockup](https://example.com/a.png)",
	state: "OPEN",
	stateReason: null,
	labels: { nodes: [{ name: "needs-info" }] },
	assignees: { nodes: [{ login: "me" }] },
	closedByPullRequestsReferences: { nodes: [] },
};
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

function scenario(replay: string, until: string) {
	const query = readFileSync("src/github_issues.graphql", "utf8");
	const graphql = (operation: string, options: string[], answer: unknown) => ({
		args: [
			...["api", "graphql", ...options, "-f", "owner=acme"],
			...["-f", "name=widgets", "-f", `operationName=${operation}`],
			...["-f", `query=${query}`],
		],
		stdout: JSON.stringify(answer),
	});
	const page = (repository: unknown) => ({
		data: { viewer: { login: "me" }, repository },
	});
	const auth = `issue list --repo ${repo} --state all --limit 1 --json number`;
	return {
		gh: [
			graphql(
				"Issues",
				["--paginate", "--slurp"],
				[page({ issues: { nodes: [issue, working] } })],
			),
			graphql("OneIssue", ["-F", "number=7"], page({ issue })),
			{ args: auth.split(" "), stdout: "[]" },
			{ args: ["repo", "view", repo, "--json", "nameWithOwner"], stdout: "{}" },
		],
		claude: { replay, until, delay: 25 },
	};
}

let folder: string;
let host: Host;

const post = (path: string, body: unknown) =>
	fetch(`${host.base}/api/projects${path}`, {
		method: "POST",
		headers: { "content-type": "application/json" },
		body: JSON.stringify(body),
	}).then((r) => r.status);

test.beforeEach(async () => {
	folder = mkdtempSync(join(tmpdir(), "agents_farm-transcript-"));
	const at = (name: string) => join(folder, name);
	const git = (...args: string[]) =>
		execFileSync("git", [
			...["-c", "user.name=t", "-c", "user.email=t@example.com"],
			...args,
		]);
	git("init", "-q", "--bare", "-b", "main", at("remote"));
	git("init", "-q", "-b", "main", at("clone"));
	const inClone = (...args: string[]) => git("-C", at("clone"), ...args);
	inClone("commit", "-q", "--allow-empty", "-m", "first");
	inClone("remote", "add", "origin", `https://github.com/${repo}.git`);

	mkdirSync(at("bin"));
	for (const fake of ["gh", "az", "claude"]) {
		symlinkSync(resolve("fakes", fake), join(at("bin"), fake));
	}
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
	writeFileSync(at("replay"), lines.map((l) => JSON.stringify(l)).join("\n"));
	writeFileSync(
		at("scenario.json"),
		JSON.stringify(scenario(at("replay"), at("go"))),
	);
	host = await startHost("target/release/agents_farm", at("data"), "0", {
		PATH: `${at("bin")}:${process.env.PATH}`,
		AGENTS_FARM_FAKE_SCENARIO: at("scenario.json"),
		AGENTS_FARM_POLL_INTERVAL_MS: "200",
	});
	const project = {
		name: "Widgets",
		tracker: "github",
		trackerUrl: `https://github.com/${repo}`,
		clonePath: at("clone"),
	};
	expect(await post("", project)).toBe(200);
	// The project needs a github.com origin when it is saved, and git a local one from here on.
	inClone("remote", "set-url", "origin", at("remote"));
	inClone("push", "-q", "origin", "main");
});
test.afterEach(async () => {
	await stop(host.child);
	rmSync(folder, { recursive: true, force: true });
});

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
	const group = { model: "opus", effort: null };
	const settings = {
		reviewerCount: 0,
		browserChecks: false,
		judging: group,
		doing: group,
		instructionFiles: [],
	};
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
	const heights: number[] = [];
	for (let sample = 0; sample < 12; sample++) {
		await expect.poll(() => fromEnd(log)).toBeLessThan(5);
		heights.push(await log.evaluate((e) => e.scrollHeight));
		await page.waitForTimeout(100);
	}
	expect(heights[11]).toBeGreaterThan(heights[0] + 200);
	await expect(log).toContainText("growing line 249", { timeout: 15_000 });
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
