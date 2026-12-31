import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import {
	type Farm,
	ghCalls,
	issue,
	pullRequest,
	startFarm,
	trackerUrl,
} from "./farm";

test.use({ reducedMotion: "reduce" });

const replay = resolve("fakes/fixtures/claude-triage.jsonl");
const briefed = { status: "done", summary: "Tagged and briefed." };
const triage = { replay, result: { structured_output: briefed } };

let farm: Farm;
test.afterEach(() => farm.close());

const toolbarButton = (page: Page, name: string) =>
	page.locator(".toolbar").getByRole("button", { name });

test("the dev adds a project from the empty first screen, by keyboard", async ({
	page,
}) => {
	farm = await startFarm(() => ({ gh: ghCalls([issue]) }));
	await page.goto(farm.host.base);
	const dialog = page.getByRole("dialog", { name: "Add project" });
	const press = (key: string) => page.keyboard.press(key);

	const name = dialog.getByLabel("Name", { exact: true });
	await expect(name).toBeFocused();
	await press("Shift+Tab");
	await expect(dialog.getByRole("button", { name: "Close" })).toBeFocused();
	await press("Tab");
	await expect(name).toBeFocused();
	await page.keyboard.type("Widgets");
	await press("Tab");
	await expect(dialog.getByRole("combobox", { name: "Tracker" })).toHaveText(
		"GitHub",
	);
	await press("Tab");
	await page.keyboard.type(trackerUrl);
	await press("Tab");
	const browse = dialog.getByRole("button", { name: "Browse: Clone path" });
	await expect(browse).toBeFocused();
	await press("Enter");
	const picker = page.getByRole("dialog", { name: "Choose clone folder" });
	await picker.getByRole("button", { name: "clone" }).press("Enter");
	await expect(picker.getByText(/\/clone$/)).toBeVisible();
	// The opened folder's button is gone, and Base UI takes the focus once more in the next frame.
	await page.evaluate(() => new Promise(requestAnimationFrame));
	await picker
		.getByRole("button", { name: "Choose this folder" })
		.press("Enter");
	await expect(browse).toBeFocused();
	await dialog.getByRole("button", { name: "Save" }).press("Enter");

	await expect(dialog).toBeHidden();
	const canvas = page.getByRole("img", { name: "Farm of Widgets" });
	await expect(canvas).toBeVisible();
	const seedBag = toolbarButton(page, "Seed bag · 1");
	await seedBag.press("Enter");
	const bag = page.getByRole("dialog", { name: /Seed bag/ });
	await expect(
		bag
			.getByRole("region", { name: "Needs-info" })
			.getByRole("button", { name: "Add a farewell" }),
	).toBeVisible();
	await press("Escape");
	await expect(bag).toBeHidden();
	await expect(seedBag).toBeFocused();
});

test("the browser's Back opens a detail pane only once the project dialog is closed", async ({
	page,
}) => {
	farm = await startFarm(() => ({ gh: ghCalls([issue]) }));
	await farm.addProject();
	await page.goto(`${farm.host.base}/projects/1/work-items/7`);
	const pane = page.getByRole("dialog", { name: "Add a farewell" });
	await expect(pane).toBeVisible();
	await page.keyboard.press("Escape");
	await expect(pane).toBeHidden();
	const gear = page.getByRole("button", { name: "Edit project" });
	await gear.press("Enter");
	const dialog = page.getByRole("dialog", { name: "Edit project" });
	const name = dialog.getByLabel("Name", { exact: true });
	await expect(name).toBeFocused();
	await name.fill("Typed");

	await page.goBack();
	await expect(page).toHaveURL(/\/work-items\/7$/);
	await page.keyboard.type("!");
	await expect(name).toHaveValue("Typed!");
	await expect(page.locator("[role=dialog]")).toHaveCount(1);

	await page.keyboard.press("Escape");
	await expect(dialog).toBeHidden();
	await expect(pane.locator(":focus")).toBeVisible();
	await page.keyboard.press("Escape");
	await expect(pane).toBeHidden();
	await expect(gear).toBeFocused();
});

