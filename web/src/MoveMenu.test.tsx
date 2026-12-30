import {
	act,
	fireEvent,
	render,
	screen,
	waitFor,
	within,
} from "@testing-library/react";
import { beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import { item, widgets } from "./fixtures";
import { useFarm, type WorkItem } from "./store";

const answer = vi.fn(() => Response.json({}));
const fetchMock = vi.fn(async (url: string, _init?: RequestInit) =>
	url.endsWith("/related") ? Response.json([]) : answer(),
);
const moves = () =>
	fetchMock.mock.calls
		.filter(([url]) => url === "/api/projects/1/work-items/7/move")
		.map(([, init]) => JSON.parse(String(init?.body)).action);

function brings(workItem: WorkItem) {
	useFarm.setState((s) => ({
		farm: {
			...s.farm,
			polls: {
				"1": {
					status: "ok",
					workItems: [workItem],
					plots: [null],
					runs: {},
					worktrees: {},
					removalBlockers: [],
					reading: false,
				},
			},
		},
	}));
}

function show(workItem: WorkItem, path: string) {
	history.replaceState(null, "", path);
	useFarm.setState({
		live: true,
		path,
		farm: {
			projects: [widgets],
			polls: {},
			farmhands: { limit: 12, busy: [] },
		},
		inbox: [],
		trackerWrites: true,
	});
	brings(workItem);
	render(<App reconnect={() => {}} />);
}

const showInPane = (changes: Partial<WorkItem>) =>
	show(item({ owner: "mine", ...changes }), "/projects/1/work-items/7");
function showInBag(changes: Partial<WorkItem>) {
	show(item(changes), "/projects/1");
	fireEvent.click(screen.getAllByRole("button", { name: "Seed bag · 1" })[0]);
	return screen.getByRole("dialog", { name: /^Seed bag/ });
}

const trigger = () => screen.queryByRole("button", { name: "Move to… #7" });
async function openMenu() {
	const button = trigger() as HTMLElement;
	act(() => button.focus());
	fireEvent.keyDown(button, { key: "ArrowDown" });
	return within(await screen.findByRole("menu"));
}
async function choose(name: string) {
	const menu = await openMenu();
	fireEvent.click(menu.getByRole("menuitem", { name }));
}

beforeEach(() => {
	vi.stubGlobal("fetch", fetchMock);
	fetchMock.mockClear();
	answer.mockImplementation(() => Response.json({}));
});

test.each([
	[{ state: "new" }, ["Ready-for-agent", "Ready-for-human"]],
	[
		{ state: "needs-info", assignees: ["me"] },
		["Ready-for-agent", "Ready-for-human"],
	],
	[
		{ state: "needs-info", inProgress: true },
		["Ready-for-agent", "Ready-for-human", "Send back to the bag"],
	],
	[{ state: "ready-for-agent" }, ["Ready-for-human", "New"]],
	[{ state: "ready-for-human" }, ["Ready-for-agent", "New"]],
	[{ state: "working", assignees: ["me"] }, ["Send back to the bag"]],
	[{ state: "drafted" }, ["Publish"]],
	[{ state: "ready-for-merge" }, ["Un-publish"]],
] as [Partial<WorkItem>, string[]][])(
	"the menu of %o offers %o",
	async (changes, offered) => {
		showInPane(changes);
		const items = (await openMenu()).getAllByRole("menuitem");
		expect(items.map((i) => i.textContent)).toEqual(offered);
	},
);

test.each([
	{ owner: "other" },
	{ agentActive: true },
	{ pending: true },
	{ state: "done" },
] as Partial<WorkItem>[])("a work item with %o has no menu", (changes) => {
	showInPane({ state: "drafted", ...changes });
	expect(trigger()).toBeNull();
});

test("a double click opens the menu and leaves it open, and a later click closes it", async () => {
	showInPane({ state: "drafted" });
	const button = trigger() as HTMLElement;
	fireEvent.mouseDown(button, { detail: 1 });
	const menu = await screen.findByRole("menu");
	fireEvent.mouseDown(button, { detail: 2 });
	// A press takes effect in the next frame.
	await act(() => new Promise(requestAnimationFrame));
	expect(button).toHaveAttribute("aria-expanded", "true");
	fireEvent.mouseDown(button, { detail: 1 });
	await waitFor(() => expect(menu).not.toBeInTheDocument());
});

test("a seed gets its tag by keyboard with no confirm, and the bag keeps the focus", async () => {
	const bag = showInBag({ state: "needs-info" });
	const menu = await openMenu();
	const tag = menu.getByRole("menuitem", { name: "Ready-for-agent" });
	await waitFor(() => expect(tag).toHaveFocus());
	fireEvent.keyDown(tag, { key: "Enter" });

	await waitFor(() => expect(moves()).toEqual(["ready-for-agent"]));
	await waitFor(() => expect(trigger()).toHaveFocus());
	act(() => brings(item({ state: "ready-for-agent", pending: true })));
	expect(bag).toHaveFocus();
	const group = screen.getByRole("region", { name: "Ready-for-agent" });
	expect(group).toHaveTextContent("Writing to tracker…");
	expect(within(group).queryByRole("button", { name: /#7/ })).toBeNull();
});

test.each([
	[
		{ state: "drafted" },
		"Publish",
		"Publish #7?",
		/is published, except those that belong to another project of this factory\. Reviewers are notified, and that cannot be taken back/,
		"publish",
	],
	[
		{ state: "ready-for-merge" },
		"Un-publish",
		"Un-publish #7?",
		/back to a draft, except those that belong to another project of this factory/,
		"unpublish",
	],
	[
		{ state: "working", assignees: ["me"] },
		"Send back to the bag",
		"Send #7 back to the bag?",
		/^(?!.*other assignees).*You are unassigned/,
		"send-back",
	],
	[
		{ state: "working", assignees: ["me", "ann"] },
		"Send back to the bag",
		"Send #7 back to the bag?",
		/other assignees keep it/,
		"send-back",
	],
] as [Partial<WorkItem>, string, string, RegExp, string][])(
	"%o asks for a confirm before %s",
	async (changes, name, title, says, action) => {
		showInPane(changes);
		await choose(name);
		const ask = await screen.findByRole("dialog", { name: title });
		expect(ask).toHaveTextContent(says);
		fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
		expect(screen.queryByRole("dialog", { name: title })).toBeNull();
		await waitFor(() => expect(trigger()).toHaveFocus());
		expect(moves()).toEqual([]);

		await choose(name);
		const again = await screen.findByRole("dialog", { name: title });
		fireEvent.click(within(again).getByRole("button", { name }));
		await waitFor(() => expect(moves()).toEqual([action]));
		expect(screen.queryByRole("dialog", { name: title })).toBeNull();
	},
);

test("an Azure DevOps item that is sent back is said to keep its assignee", async () => {
	showInPane({ state: "working", assignees: ["me"] });
	const projects = [{ ...widgets, tracker: "azure_devops" as const }];
	act(() => useFarm.setState((s) => ({ farm: { ...s.farm, projects } })));
	await choose("Send back to the bag");
	const ask = await screen.findByRole("dialog", { name: /^Send #7/ });
	expect(ask).toHaveTextContent(/first state/);
	expect(ask).toHaveTextContent(/assignee stays/);
});

test("a failed move shows its error in the pane, also after the item went and came back", async () => {
	answer.mockImplementation(() =>
		Response.json({ error: "gh: HTTP 502" }, { status: 502 }),
	);
	const working = item({ state: "working", owner: "mine", assignees: ["me"] });
	showInPane(working);
	await choose("Send back to the bag");
	const ask = await screen.findByRole("dialog", { name: /^Send #7/ });
	fireEvent.click(within(ask).getByRole("button", { name: /^Send back/ }));
	act(() => brings({ ...working, state: "new", pending: true }));
	expect(screen.getByText("new · writing to tracker…")).toBeVisible();
	act(() => brings(working));
	expect(await screen.findByRole("alert")).toHaveTextContent("gh: HTTP 502");
	expect(trigger()).toBeVisible();
});

test("a move that fails after the pane is closed shows its error on the farm", async () => {
	showInPane({ state: "drafted" });
	await choose("Publish");
	const ask = await screen.findByRole("dialog", { name: "Publish #7?" });
	let fail = (_: Response) => {};
	fetchMock.mockReturnValueOnce(
		new Promise((resolve) => {
			fail = resolve;
		}),
	);
	fireEvent.click(within(ask).getByRole("button", { name: "Publish" }));
	fireEvent.click(await screen.findByRole("button", { name: "Close" }));
	await waitFor(() => expect(trigger()).toBeNull());
	fail(Response.json({ error: "gh: HTTP 502" }, { status: 502 }));
	const says = "Move failed. #7: gh: HTTP 502";
	expect(await screen.findByRole("alert")).toHaveTextContent(says);
});

test("a confirm that no longer applies stays closed when its move applies again", async () => {
	const drafted: Partial<WorkItem> = { state: "drafted", owner: "mine" };
	showInPane(drafted);
	await choose("Publish");
	await screen.findByRole("dialog", { name: "Publish #7?" });
	act(() => brings(item({ ...drafted, agentActive: true })));
	expect(screen.queryByRole("dialog", { name: "Publish #7?" })).toBeNull();
	act(() => brings(item(drafted)));
	expect(trigger()).toBeVisible();
	expect(screen.queryByRole("dialog", { name: "Publish #7?" })).toBeNull();
});

test.each(["menu", "dialog"])(
	"the pane keeps the focus when its item is taken away under the open %s",
	async (role) => {
		const working: Partial<WorkItem> = { state: "working", assignees: ["me"] };
		showInPane(working);
		if (role === "menu") await openMenu();
		else await choose("Send back to the bag");
		const name = role === "menu" ? "Move to… #7" : "Send #7 back to the bag?";
		const open = await screen.findByRole(role, { name });
		await waitFor(() =>
			expect(open).toContainElement(document.activeElement as HTMLElement),
		);
		act(() => brings(item({ ...working, owner: "other" })));
		await waitFor(() => expect(open).not.toBeInTheDocument());
		await act(() => new Promise(requestAnimationFrame));
		expect(
			screen.getByRole("dialog", { name: "Add a farewell" }),
		).toContainElement(document.activeElement as HTMLElement);
	},
);

test.each([
	["leaves the bag", { state: "done" }],
	["is taken away", { owner: "other" }],
] as [string, Partial<WorkItem>][])(
	"the bag gets the focus when its seed %s under the open confirm",
	async (_, changes) => {
		const seed: Partial<WorkItem> = { state: "needs-info", inProgress: true };
		const bag = showInBag(seed);
		await choose("Send back to the bag");
		const confirm = await screen.findByRole("dialog", { name: /^Send #7/ });
		await waitFor(() =>
			expect(confirm).toContainElement(document.activeElement as HTMLElement),
		);
		act(() => brings(item({ ...seed, ...changes })));
		expect(confirm).not.toBeInTheDocument();
		await act(async () => {});
		expect(bag).toHaveFocus();
	},
);

test("a failed move of a seed shows in the bag, and on the farm once the bag is closed", async () => {
	answer.mockImplementation(() =>
		Response.json({ error: "gh: HTTP 502" }, { status: 502 }),
	);
	const bag = showInBag({ state: "new" });
	await choose("Ready-for-human");
	const says = "Move failed. #7: gh: HTTP 502";
	expect(await within(bag).findByRole("alert")).toHaveTextContent(says);
	fireEvent.click(within(bag).getByRole("button", { name: "Close the bag" }));
	expect(screen.getByRole("alert")).toHaveTextContent(says);
});

test("while tracker writes are off the menu says so and moves nothing", async () => {
	showInPane({ state: "drafted" });
	act(() => useFarm.setState({ trackerWrites: false }));
	await openMenu();
	expect(screen.getByText(/^Tracker writes are off/)).toBeVisible();
	const publish = screen.getByRole("menuitem", { name: "Publish" });
	expect(publish).toHaveAttribute("aria-disabled", "true");
	fireEvent.click(publish);
	expect(screen.queryByRole("dialog", { name: "Publish #7?" })).toBeNull();
	expect(moves()).toEqual([]);
});
