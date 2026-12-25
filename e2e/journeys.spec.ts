import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type Farm, ghCalls, issue, startFarm, trackerUrl } from "./farm";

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

test("the dev starts work on a ready work item and finds its draft pull request", async ({
	page,
}) => {
	const pullRequest = `${trackerUrl}/pull/9`;
	const ready = { ...issue, labels: { nodes: [{ name: "ready-for-agent" }] } };
	const drafted = {
		...issue,
		labels: { nodes: [] },
		closedByPullRequestsReferences: {
			nodes: [
				{ isDraft: true, state: "OPEN", url: pullRequest, headRefOid: "" },
			],
		},
	};
	const unready =
		"issue edit 7 --repo acme/widgets --remove-label ready-for-agent";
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