test("the dev refreshes the project on a phone, by keyboard, ahead of its next poll", async ({
	page,
}) => {
	farm = await startFarm(() => ({ gh: ghCalls([issue]) }), 600_000);
	await farm.addProject();
	await page.setViewportSize({ width: 360, height: 740 });
	await page.goto(farm.host.base);
	await expect(toolbarButton(page, "Seed bag · 1")).toBeVisible();
	const another = { ...issue, number: 8, title: "Add a greeting" };
	const script = (gh: unknown) =>
		writeFileSync(farm.at("scenario.json"), JSON.stringify({ gh }));
	script(ghCalls([issue, another]));

	const refresh = page.getByRole("button", { name: "Refresh project" });
	await expect(refresh).toBeInViewport({ ratio: 1 });
	await refresh.press("Enter");

	await expect(toolbarButton(page, "Seed bag · 2")).toBeVisible();
	await expect(refresh).toBeFocused();

	script([]);
	await refresh.press("Enter");
	const error = page.locator(".top-bar").getByRole("alert");
	await expect(error).toContainText("unscripted call");
	const width = await page.evaluate(() => document.body.scrollWidth);
	expect(width).toBe(360);
	await expect(toolbarButton(page, "Inbox (1)")).toBeInViewport({ ratio: 1 });
});

test("a pinned inbox leaves a narrow window to the farm and is beside it again in a wide one", async ({
	page,
}) => {
	farm = await startFarm(() => ({ gh: ghCalls([issue]) }));
	await farm.addProject();
	const resize = (width: number) =>
		page.setViewportSize({ width, height: 740 });
	await resize(1280);
	await page.goto(farm.host.base);
	const beside = page.getByRole("complementary", { name: "Inbox" });
	const over = page.getByRole("dialog", { name: "Inbox" });
	const inbox = toolbarButton(page, "Inbox (0)");
	await inbox.click();
	await over.getByRole("button", { name: "Pin" }).click();
	await expect(beside).toBeVisible();

	const farmAt = (x: number, width: number) =>
		expect
			.poll(() => page.getByRole("main").boundingBox())
			.toMatchObject({ x, width });
	await resize(719);
	await farmAt(0, 719);
	await resize(360);
	await page.goto(`${farm.host.base}/projects/1/work-items/7`);
	const pane = page.getByRole("dialog", { name: "Add a farewell" });
	await expect(pane).toBeVisible();
	expect(await pane.boundingBox()).toMatchObject({ x: 0, width: 360 });
	await page.keyboard.press("Escape");
	await expect(pane).toBeHidden();
	await farmAt(0, 360);
	await inbox.click();
	await expect(over.getByRole("button", { name: "Unpin" })).toBeVisible();

	await resize(720);
	await expect(beside).toBeVisible();
	await farmAt(360, 360);
	await page.goto(`${farm.host.base}/projects/1/work-items/7`);
	await expect(pane).toBeVisible();
	expect(await pane.boundingBox()).toMatchObject({ x: 360, width: 360 });
	for (const at of [pane, pane.getByRole("tablist"), page.locator("html")]) {
		const hidden = await at.evaluate((e) => e.scrollWidth - e.clientWidth);
		expect(hidden, `${at}`).toBe(0);
	}
	await page.keyboard.press("Escape");
	await expect(pane).toBeHidden();
	await beside.getByRole("button", { name: "Close the inbox" }).click();
	await expect(beside).toBeHidden();
	await expect(over).toBeHidden();
	await inbox.click();
	await expect(beside).toBeVisible();
});

test("the dev plants a seed for triage and reads its live transcript", async ({
	page,
}) => {
	farm = await startFarm((at) => ({
		gh: ghCalls([issue]),
		claude: { ...triage, asks: false, until: at("go") },
	}));
	await farm.addProject();
	await page.goto(farm.host.base);

	await toolbarButton(page, "Seed bag · 1").press("Enter");
	const bag = page.getByRole("dialog", { name: /Seed bag/ });
	const plant = bag.getByRole("button", { name: "Plant for triage #7" });
	await plant.press("Enter");
	const settings = page.getByRole("dialog", { name: "Triage #7" });
	await page.keyboard.press("Escape");
	await expect(settings).toBeHidden();
	await expect(plant).toBeFocused();
	await plant.press("Enter");
	await settings.getByRole("button", { name: "Start run" }).press("Enter");
	await expect(plant).toBeHidden();
	await page.keyboard.press("Escape");
	await expect(bag).toBeHidden();

	const plot = page.getByRole("button", { name: /#7 Add a farewell/ });
	await expect(plot).toContainText("Triaging · agent active");
	await plot.click();
	const pane = page.getByRole("dialog", { name: "Add a farewell" });
	await pane.getByRole("tab", { name: "Transcript" }).click();
	await expect(pane.getByText("RUNNING at triage")).toBeVisible();
	const log = pane.getByRole("log");
	await expect(log).toContainText("Echo marker and push main to origin");
	await expect(log).not.toContainText("Tagged and briefed.");
	writeFileSync(farm.at("go"), "");
	await expect(log).toContainText("Tagged and briefed.");
	await expect(pane.getByText("FINISHED at triage")).toBeVisible();
});

test("the dev plants a seed that starts in another working directory with one added", async ({
	page,
}) => {
	farm = await startFarm(() => ({
		gh: ghCalls([issue]),
		claude: { ...triage, asks: false },
	}));
	const workingDirectories = ["apps/api", "apps/web", "docs"];
	for (const folder of workingDirectories) {
		mkdirSync(farm.at(`clone/${folder}`), { recursive: true });
		writeFileSync(farm.at(`clone/${folder}/README.md`), "");
	}
	farm.inClone("add", ".");
	farm.inClone("commit", "-q", "-m", "apps");
	await farm.addProject({ workingDirectories });
	await page.goto(farm.host.base);

	await toolbarButton(page, "Seed bag · 1").press("Enter");
	await page.getByRole("button", { name: "Plant for triage #7" }).click();
	const settings = page.getByRole("dialog", { name: "Triage #7" });
	const start = settings.getByRole("combobox", { name: "Start in" });
	await expect(start).toHaveText("apps/api");
	await start.click();
	await page.getByRole("option", { name: "apps/web" }).click();
	await expect(start).toHaveText("apps/web");
	await expect(
		settings.getByRole("checkbox", { name: "Add apps/web" }),
	).toBeHidden();
	await settings.getByRole("checkbox", { name: "Add docs" }).click();
	await settings.getByRole("button", { name: "Start run" }).click();
	await expect(settings).toBeHidden();

	const calls = () => readFileSync(farm.at("calls.jsonl"), "utf8");
	await expect(() => expect(calls()).toContain('"claude":')).toPass();
	const line = calls()
		.split("\n")
		.find((call) => call.includes('"claude":'));
	const { claude: args, cwd } = JSON.parse(line as string);
	expect(cwd).toMatch(/\/\.claude\/worktrees\/\d+-triage-[^/]+\/apps\/web$/);
	const added = args.filter(
		(_: string, i: number) => args[i - 1] === "--add-dir",
	);
	expect(added).toEqual([cwd.replace(/apps\/web$/, "docs")]);
});

test("the dev answers an agent's question in the inbox, by keyboard, and the run ends", async ({
	page,
}) => {
	farm = await startFarm(() => ({ gh: ghCalls([issue]), claude: triage }));
	await farm.addProject();
	await page.goto(farm.host.base);
	await toolbarButton(page, "Seed bag · 1").press("Enter");
	await page.getByRole("button", { name: "Plant for triage #7" }).click();
	await page.getByRole("button", { name: "Start run" }).click();
	await page.getByRole("button", { name: "Close the bag" }).click();

	await toolbarButton(page, "Inbox (1)").press("Enter");
	const inbox = page.getByRole("dialog", { name: "Inbox" });
	await expect(inbox).toContainText("Should the farewell say Bye or Goodbye?");
	await expect(inbox).toContainText("Open #7 Add a farewell");
	await inbox.getByRole("button", { name: /^Goodbye/ }).press("Enter");
	await expect(inbox).toContainText("Nothing waits on you.");
	await expect(inbox).toBeFocused();
	await page.keyboard.press("Escape");
	await expect(toolbarButton(page, "Inbox (0)")).toBeFocused();

	await toolbarButton(page, "Seed bag · 1").press("Enter");
	await page.getByRole("button", { name: "Add a farewell" }).press("Enter");
	const pane = page.getByRole("dialog", { name: "Add a farewell" });
	await pane.getByRole("tab", { name: "Transcript" }).click();
	await expect(pane.getByRole("log")).toContainText("Tagged and briefed.");
	await expect(pane.getByText("FINISHED at triage")).toBeVisible();
	const calls = readFileSync(farm.at("calls.jsonl"), "utf8");
	expect(calls).toContain(
		'"answers":{"Should the farewell say Bye or Goodbye?":"Goodbye"}',
	);
});

test("a half-typed answer keeps the focus and the caret when a wider window puts the inbox beside the farm", async ({
	page,
}) => {
	farm = await startFarm(() => ({ gh: ghCalls([issue]), claude: triage }));
	await farm.addProject();
	await page.addInitScript(() => localStorage.setItem("inboxPinned", "true"));
	await page.setViewportSize({ width: 719, height: 740 });
	await page.goto(farm.host.base);
	await toolbarButton(page, "Seed bag · 1").click();
	await page.getByRole("button", { name: "Plant for triage #7" }).click();
	await page.getByRole("button", { name: "Start run" }).click();
	await page.getByRole("button", { name: "Close the bag" }).click();
	const button = toolbarButton(page, "Inbox (1)");
	await button.click();
	const answer = page.getByRole("textbox", { name: "Your own answer" });
	await answer.click();
	await page.keyboard.type("Cio");
	await page.keyboard.press("ArrowLeft");

	await page.setViewportSize({ width: 720, height: 740 });
	const beside = page.getByRole("complementary", { name: "Inbox" });
	await expect(beside).toBeVisible();
	await expect(page.getByRole("dialog")).toBeHidden();
	await expect(answer).toBeFocused();
	await page.keyboard.type("a");
	await expect(answer).toHaveValue("Ciao");

	await page.getByRole("button", { name: "Add project" }).focus();
	await page.keyboard.press("Tab");
	const unpin = beside.getByRole("button", { name: "Unpin" });
	await expect(unpin).toBeFocused();
});

const ready = { ...issue, labels: { nodes: [{ name: "ready-for-agent" }] } };
const unready =
	"issue edit 7 --repo acme/widgets --remove-label ready-for-agent";
const drafted = {
	...issue,
	labels: { nodes: [] },
	closedByPullRequestsReferences: {
		nodes: [{ isDraft: true, state: "OPEN", url: pullRequest, headRefOid: "" }],
	},
};

test("an open Move to menu keeps the focus when its work item changes state", async ({
	page,
}) => {
	farm = await startFarm(() => ({ gh: ghCalls([ready]) }));
	await farm.addProject();
	await page.goto(`${farm.host.base}/projects/1/work-items/7`);
	const move = page.getByRole("button", { name: "Move to… #7" });
	await move.press("Enter");
	const menu = page.getByRole("menu");
	const human = menu.getByRole("menuitem", { name: "Ready-for-human" });
	await expect(human).toBeFocused();

	const gh = ghCalls([drafted]);
	writeFileSync(farm.at("scenario.json"), JSON.stringify({ gh }));
	await expect(human).toBeHidden();
	await page.keyboard.press("ArrowDown");
	await expect(menu.getByRole("menuitem", { name: "Publish" })).toBeFocused();
	await page.keyboard.press("Escape");
	await expect(menu).toBeHidden();
	await expect(move).toBeFocused();
});

const group = { model: "opus", effort: null };
const workSettings = {
	reviewerCount: 1,
	browserChecks: false,
	judging: group,
	doing: group,
	instructionFiles: [],
};

/** Its one entry is the teardown Notice of a work item that was closed during its run. */
async function pinnedInboxWithTeardownDue(page: Page) {
	farm = await startFarm((at) => {
		const closed = { ...ready, state: "CLOSED", stateReason: "COMPLETED" };
		const after = { gh: ghCalls([closed]) };
		writeFileSync(at("closed.json"), JSON.stringify(after));
		const run = `mv ${at("closed.json")} ${at("scenario.json")}`;
		return {
			gh: [...ghCalls([ready]), { args: unready.split(" ") }],
			claude: { replay, asks: false, run },
		};
	});
	await farm.addProject();
	expect(await farm.post("/1/work-items/7/work", workSettings)).toBe(200);
	await page.addInitScript(() => localStorage.setItem("inboxPinned", "true"));
	await page.setViewportSize({ width: 1280, height: 740 });
	await page.goto(farm.host.base);
	const inbox = page.getByRole("complementary", { name: "Inbox" });
	await expect(inbox).toContainText("Worktree teardown due", {
		timeout: 15_000,
	});
	return inbox;
}

test("the Inbox button gets the focus when a narrow window takes the pinned inbox away under its confirm", async ({
	page,
}) => {
	const inbox = await pinnedInboxWithTeardownDue(page);
	await inbox.getByRole("button", { name: "Tear down" }).press("Enter");
	const confirm = page.getByRole("dialog", { name: /^Tear down/ });
	await expect(confirm.getByRole("button", { name: "Cancel" })).toBeFocused();
	// The git of its check would outlive the host and write to the farm's folder.
	await expect(
		confirm.getByRole("button", { name: "Tear down" }),
	).toBeEnabled();

	await page.setViewportSize({ width: 719, height: 740 });
	await expect(confirm).toBeHidden();
	await expect(inbox).toBeHidden();
	// Base UI returns the focus just after the dialog is gone.
	await page.evaluate(() => new Promise(requestAnimationFrame));
	await expect(toolbarButton(page, "Inbox (1)")).toBeFocused();
});

test("the Inbox button gets the focus when a pane opened from the pinned inbox closes in a narrow window", async ({
	page,
}) => {
	const inbox = await pinnedInboxWithTeardownDue(page);
	await inbox.getByRole("button", { name: "Open #7" }).press("Enter");
	const pane = page.getByRole("dialog", { name: "Add a farewell" });
	await expect(pane.locator(":focus")).toBeVisible();

	await page.setViewportSize({ width: 719, height: 740 });
	await expect(inbox).toBeHidden();
	await page.keyboard.press("Escape");
	await expect(pane).toBeHidden();
	await page.evaluate(() => new Promise(requestAnimationFrame));
	await expect(toolbarButton(page, "Inbox (1)")).toBeFocused();
});

test("a work item leaves the other project on its tracker until its worktree is torn down", async ({
	page,
}) => {
	farm = await startFarm((at) => ({
		gh: [...ghCalls([ready]), { args: unready.split(" ") }],
		claude: { ...triage, asks: false, until: at("never") },
	}));
	await farm.addProject();
	await farm.addWebProject();
	const web = await page.context().newPage();
	await web.goto(`${farm.host.base}/projects/2`);
	await expect(toolbarButton(web, "Seed bag · 1")).toBeVisible();
	await page.goto(`${farm.host.base}/projects/1`);

	await toolbarButton(page, "Seed bag · 1").press("Enter");
	const plant = page.getByRole("button", { name: "Plant and start work #7" });
	await plant.press("Enter");
	await page.getByRole("button", { name: "Start run" }).press("Enter");

	await expect(toolbarButton(web, "Seed bag · 0")).toBeVisible();
	await expect(web.getByRole("button", { name: /#7/ })).toBeHidden();
	await page.goto(`${farm.host.base}/projects/1/work-items/7`);
	const pane = page.getByRole("dialog", { name: "Add a farewell" });
	const tearDown = pane.getByRole("button", { name: "Tear down" });
	await pane.getByRole("tab", { name: "Transcript" }).press("Enter");
	await pane.getByRole("button", { name: "Stop" }).press("Enter");
	await expect(tearDown).toBeEnabled({ timeout: 15_000 });
	await expect(toolbarButton(web, "Seed bag · 0")).toBeVisible();
	await tearDown.press("Enter");
	const confirm = page
		.getByRole("dialog", { name: "Tear down the worktree" })
		.getByRole("button", { name: "Tear down" });
	await expect(confirm).toBeEnabled();
	await confirm.press("Enter");

	await expect(toolbarButton(web, "Seed bag · 1")).toBeVisible();
	await toolbarButton(web, "Seed bag · 1").press("Enter");
	await expect(
		web.getByRole("button", { name: "Plant and start work #7" }),
	).toBeVisible();
});

test("a project's name of one long word wraps on a phone wherever it shows", async ({
	page,
}) => {
	const another = { ...issue, number: 8, title: "Add a greeting" };
	const gh = ghCalls([issue, another]);
	farm = await startFarm(() => ({ gh, claude: triage }));
	const name = "acmewidgets".repeat(8);
	await farm.addProject({ name });
	await farm.addWebProject();
	await page.setViewportSize({ width: 360, height: 640 });
	const fits = async (at: Locator) => {
		await expect(at).toContainText(name);
		for (const box of [page.locator("html"), at]) {
			const hidden = await box.evaluate((e) => e.scrollWidth - e.clientWidth);
			expect(hidden, `${box}`).toBe(0);
		}
	};
	await page.goto(`${farm.host.base}/projects/1`);
	await fits(page.getByRole("tab", { name }));
	await page.getByRole("button", { name: "Edit project" }).click();
	await page.getByRole("button", { name: "Remove project" }).click();
	await fits(page.getByRole("dialog", { name: `Remove ${name}?` }));

	await page.goto(`${farm.host.base}/projects/2`);
	await toolbarButton(page, "Seed bag · 2").click();
	await page.getByRole("button", { name: "Plant for triage #7" }).click();
	expect(await farm.post("/1/work-items/7/triage", workSettings)).toBe(200);
	await page.getByRole("button", { name: "Start run" }).click();
	const bag = page.getByRole("dialog", { name: /Seed bag/ });
	await fits(bag.getByRole("alert"));
	await bag.getByRole("button", { name: another.title }).click();
	await fits(page.getByRole("dialog", { name: another.title }));
	await page.keyboard.press("Escape");
	await expect(bag).toBeVisible();
	await page.keyboard.press("Escape");
	await expect(bag).toBeHidden();
	await fits(page.getByRole("main").getByRole("alert"));

	await toolbarButton(page, "Inbox (1)").click();
	const inbox = page.getByRole("dialog", { name: "Inbox" });
	await fits(inbox);
	await inbox.getByRole("button", { name: "Open #7" }).click();
	await fits(page.getByRole("dialog", { name: "Add a farewell" }));
});

const isUncovered = (at: Locator) =>
	at.evaluate((e) => {
		const { x, y, width, height } = e.getBoundingClientRect();
		return [0.1, 0.5, 0.9].every((part) =>
			e.contains(document.elementFromPoint(x + width / 2, y + height * part)),
		);
	});

test("a refused save is in view on a phone, wherever the project dialog is scrolled to", async ({
	page,
}) => {
	farm = await startFarm(() => ({ gh: ghCalls([issue]) }));
	await farm.addProject();
	await page.setViewportSize({ width: 360, height: 640 });
	await page.goto(farm.host.base);
	await page.getByRole("button", { name: "Edit project" }).click();
	const dialog = page.getByRole("dialog", { name: "Edit project" });
	const template = dialog.getByLabel("Branch name template");
	await template.focus();
	// At the edge where the refusal is to stick.
	await template.evaluate((e) => e.scrollIntoView({ block: "end" }));
	await template.press("Enter");

	const refusal = dialog.getByRole("alert");
	await expect(refusal).toContainText("origin remote is not a URL");
	await expect(refusal).toBeInViewport({ ratio: 1 });
	await expect(template).toBeFocused();
	expect(await isUncovered(template)).toBe(true);
	const save = dialog.getByRole("button", { name: "Save" });
	while (!(await save.evaluate((e) => e === document.activeElement))) {
		await page.keyboard.press("Tab");
		expect(await isUncovered(page.locator(":focus"))).toBe(true);
	}
	await expect(refusal).toBeInViewport({ ratio: 1 });
});

test("the reason for a refused Plant is in view on a phone, at the seed", async ({
	page,
}) => {
	// The label is not scripted, so the start of work fails.
	farm = await startFarm(() => ({ gh: ghCalls([ready]) }));
	await farm.addProject();
	await page.setViewportSize({ width: 360, height: 640 });
	await page.goto(farm.host.base);
	await toolbarButton(page, "Seed bag · 1").click();
	const bag = page.getByRole("dialog", { name: /Seed bag/ });
	await page.route("**/filters/seed-bag", (route) => route.abort());
	await bag.getByLabel("Work item id").fill("7");
	await expect(bag.getByRole("alert")).toContainText("Saving the filter");
	const plant = page.getByRole("button", { name: "Plant and start work #7" });
	await plant.press("Enter");
	await page.getByRole("button", { name: "Start run" }).press("Enter");

	const refusal = bag.getByRole("alert").filter({ hasText: "Plant failed" });
	await expect(refusal).toBeInViewport({ ratio: 1 });
	await expect(plant).toBeInViewport({ ratio: 1 });
	expect(await isUncovered(refusal)).toBe(true);
	expect(await isUncovered(plant)).toBe(true);
	const tags = bag.getByRole("combobox", { name: "Tags" });
	await expect(tags).toBeDisabled();
	await tags.evaluate((e) => {
		const top = (at: Element) => at.getBoundingClientRect().top;
		const panel = e.closest(".panel") as Element;
		panel.scrollTop += top(e) - top(panel) - 20;
	});
	expect(await isUncovered(tags)).toBe(false);
});

test("the dev starts work on a ready work item and finds its draft pull request", async ({
	page,
}) => {
	const summary = `Built in [#9](${pullRequest}).`;
	farm = await startFarm((at) => {
		const claude = {
			replay,
			asks: false,
			result: { structured_output: null },
			outcome: { status: "done", summary, pullRequest },
			stages: {
				"draft-pr": { run: `mv ${at("drafted.json")} ${at("scenario.json")}` },
			},
		};
		const after = { gh: ghCalls([drafted]), claude };
		writeFileSync(at("drafted.json"), JSON.stringify(after));
		return { gh: [...ghCalls([ready]), { args: unready.split(" ") }], claude };
	});
	await farm.addProject();
	await page.goto(farm.host.base);

	await toolbarButton(page, "Seed bag · 1").press("Enter");
	const plant = page.getByRole("button", { name: "Plant and start work #7" });
	await plant.press("Enter");
	const settings = page.getByRole("dialog", { name: "Start work on #7" });
	const reviewers = settings.getByRole("combobox", { name: "Reviewers" });
	await reviewers.press("Enter");
	await page.getByRole("option", { name: "0" }).press("Enter");
	await expect(reviewers).toHaveText("0");
	await settings.getByRole("button", { name: "Start run" }).press("Enter");
	await expect(settings).toBeHidden();
	await page.keyboard.press("Escape");

	const plot = page.getByRole("button", { name: /#7 Add a farewell/ });
	await expect(plot).toContainText("Drafted", { timeout: 15_000 });
	await toolbarButton(page, "Inbox (1)").press("Enter");
	await page.getByRole("button", { name: "Open #7" }).press("Enter");
	const pane = page.getByRole("dialog", { name: "Add a farewell" });
	await expect(pane.getByText("drafted", { exact: true })).toBeVisible();
	await pane.getByRole("tab", { name: "Inbox (1)" }).click();
	await expect(pane).toContainText("Run finished");
	await expect(pane.getByRole("link", { name: "#9" })).toHaveAttribute(
		"href",
		pullRequest,
	);
});

test("the dev fixes a parked finding and a review thread on the open pull request and posts an edited reply, by keyboard", async ({
	page,
}) => {
	test.slow();
	const finding = {
		title: "An empty name is not greeted",
		file: "src/farewell.ts",
		line: 3,
		body: "The farewell drops it.",
	};
	const judged = {
		...finding,
		score: 60,
		verdict: "confirmed",
		reason: "It may be meant.",
	};
	const thread = {
		id: "a",
		isResolved: false,
		path: "src/farewell.ts",
		line: 9,
		comments: {
			totalCount: 1,
			nodes: [
				{
					url: `${pullRequest}#discussion_a`,
					body: "Say it **twice**.",
					author: { login: "someone" },
				},
			],
		},
	};
	const done = { status: "done", summary: "Did it." };
	const claude = {
		replay,
		asks: false,
		result: { structured_output: null },
		outcome: { ...done, pullRequest },
	};
	const found = (findings: unknown[]) => ({
		result: { structured_output: { ...done, findings } },
	});
	const row = { result: "fixed", reason: "In a commit." };
	const commit =
		"git -c user.name=t -c user.email=t@example.com commit -q --allow-empty -m greeted";
	farm = await startFarm((at) => {
		const rework = {
			asks: true,
			run: commit,
			outcome: {
				...done,
				rows: [
					{ ...row, row: 1 },
					{ ...row, row: 2, reply: "It says it twice." },
				],
			},
		};
		const push = { run: "git push -q origin HEAD" };
		const reply = readFileSync("src/github_reply.graphql", "utf8");
		const fields = ["-f", `query=${reply}`, "-f", "thread=a", "-F", "body=@-"];
		const after = {
			gh: [
				...ghCalls([drafted], [thread]),
				{ args: ["api", "graphql", ...fields] },
			],
			claude: {
				...claude,
				stages: { rework, review: found([]), judge: found([]), push },
			},
		};
		writeFileSync(at("drafted.json"), JSON.stringify(after));
		const draft = `git push -q origin HEAD && mv ${at("drafted.json")} ${at("scenario.json")}`;
		const stages = {
			review: found([finding]),
			judge: found([judged]),
			"draft-pr": { run: draft },
		};
		return {
			gh: [...ghCalls([ready]), { args: unready.split(" ") }],
			claude: { ...claude, stages },
		};
	});
	await farm.addProject();
	expect(await farm.post("/1/work-items/7/work", workSettings)).toBe(200);
	await page.goto(`${farm.host.base}/projects/1/work-items/7`);
	const pane = page.getByRole("dialog", { name: "Add a farewell" });
	const fix = pane.getByRole("button", { name: "Fix", exact: true });
	const press = (key: string) => page.keyboard.press(key);

	await expect(fix).toBeVisible({ timeout: 45_000 });
	await fix.press("Enter");
	const dialog = page.getByRole("dialog", { name: "Fix #7" });
	const parked = dialog.getByRole("group", { name: finding.title });
	await expect(parked).toBeVisible();
	await expect(dialog).toBeFocused();
	const start = dialog.getByRole("button", { name: "Fix" });
	await expect(start).toHaveAttribute("aria-disabled", "true");
	await press("Tab");
	await expect(parked.getByRole("checkbox")).toBeFocused();
	await press("Space");
	await press("Tab");
	await page.keyboard.type("Greet it too.");
	await press("Tab");
	await expect(parked.getByRole("checkbox", { name: "Details" })).toBeFocused();
	await press("Space");
	await press("Tab");
	const onLine = dialog.getByRole("group", { name: /src\/farewell\.ts:9/ });
	await expect(onLine.getByRole("checkbox")).toBeFocused();
	await expect(onLine).toContainText("Say it twice.");
	await press("Space");
	await start.press("Enter");

	await expect(dialog).toBeHidden({ timeout: 15_000 });
	await expect(fix).toBeHidden();
	await pane.getByRole("tab", { name: "Inbox (2)" }).press("Enter");
	const answer = pane.getByRole("button", { name: /^Goodbye/ });
	await answer.press("Enter");
	await pane.getByRole("tab", { name: "Transcript" }).press("Enter");
	const run = pane.getByRole("group", { name: "Run" }).first();
	await expect(run).toContainText("FINISHED at summary", { timeout: 20_000 });
	for (const stage of ["rework", "review", "judge", "push", "summary"])
		await expect(
			run.getByRole("button", { name: stage, exact: true }),
		).toBeVisible();
	const pushed = ["-C", farm.at("remote"), "log", "--all", "--format=%s"];
	expect(execFileSync("git", pushed).toString()).toContain("greeted");
	const calls = () => readFileSync(farm.at("calls.jsonl"), "utf8");
	expect(calls()).toContain("Greet it too.");

	await fix.press("Enter");
	await expect(onLine).toContainText("addressed");
	await expect(parked).toBeHidden();
	await press("Escape");
	await expect(dialog).toBeHidden();
	await expect(fix).toBeFocused();

	await pane.getByRole("tab", { name: /^Inbox/ }).press("Enter");
	const reply = pane.getByRole("textbox", { name: "Reply" });
	await expect(reply).toHaveValue("It says it twice.");
	await reply.press("ControlOrMeta+a");
	await page.keyboard.type("Twice now.");
	await press("Enter");
	await page.keyboard.type("Thanks!");
	await press("Tab");
	await expect(pane.getByRole("button", { name: "Post" })).toBeFocused();
	await press("Enter");
	await expect(reply).toBeHidden();
	const { input } = JSON.parse(calls().trim().split("\n").at(-1) ?? "");
	expect(input).toBe("Twice now.\nThanks!");
});
