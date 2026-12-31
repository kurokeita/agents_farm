import {
	act,
	cleanup,
	fireEvent,
	render,
	screen,
	waitFor,
	within,
} from "@testing-library/react";
import { beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import {
	gadgets,
	item,
	jsonPost,
	pausedNotice as paused,
	pollBrings,
	proposedReply,
	running,
	widgets,
} from "./fixtures";
import { type InboxEntry, useFarm } from "./store";

const triaging = (number: number, title: string) =>
	item({ number, title, state: "triaging", owner: "mine", agentActive: true });

const farewell: InboxEntry = {
	id: 1,
	kind: "question",
	project: 1,
	workItem: 7,
	run: 1,
	stage: "triage",
	agent: 1,
	createdAt: 1,
	title: "Question from triage · Farewell",
	body: "Say **Bye** or Goodbye?",
	options: [
		{ label: "Bye", description: "Short." },
		{ label: "Goodbye", description: "Formal." },
	],
	multiSelect: false,
};
const greeting: InboxEntry = {
	...farewell,
	id: 2,
	project: 2,
	workItem: 9,
	title: "Question from triage · Greeting",
	body: "Which greetings?",
	options: [
		{ label: "Hi", description: "" },
		{ label: "Hello", description: "" },
	],
	multiSelect: true,
};

const loggedOut: InboxEntry = {
	...paused,
	id: 6,
	project: 2,
	workItem: null,
	run: null,
	stage: null,
	agent: null,
	title: "Tracker login failed",
	body: "Log in again.",
	reason: "auth failed",
	actions: [],
};

const fetchMock = vi.fn(async (url: string, _init?: RequestInit) =>
	Response.json(url.endsWith("/related") ? [] : {}),
);

beforeEach(() => {
	localStorage.clear();
	vi.stubGlobal("fetch", fetchMock);
});

function show(inbox: InboxEntry[], path = "/projects/1") {
	const polled = (number: number, title: string) => ({
		status: "ok" as const,
		workItems: [triaging(number, title)],
		plots: [number],
		runs: {},
		worktrees: { [number]: { tearingDown: false, waiting: false } },
		removalBlockers: [],
		reading: false,
	});
	history.replaceState(null, "", path);
	useFarm.setState({
		live: true,
		path,
		paneTab: "overview",
		inbox,
		tabTitlePrefix: "Agents Farm",
		drafts: {},
		farm: {
			projects: [widgets, gadgets],
			polls: {
				"1": polled(7, "Add a farewell"),
				"2": polled(9, "Add a greeting"),
			},
			farmhands: { limit: 12, busy: [] },
		},
	});
	render(<App reconnect={() => {}} />);
}

const focused = () => document.activeElement as HTMLElement;

const sentToInbox = () =>
	fetchMock.mock.calls
		.filter(([url]) => url.startsWith("/api/inbox/"))
		.map(([url, init]) => [url, JSON.parse(String(init?.body))]);
const answered = () =>
	sentToInbox().map(([url, { answers }]) => [url, answers]);

function openInbox(count: number) {
	const button = screen.getByRole("button", { name: `Inbox (${count})` });
	button.focus();
	fireEvent.click(button);
	return screen.getByRole("dialog", { name: "Inbox" });
}

test("the tab title counts the open entries and names the project on screen", () => {
	show([farewell, greeting]);
	expect(document.title).toBe("(2) Agents Farm ● Widgets");
	act(() => useFarm.setState({ inbox: [] }));
	expect(document.title).toBe("Agents Farm ● Widgets");
	expect(openInbox(0)).toHaveTextContent("Nothing waits on you.");
	act(() => useFarm.setState({ path: "/projects/2" }));
	expect(document.title).toBe("Agents Farm ● Gadgets");
	act(() =>
		useFarm.setState(({ farm }) => ({ farm: { ...farm, projects: [] } })),
	);
	expect(document.title).toBe("Agents Farm");
});

test("the tab title starts with the factory's prefix, after the count", () => {
	show([farewell]);
	act(() => useFarm.setState({ tabTitlePrefix: "My Farm" }));
	expect(document.title).toBe("(1) My Farm ● Widgets");
	act(() =>
		useFarm.setState(({ farm }) => ({
			inbox: [],
			farm: { ...farm, projects: [] },
		})),
	);
	expect(document.title).toBe("My Farm");
});

test("the panel lists the questions of every project in the order they came", () => {
	show([farewell, greeting]);

	const entries = within(openInbox(2)).getAllByRole("listitem");

	expect(entries).toHaveLength(2);
	expect(entries[0]).toHaveTextContent("Widgets");
	expect(entries[0]).toHaveTextContent("Question from triage · Farewell");
	expect(entries[0]).toHaveTextContent("Short.");
	expect(
		within(entries[0]).getByText("Bye", { selector: "strong" }),
	).toBeVisible();
	expect(entries[1]).toHaveTextContent("Gadgets");
	expect(entries[1]).toHaveTextContent("#9 Add a greeting");
});

test("Open jumps to the work item, also on another farm, and closing it returns", async () => {
	show([farewell, greeting]);
	const panel = openInbox(2);

	fireEvent.click(
		within(panel).getByRole("button", { name: "Open #9 Add a greeting" }),
	);

	expect(location.pathname).toBe("/projects/2/work-items/9");
	const pane = screen.getByRole("dialog", { name: "Add a greeting" });
	expect(screen.queryByRole("dialog", { name: "Inbox" })).toBeNull();
	fireEvent.click(within(pane).getByRole("button", { name: "Close" }));
	const back = await screen.findByRole("dialog", { name: "Inbox" });
	const opened = within(back).getByRole("button", { name: /^Open #9/ });
	await waitFor(() => expect(opened).toHaveFocus());
});

test("one click on an option answers a question with one choice", async () => {
	show([farewell]);
	const goodbye = within(openInbox(1)).getByRole("button", {
		name: /^Goodbye/,
	});
	fireEvent.click(goodbye);
	fireEvent.click(goodbye);
	await act(async () => {});
	expect(answered()).toEqual([["/api/inbox/1/answer", ["Goodbye"]]]);
});

test.each<[string, InboxEntry, string]>([
	["an option", farewell, "ByeShort."],
	["Answer", farewell, "Answer"],
	["Dismiss", { ...paused, actions: ["dismiss"] }, "Dismiss"],
	["Retry stage", paused, "Retry stage"],
])(
	"a double click on %s leaves the entry that moves up alone",
	async (_, entry, name) => {
		const next = { ...entry, id: 20, run: 20 };
		const sent = () => [...sentToInbox(), ...posted()].length;
		show([entry, next]);
		if (name === "Answer") {
			const draft = { chosen: [], text: "Hey" };
			useFarm.setState({ drafts: { [entry.id]: draft, 20: draft } });
		}
		const panel = within(openInbox(2));
		fireEvent.click(panel.getAllByRole("button", { name })[0], { detail: 1 });
		await act(async () => useFarm.setState({ inbox: [next] }));
		const moved = panel.getByRole("button", { name });
		fireEvent.click(moved, { detail: 2 });
		await act(async () => {});
		expect(sent()).toBe(1);

		// What a browser sends for Enter.
		fireEvent.click(moved, { detail: 0 });
		await act(async () => {});
		expect(sent()).toBe(2);
	},
);

test("a multi-select question sends every chosen option and the free text", async () => {
	show([greeting]);
	const panel = within(openInbox(1));
	const send = panel.getByRole("button", { name: "Answer" });
	expect(send).toHaveAttribute("aria-disabled", "true");
	const hi = panel.getByRole("button", { name: "Hi" });
	fireEvent.click(panel.getByRole("button", { name: "Hello" }));
	fireEvent.click(hi);
	expect(hi).toHaveAttribute("aria-pressed", "true");
	fireEvent.change(panel.getByRole("textbox"), { target: { value: "Hey" } });
	fireEvent.click(send);
	await act(async () => {});
	expect(answered()).toEqual([["/api/inbox/2/answer", ["Hi", "Hello", "Hey"]]]);
});

test("a draft outlives its panel, and typed text locks the options it would lose to", async () => {
	show([farewell]);
	const panel = within(openInbox(1));
	fireEvent.change(panel.getByRole("textbox"), { target: { value: "Ciao" } });
	const bye = panel.getByRole("button", { name: /^Bye/ });
	expect(bye).toHaveAttribute("aria-disabled", "true");
	fireEvent.click(bye);

	fireEvent.click(panel.getByRole("button", { name: /^Open #7/ }));
	const pane = within(screen.getByRole("dialog", { name: "Add a farewell" }));
	fireEvent.click(pane.getByRole("tab", { name: "Inbox (1)" }));
	expect(pane.getByRole("textbox")).toHaveValue("Ciao");
	fireEvent.click(pane.getByRole("tab", { name: "Transcript" }));
	fireEvent.click(pane.getByRole("tab", { name: "Inbox (1)" }));
	expect(pane.getByRole("textbox")).toHaveValue("Ciao");
	expect(answered()).toEqual([]);
});

test("a refused answer shows why and keeps what was typed", async () => {
	fetchMock.mockResolvedValueOnce(
		Response.json({ error: "The agent no longer waits" }, { status: 409 }),
	);
	show([farewell]);
	const panel = within(openInbox(1));
	const text = panel.getByRole("textbox");
	fireEvent.change(text, { target: { value: "Ciao" } });
	fireEvent.submit(text);
	expect(await panel.findByRole("alert")).toHaveTextContent("no longer waits");
	expect(answered()).toEqual([["/api/inbox/1/answer", ["Ciao"]]]);
	expect(text).toHaveValue("Ciao");
});

test("the keyboard stays in the panel after an answer, and Escape gives focus back", async () => {
	show([farewell, greeting]);
	const panel = openInbox(2);
	await waitFor(() =>
		expect(panel).toContainElement(document.activeElement as HTMLElement),
	);
	const bye = within(panel).getByRole("button", { name: /^Bye/ });
	bye.focus();
	fireEvent.click(bye);
	await act(async () => {});

	act(() => useFarm.setState({ inbox: [greeting] }));

	await waitFor(() =>
		expect(panel).toContainElement(document.activeElement as HTMLElement),
	);
	fireEvent.keyDown(document.activeElement as HTMLElement, { key: "Escape" });
	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	await waitFor(() =>
		expect(screen.getByRole("button", { name: "Inbox (1)" })).toHaveFocus(),
	);
});

test("a pinned inbox stays beside a farm that still works, also after a reload", async () => {
	show([farewell]);
	const pin = { name: "Pin" };
	const seedBag = { name: /^Seed bag/ };
	fireEvent.click(within(openInbox(1)).getByRole("button", pin));

	const pinned = screen.getByRole("complementary", { name: "Inbox" });
	expect(within(pinned).queryByRole("button", pin)).toBeNull();
	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	fireEvent.keyDown(pinned, { key: "Escape" });
	fireEvent.click(screen.getAllByRole("button", seedBag)[0]);
	expect(await screen.findByRole("dialog", seedBag)).toBeVisible();
	expect(pinned).toBeVisible();

	cleanup();
	show([farewell], "/projects/1/work-items/7");
	const pane = within(screen.getByRole("dialog", { name: "Add a farewell" }));
	await waitFor(() =>
		expect(pane.getByRole("link", { name: "#7" })).toHaveFocus(),
	);
	fireEvent.click(pane.getByRole("button", { name: "Close" }));

	fireEvent.click(await screen.findByRole("button", { name: "Unpin" }));
	const panel = within(await screen.findByRole("dialog", { name: "Inbox" }));
	expect(screen.queryByRole("button", seedBag)).toBeNull();
	fireEvent.click(panel.getByRole("button", pin));
	const close = { name: "Close the inbox" };
	fireEvent.click(await screen.findByRole("button", close));
	expect(screen.queryByRole("complementary")).toBeNull();

	cleanup();
	show([farewell]);
	expect(screen.getByRole("complementary", { name: "Inbox" })).toBeVisible();
});

test("the toolbar closes and opens a pinned inbox, which stays pinned", () => {
	localStorage.setItem("inboxPinned", "true");
	show([farewell]);
	const toolbar = screen.getByRole("button", { name: "Inbox (1)" });
	const closed = () => {
		expect(screen.queryByRole("complementary")).toBeNull();
		expect(screen.queryByRole("dialog")).toBeNull();
		expect(toolbar).toHaveAttribute("aria-expanded", "false");
	};
	const pinned = () => {
		expect(screen.getByRole("button", { name: "Unpin" })).toBeVisible();
		expect(toolbar).toHaveAttribute("aria-expanded", "true");
	};
	pinned();
	fireEvent.click(toolbar);
	closed();
	fireEvent.click(toolbar);
	pinned();
	fireEvent.click(screen.getByRole("button", { name: "Close the inbox" }));
	closed();
	fireEvent.click(toolbar);
	pinned();
});

function stubWindow() {
	const query = Object.assign(new EventTarget(), { matches: false });
	vi.stubGlobal("matchMedia", () => query);
	return (width: "narrow" | "wide") =>
		act(() => {
			query.matches = width === "narrow";
			query.dispatchEvent(new Event("change"));
		});
}

test.each([
	["the toolbar", "/projects/1", { name: "Inbox (1)" }],
	["the open pane", "/projects/1/work-items/7", { name: "Add a farewell" }],
])(
	"a pinned inbox that a narrow window takes away gives its focus to %s",
	async (_, path, target) => {
		localStorage.setItem("inboxPinned", "true");
		const resize = stubWindow();
		show([farewell], path);
		if (path !== "/projects/1")
			await waitFor(() =>
				expect(screen.getByRole("dialog", target)).toContainElement(focused()),
			);
		act(() => screen.getByRole("button", { name: "Unpin" }).focus());
		resize("narrow");
		expect(screen.queryByRole("complementary")).toBeNull();
		const role = path === "/projects/1" ? "button" : "dialog";
		expect(screen.getByRole(role, target)).toContainElement(focused());
	},
);

test("the focus stays where it is in an inbox that moves beside the farm", async () => {
	localStorage.setItem("inboxPinned", "true");
	const resize = stubWindow();
	resize("narrow");
	show([farewell]);
	const answer = within(openInbox(1)).getByRole("textbox");
	await waitFor(() => expect(focused()).not.toBe(document.body));
	act(() => answer.focus());
	resize("wide");
	await act(async () => {});
	const beside = screen.getByRole("complementary", { name: "Inbox" });
	expect(within(beside).getByRole("textbox")).toHaveFocus();
	expect(screen.queryByRole("dialog")).toBeNull();
});

test("the keyboard still reaches a pinned inbox after its work item closes", async () => {
	show([farewell]);
	fireEvent.click(within(openInbox(1)).getByRole("button", { name: "Pin" }));
	const open = await screen.findByRole("button", { name: /^Open #7/ });
	open.focus();
	fireEvent.click(open);
	const pane = await screen.findByRole("dialog", { name: "Add a farewell" });
	await waitFor(() =>
		expect(pane).toContainElement(document.activeElement as HTMLElement),
	);
	fireEvent.click(within(pane).getByRole("button", { name: "Close" }));
	await waitFor(() => expect(open).toHaveFocus());
	expect(screen.getByRole("button", { name: "Unpin" }).tabIndex).toBe(0);
});

test("the toolbar gets the focus when a pane opened from a pinned inbox closes in a narrow window", async () => {
	localStorage.setItem("inboxPinned", "true");
	const resize = stubWindow();
	show([farewell]);
	const open = screen.getByRole("button", { name: /^Open #7/ });
	act(() => open.focus());
	fireEvent.click(open);
	const pane = await screen.findByRole("dialog", { name: "Add a farewell" });
	await waitFor(() => expect(pane).toContainElement(focused()));
	resize("narrow");
	fireEvent.keyDown(focused(), { key: "Escape" });
	await waitFor(() => expect(pane).not.toBeInTheDocument());
	await act(async () => {});
	expect(screen.getByRole("button", { name: "Inbox (1)" })).toHaveFocus();
});

test("a pinned inbox that was closed stays closed through a narrow window, unless it was opened there", () => {
	localStorage.setItem("inboxPinned", "true");
	const resize = stubWindow();
	show([farewell]);
	const toolbar = screen.getByRole("button", { name: "Inbox (1)" });
	fireEvent.click(toolbar);
	resize("narrow");
	resize("wide");
	expect(screen.queryByRole("complementary")).toBeNull();

	resize("narrow");
	fireEvent.click(toolbar);
	expect(screen.getByRole("dialog", { name: "Inbox" })).toBeVisible();
	resize("wide");
	expect(screen.getByRole("complementary", { name: "Inbox" })).toBeVisible();
	expect(screen.queryByRole("dialog")).toBeNull();
});

test("a pinned inbox waits for the first snapshot before it says that it is empty", () => {
	show([]);
	fireEvent.click(within(openInbox(0)).getByRole("button", { name: "Pin" }));
	cleanup();
	useFarm.setState({ live: false });
	render(<App reconnect={() => {}} />);
	expect(screen.queryByText("Nothing waits on you.")).toBeNull();
	expect(screen.getByRole("button", { name: "Inbox (0)" })).toBeDisabled();
	act(() => useFarm.setState({ live: true }));
	expect(screen.getByText("Nothing waits on you.")).toBeVisible();
});

test("the inbox pins for the visit when the browser blocks site data", () => {
	vi.spyOn(window, "localStorage", "get").mockImplementation(() => {
		throw new DOMException("denied", "SecurityError");
	});
	show([farewell]);
	fireEvent.click(within(openInbox(1)).getByRole("button", { name: "Pin" }));
	fireEvent.click(screen.getByRole("button", { name: "Unpin" }));
	expect(screen.queryByRole("complementary")).toBeNull();
});

test("a pinned inbox stays in reach of a screen reader beside an open work item", async () => {
	show([farewell]);
	fireEvent.click(within(openInbox(1)).getByRole("button", { name: "Pin" }));
	fireEvent.click(screen.getByRole("button", { name: /^Open #7/ }));
	await screen.findByRole("dialog", { name: "Add a farewell" });
	expect(screen.getByRole("complementary", { name: "Inbox" })).toBeVisible();
});

test("a pinned inbox takes the focus when the entry that opened the work item is gone", async () => {
	localStorage.setItem("inboxPinned", "true");
	show([farewell, greeting]);
	const inbox = screen.getByRole("complementary", { name: "Inbox" });
	const openFrom = async (name: RegExp, title: string) => {
		const open = screen.getByRole("button", { name, hidden: true });
		open.focus();
		fireEvent.click(open);
		const pane = await screen.findByRole("dialog", { name: title });
		await waitFor(() =>
			expect(pane).toContainElement(document.activeElement as HTMLElement),
		);
		return pane;
	};
	await openFrom(/^Open #7/, "Add a farewell");
	const pane = await openFrom(/^Open #9/, "Add a greeting");
	act(() => useFarm.setState({ inbox: [] }));
	fireEvent.click(within(pane).getByRole("button", { name: "Close" }));
	await act(async () => {});
	expect(inbox).toHaveFocus();
});

test("a seed bag returns after a pinned inbox closes, but not after Open", async () => {
	show([greeting]);
	const seed = item({ number: 8, title: "A seed" });
	act(() =>
		useFarm.setState(({ farm }) => {
			const poll = { ...farm.polls[1], workItems: [seed] };
			return { farm: { ...farm, polls: { ...farm.polls, 1: poll } } };
		}),
	);
	const seedBag = { name: /^Seed bag/ };
	const button = (name: string | RegExp) =>
		screen.getByRole("button", { name, hidden: true });
	const openSeed = async () => {
		fireEvent.click(screen.getAllByRole("button", seedBag)[0]);
		const bag = await screen.findByRole("dialog", seedBag);
		fireEvent.click(within(bag).getByRole("button", { name: /A seed/ }));
		return screen.findByRole("dialog", { name: "A seed" });
	};
	const closePane = (pane: HTMLElement) =>
		fireEvent.click(within(pane).getByRole("button", { name: "Close" }));
	fireEvent.click(within(openInbox(1)).getByRole("button", { name: "Pin" }));

	const pane = await openSeed();
	fireEvent.click(button("Close the inbox"));
	closePane(pane);
	const bag = await screen.findByRole("dialog", seedBag);
	fireEvent.click(within(bag).getByRole("button", { name: /^Close/ }));

	fireEvent.click(button("Inbox (1)"));
	await openSeed();
	fireEvent.click(button(/^Open #9/));
	closePane(await screen.findByRole("dialog", { name: "Add a greeting" }));
	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

test("the Inbox tab shows only its own work item's entries, with the same controls", async () => {
	const second = { ...farewell, id: 3, title: "Tone" };
	const elsewhere = { ...farewell, id: 4, project: 2, title: "Elsewhere" };
	show([farewell, greeting, second, elsewhere], "/projects/1/work-items/7");
	const pane = within(screen.getByRole("dialog", { name: "Add a farewell" }));
	const overview = pane.getByRole("tab", { name: "Overview" });
	overview.focus();
	for (const key of ["ArrowRight", "ArrowRight", "Enter"]) {
		fireEvent.keyDown(document.activeElement as HTMLElement, { key });
	}
	const tab = pane.getByRole("tab", { name: "Inbox (2)" });
	await waitFor(() => expect(tab).toHaveFocus());
	fireEvent.click(tab);

	const entries = pane.getAllByRole("listitem");
	expect(entries).toHaveLength(2);
	expect(entries[0]).toHaveTextContent("Farewell");
	expect(entries[1]).toHaveTextContent("Tone");
	expect(pane.queryByRole("button", { name: /^Open/ })).toBeNull();
	fireEvent.click(within(entries[1]).getByRole("button", { name: /^Bye/ }));
	await act(async () => {});
	expect(answered()).toEqual([["/api/inbox/3/answer", ["Bye"]]]);
});

const posted = () =>
	fetchMock.mock.calls
		.filter(([url]) => url.startsWith("/api/runs/"))
		.map(([url, init]) => [url, JSON.parse(String(init?.body))]);

test("a Notice shows why the run paused, and its buttons act on the run", async () => {
	show([paused]);
	const panel = within(openInbox(1));
	expect(panel.getByText("Run paused: triage failed")).toBeVisible();
	expect(panel.getByText("logs", { selector: "strong" })).toBeVisible();
	expect(panel.getByRole("button", { name: /^Open #7/ })).toBeVisible();
	expect(panel.queryByRole("textbox")).toBeNull();

	const retry = panel.getByRole("button", { name: "Retry stage" });
	fireEvent.click(retry);
	fireEvent.click(retry);
	await act(async () => {});
	fireEvent.click(panel.getByRole("button", { name: "Stop" }));
	await act(async () => {});

	expect(posted()).toEqual([
		["/api/runs/3/retry", {}],
		["/api/runs/3/stop", {}],
	]);
});

test("a Notice has no Retry stage while its run waits for a farmhand", () => {
	show([paused]);
	const panel = within(openInbox(1));
	pollBrings({ runs: { "7": [{ ...running, state: "waiting" }] } });
	expect(panel.queryByRole("button", { name: "Retry stage" })).toBeNull();
	expect(panel.getByRole("button", { name: "Stop" })).toBeVisible();
});

test("a Notice before a stage that never began offers Continue, but not while its run waits", async () => {
	show([
		{
			...paused,
			reason: "interrupted by a restart",
			actions: ["continue", "stop"],
		},
	]);
	const panel = within(openInbox(1));
	expect(panel.queryByRole("button", { name: "Retry stage" })).toBeNull();
	fireEvent.click(panel.getByRole("button", { name: "Continue" }));
	await act(async () => {});
	expect(posted()).toEqual([["/api/runs/3/continue", {}]]);

	pollBrings({ runs: { "7": [{ ...running, state: "waiting" }] } });
	expect(panel.queryByRole("button", { name: "Continue" })).toBeNull();
	expect(panel.getByRole("button", { name: "Stop" })).toBeVisible();
});

test("a refused Notice button shows why", async () => {
	fetchMock.mockResolvedValueOnce(
		Response.json({ error: "gh: HTTP 502" }, { status: 502 }),
	);
	show([paused]);
	const panel = within(openInbox(1));
	fireEvent.click(panel.getByRole("button", { name: "Stop" }));
	expect(await panel.findByRole("alert")).toHaveTextContent("gh: HTTP 502");
});

test("a finished run's Notice has only Dismiss, which shows why it was refused", async () => {
	fetchMock.mockResolvedValueOnce(
		Response.json({ error: "The entry is closed" }, { status: 409 }),
	);
	show([
		{
			...paused,
			stage: "summary",
			title: "Run finished",
			reason: "run finished",
			actions: ["dismiss"],
		},
	]);
	const entry = within(within(openInbox(1)).getByRole("listitem"));
	expect(entry.queryByRole("button", { name: "Stop" })).toBeNull();
	fireEvent.click(entry.getByRole("button", { name: "Dismiss" }));
	expect(await entry.findByRole("alert")).toHaveTextContent(
		"The entry is closed",
	);
	expect(fetchMock).toHaveBeenCalledWith("/api/inbox/5/dismiss", jsonPost);
});

test("the Notice of a run stopped outside says what changed and has only Dismiss", () => {
	show([
		{
			...paused,
			title: "Run stopped",
			body: "It is assigned to octocat now.",
			reason: "stopped outside",
			actions: ["dismiss"],
		},
	]);
	const entry = within(within(openInbox(1)).getByRole("listitem"));
	expect(entry.getByText("Run stopped")).toBeVisible();
	expect(entry.getByText("It is assigned to octocat now.")).toBeVisible();
	expect(entry.getByRole("button", { name: "Dismiss" })).toBeVisible();
	for (const name of ["Stop", "Retry stage", "Resume"])
		expect(entry.queryByRole("button", { name })).toBeNull();
});

test("the toolbar gets the focus when a narrow window takes a pinned inbox away under its confirm", async () => {
	localStorage.setItem("inboxPinned", "true");
	const resize = stubWindow();
	const unsaved = { uncommitted: [], lost: [], commits: [] };
	fetchMock.mockResolvedValueOnce(Response.json(unsaved));
	show([{ ...paused, reason: "teardown due", actions: ["teardown"] }]);
	const seedBag = screen.getAllByRole("button", { name: /^Seed bag/ })[0];
	act(() => seedBag.focus());
	fireEvent.click(seedBag);
	const bag = await screen.findByRole("dialog", { name: /^Seed bag/ });
	await waitFor(() => expect(bag).toContainElement(focused()));
	fireEvent.keyDown(focused(), { key: "Escape" });
	await waitFor(() => expect(seedBag).toHaveFocus());
	const tearDown = screen.getByRole("button", { name: "Tear down" });
	act(() => tearDown.focus());
	fireEvent.click(tearDown);
	const confirm = await screen.findByRole("dialog", { name: /^Tear down/ });
	await waitFor(() => expect(confirm).toContainElement(focused()));
	resize("narrow");
	expect(confirm).not.toBeInTheDocument();
	await act(async () => {});
	expect(screen.getByRole("button", { name: "Inbox (1)" })).toHaveFocus();
});

test.each([
	["beside an open pane", "/projects/1/work-items/7", true],
	["beside the farm", "/projects/1", true],
	["over the farm", "/projects/1", false],
])(
	"the inbox %s gets the focus when its entry goes away under the confirm",
	async (_, path, pinned) => {
		if (pinned) localStorage.setItem("inboxPinned", "true");
		show(
			[{ ...paused, reason: "teardown due", actions: ["teardown"] }, farewell],
			path,
		);
		if (!pinned) openInbox(2);
		const role = pinned ? "complementary" : "dialog";
		const inbox = screen.getByRole(role, { name: "Inbox" });
		const pane = screen.queryByRole("dialog", { name: "Add a farewell" });
		if (pane) await waitFor(() => expect(pane).toContainElement(focused()));
		const tearDown = within(inbox).getByRole("button", { name: "Tear down" });
		const unsaved = { uncommitted: [], lost: [], commits: [] };
		fetchMock.mockResolvedValueOnce(Response.json(unsaved));
		act(() => tearDown.focus());
		fireEvent.click(tearDown);
		const confirm = await screen.findByRole("dialog", { name: /^Tear down/ });
		await waitFor(() => expect(confirm).toContainElement(focused()));

		act(() => useFarm.setState({ inbox: [farewell] }));
		expect(confirm).not.toBeInTheDocument();
		await act(async () => {});
		expect(inbox).toContainElement(focused());
	},
);

test("a teardown Notice asks the same confirm as the pane", async () => {
	fetchMock.mockResolvedValueOnce(
		Response.json({ uncommitted: ["?? notes.md"], lost: [], commits: [] }),
	);
	const due: InboxEntry = {
		...paused,
		run: null,
		stage: null,
		agent: null,
		title: "Worktree teardown due",
		reason: "teardown due",
		actions: ["teardown"],
	};
	show([due]);
	const entry = within(within(openInbox(1)).getByRole("listitem"));
	fireEvent.click(entry.getByRole("button", { name: "Tear down" }));
	const title = "Tear down the worktree of #7?";
	const confirm = within(screen.getByRole("dialog", { name: title }));
	expect(await confirm.findByText("?? notes.md")).toBeVisible();
	fireEvent.click(confirm.getByRole("button", { name: "Tear down" }));
	await act(async () => {});
	expect(fetchMock).toHaveBeenLastCalledWith(
		"/api/projects/1/work-items/7/teardown",
		jsonPost,
	);
});

test("a project-level Notice marks its project's tab and has no button and no Open link", () => {
	show([loggedOut], "/projects/2/work-items/9");
	const tabs = within(
		screen.getByRole("tablist", { name: "Projects", hidden: true }),
	);
	const mark = { name: "Tracker problem", hidden: true };
	const tab = (name: RegExp) =>
		within(tabs.getByRole("tab", { name, hidden: true }));
	expect(tab(/Gadgets/).getByRole("img", mark)).toBeInTheDocument();
	expect(tab(/Widgets/).queryByRole("img", mark)).toBeNull();
	const pane = within(screen.getByRole("dialog", { name: "Add a greeting" }));
	expect(pane.getByRole("tab", { name: "Inbox (0)" })).toBeVisible();
	fireEvent.click(pane.getByRole("button", { name: "Close" }));

	const entry = within(openInbox(1)).getByRole("listitem");
	expect(entry).toHaveTextContent("Gadgets");
	expect(entry).toHaveTextContent("Log in again.");
	expect(within(entry).queryByRole("button")).toBeNull();
});

test("an edited reply outlives a snapshot and its panel, and a double click posts it once", async () => {
	show([proposedReply]);
	let panel = within(openInbox(1));
	expect(panel.getByText(proposedReply.title)).toBeVisible();
	expect(panel.getByText("twice", { selector: "strong" })).toBeVisible();
	expect(
		panel.getByRole("link", { name: "Open it in the tracker" }),
	).toHaveAttribute("href", proposedReply.url);
	const reply = panel.getByRole("textbox", { name: "Reply" });
	expect(reply).toHaveValue(proposedReply.reply);
	expect(panel.queryByText(/may be in the thread/)).toBeNull();

	fireEvent.change(reply, { target: { value: "Twice.\n\nThanks!" } });
	act(() => useFarm.setState({ inbox: [{ ...proposedReply }] }));
	expect(reply).toHaveValue("Twice.\n\nThanks!");
	fireEvent.click(panel.getByRole("button", { name: "Close the inbox" }));
	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	panel = within(openInbox(1));
	expect(panel.getByRole("textbox")).toHaveValue("Twice.\n\nThanks!");

	const post = panel.getByRole("button", { name: "Post" });
	fireEvent.click(post);
	fireEvent.click(post);
	await act(async () => {});
	expect(sentToInbox()).toEqual([
		["/api/inbox/8/post", { reply: "Twice.\n\nThanks!" }],
	]);
});

test("a failed post shows why and keeps the edited text, and Skip sends no text", async () => {
	fetchMock.mockResolvedValueOnce(
		Response.json({ error: "gh: HTTP 502" }, { status: 502 }),
	);
	show([proposedReply]);
	const panel = within(openInbox(1));
	const reply = panel.getByRole("textbox", { name: "Reply" });
	fireEvent.change(reply, { target: { value: "" } });
	expect(reply).toHaveValue("");
	fireEvent.change(reply, { target: { value: "Mine." } });
	fireEvent.click(panel.getByRole("button", { name: "Post" }));
	expect(await panel.findByRole("alert")).toHaveTextContent("gh: HTTP 502");
	expect(reply).toHaveValue("Mine.");

	fireEvent.click(panel.getByRole("button", { name: "Skip" }));
	await act(async () => {});
	expect(sentToInbox()).toEqual([
		["/api/inbox/8/post", { reply: "Mine." }],
		["/api/inbox/8/skip", {}],
	]);
});

test("a reply whose post was cut off says that the thread may have it", () => {
	show([{ ...proposedReply, mayBePosted: true }]);
	const entry = within(openInbox(1)).getByRole("listitem");
	expect(entry).toHaveTextContent("may be in the thread already");
});

test("a reply waits on the dev in the tab title, on the plot and in the notifications", async () => {
	await showSwitchedOn();
	arrive(proposedReply);
	expect(document.title).toBe("(1) Agents Farm ● Widgets");
	expect(document.querySelector(".plot-sign.warn")).toHaveTextContent(
		"waiting on you",
	);
	expect(shown()).toEqual([
		["Proposed reply · Widgets", { body: "#7 Add a farewell", tag: "8" }],
	]);
});

class FakeNotification {
	static permission: NotificationPermission;
	static answer: NotificationPermission;
	static shown: FakeNotification[];
	static async requestPermission() {
		FakeNotification.permission = FakeNotification.answer;
		return FakeNotification.answer;
	}
	onclick?: () => void;
	constructor(
		public title: string,
		public options: NotificationOptions,
	) {
		FakeNotification.shown.push(this);
	}
}

function stubNotifications(answer: NotificationPermission = "granted") {
	Object.assign(FakeNotification, { permission: "default", answer, shown: [] });
	vi.stubGlobal("Notification", FakeNotification);
	vi.stubGlobal("navigator", { userActivation: { isActive: true } });
	return vi.spyOn(document, "hasFocus").mockReturnValue(false);
}

const notifySwitch = () =>
	screen.getByRole("checkbox", { name: "Desktop notifications" });

async function flipSwitch() {
	fireEvent.click(notifySwitch());
	await act(async () => {});
}

/** The click that opens the inbox makes the browser ask. */
async function showAsked(inbox: InboxEntry[]) {
	show(inbox);
	openInbox(inbox.length);
	await act(async () => {});
}

async function showSwitchedOn(...inbox: InboxEntry[]) {
	const hasFocus = stubNotifications();
	await showAsked(inbox);
	return hasFocus;
}

const arrive = (...inbox: InboxEntry[]) =>
	act(() => useFarm.setState({ inbox }));

const shown = () =>
	FakeNotification.shown.map(({ title, options }) => [title, options]);

test("the first click asks for the permission, and only a new entry then notifies", async () => {
	stubNotifications();
	show([farewell]);
	arrive(farewell, paused);
	expect(FakeNotification.permission).toBe("default");
	expect(shown()).toEqual([]);

	fireEvent.click(document.body);
	await act(async () => {});
	openInbox(2);
	expect(notifySwitch()).toBeChecked();
	arrive(farewell, paused, greeting);
	expect(shown()).toEqual([
		["Question · Gadgets", { body: "#9 Add a greeting", tag: "2" }],
	]);
});

test("a new entry does not notify while the page has the focus, nor once it loses it", async () => {
	const hasFocus = await showSwitchedOn();
	hasFocus.mockReturnValue(true);
	arrive(farewell);
	hasFocus.mockReturnValue(false);
	arrive(farewell);
	expect(shown()).toEqual([]);
});

test("entries that came while the stream was down do not notify, but the next one does", async () => {
	await showSwitchedOn(farewell);
	act(() => useFarm.setState({ live: false }));
	arrive(farewell, paused);
	act(() => useFarm.setState({ live: true }));
	expect(shown()).toEqual([]);
	arrive(farewell, paused, greeting);
	expect(FakeNotification.shown).toHaveLength(1);
});

test("the entries of the first snapshot do not notify when the switch is remembered", async () => {
	await showSwitchedOn();
	cleanup();

	useFarm.setState({ live: false });
	render(<App reconnect={() => {}} />);
	arrive(farewell);
	act(() => useFarm.setState({ live: true }));
	expect(shown()).toEqual([]);
	openInbox(1);
	expect(notifySwitch()).toBeChecked();
	arrive(farewell, greeting);
	expect(FakeNotification.shown).toHaveLength(1);
});

test("a Notice that changes in place notifies once, and names no work item", async () => {
	await showSwitchedOn();
	arrive({ ...loggedOut, title: "Poll failed", reason: "poll failed" });
	arrive(loggedOut);
	expect(shown()).toEqual([["Notice · Gadgets", { body: "", tag: "6" }]]);
});

test("a notification has only the number of a work item whose title is not known yet", async () => {
	await showSwitchedOn();
	act(() =>
		useFarm.setState(({ farm }) => {
			const poll = {
				...farm.polls[1],
				status: "waiting" as const,
				workItems: null,
			};
			return { farm: { ...farm, polls: { ...farm.polls, 1: poll } } };
		}),
	);
	arrive(paused);
	expect(shown()).toEqual([["Notice · Widgets", { body: "#7", tag: "5" }]]);
});

function clickNotification() {
	const focus = vi.spyOn(window, "focus").mockReturnValue();
	act(() => FakeNotification.shown.at(-1)?.onclick?.());
	expect(focus).toHaveBeenCalled();
}

test("a click on a notification focuses the tab and opens the work item on its farm", async () => {
	await showSwitchedOn();
	fireEvent.click(screen.getByRole("button", { name: "Close the inbox" }));
	arrive(greeting);
	fireEvent.click(screen.getByRole("button", { name: "Add project" }));
	clickNotification();
	expect(location.pathname).toBe("/projects/2/work-items/9");
	expect(
		await screen.findByRole("dialog", { name: "Add a greeting" }),
	).toBeVisible();
	expect(screen.queryByRole("dialog", { name: "Add project" })).toBeNull();
	expect(paneTab("Inbox (1)")).toHaveAttribute("aria-selected", "true");
});

const paneTab = (name: string) => screen.getByRole("tab", { name });

test("a click opens the Inbox tab of a pane that is open, and any other way in the Overview", async () => {
	await showSwitchedOn(farewell);
	fireEvent.click(
		screen.getByRole("button", { name: "Open #7 Add a farewell" }),
	);
	expect(paneTab("Overview")).toHaveAttribute("aria-selected", "true");
	fireEvent.click(paneTab("Transcript"));
	arrive(farewell, paused);
	clickNotification();
	expect(paneTab("Inbox (2)")).toHaveAttribute("aria-selected", "true");

	fireEvent.click(screen.getByRole("button", { name: "Close" }));
	fireEvent.click(
		screen.getAllByRole("button", { name: "Open #7 Add a farewell" })[0],
	);
	expect(paneTab("Overview")).toHaveAttribute("aria-selected", "true");
});

test("run settings that a notification click left do not come back with the seed bag", async () => {
	await showSwitchedOn();
	fireEvent.click(screen.getByRole("button", { name: "Close the inbox" }));
	const seed = item({ number: 8, title: "Greet", state: "needs-info" });
	act(() =>
		useFarm.setState(({ farm }) => {
			const poll = { ...farm.polls[1], workItems: [seed] };
			return { farm: { ...farm, polls: { ...farm.polls, 1: poll } } };
		}),
	);
	const openBag = () =>
		fireEvent.click(screen.getAllByRole("button", { name: /^Seed bag/ })[0]);
	openBag();
	fireEvent.click(screen.getByRole("button", { name: "Plant for triage #8" }));
	expect(screen.getByRole("dialog", { name: "Triage #8" })).toBeVisible();

	arrive(paused);
	clickNotification();
	act(() => useFarm.setState({ path: "/projects/1" }));
	fireEvent.click(screen.getByRole("button", { name: "Close the inbox" }));
	openBag();
	expect(screen.getByRole("dialog", { name: /^Seed bag/ })).toBeVisible();
	expect(screen.queryByRole("dialog", { name: "Triage #8" })).toBeNull();
});

const warning = { name: "Leave without saving?" };
const nameField = () => screen.getByLabelText("Name");
const rename = (value: string) =>
	fireEvent.change(nameField(), { target: { value } });

async function showEditedProject(...arrived: InboxEntry[]) {
	await showSwitchedOn();
	fireEvent.click(screen.getByRole("button", { name: "Close the inbox" }));
	arrive(...arrived);
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	const dialog = screen.getByRole("dialog", { name: "Edit project" });
	await waitFor(() => expect(dialog).toContainElement(focused()));
	nameField().focus();
	rename("Gizmos");
}

const leave = (name: string) =>
	fireEvent.click(
		within(screen.getByRole("dialog", warning)).getByRole("button", { name }),
	);

test.each(["Cancel", "Escape"])(
	"%s on the warning keeps what was typed in the project dialog",
	async (way) => {
		await showEditedProject(greeting);
		clickNotification();
		const asked = screen.getByRole("dialog", warning);
		expect(asked).toHaveTextContent("unsaved changes");
		await waitFor(() => expect(asked).toContainElement(focused()));

		if (way === "Cancel") leave("Cancel");
		else fireEvent.keyDown(focused(), { key: "Escape" });

		await waitFor(() =>
			expect(screen.queryByRole("dialog", warning)).toBeNull(),
		);
		expect(nameField()).toHaveValue("Gizmos");
		await waitFor(() => expect(nameField()).toHaveFocus());
		expect(location.pathname).toBe("/projects/1");
	},
);

test("the warning gives the focus back to the project dialog, also when the address names a work item", async () => {
	await showSwitchedOn();
	arrive(greeting);
	act(() => useFarm.setState({ path: "/projects/1/work-items/7" }));
	const pane = screen.getByRole("dialog", { name: "Add a farewell" });
	await waitFor(() => expect(pane).toContainElement(focused()));
	const edit = { name: "Edit project", hidden: true };
	fireEvent.click(screen.getByRole("button", edit));
	const dialog = screen.getByRole("dialog", { name: "Edit project" });
	await waitFor(() => expect(dialog).toContainElement(focused()));
	nameField().focus();
	rename("Gizmos");
	clickNotification();
	const asked = screen.getByRole("dialog", warning);
	await waitFor(() => expect(asked).toContainElement(focused()));
	leave("Cancel");
	await waitFor(() => expect(asked).not.toBeInTheDocument());
	await act(async () => {});
	expect(nameField()).toHaveFocus();
});

test("leaving the project dialog drops what was typed and opens the work item", async () => {
	await showEditedProject(greeting);
	clickNotification();
	leave("Leave");
	const pane = await screen.findByRole("dialog", { name: "Add a greeting" });
	expect(location.pathname).toBe("/projects/2/work-items/9");
	expect(screen.queryByLabelText("Name")).toBeNull();
	await waitFor(() => expect(pane).toContainElement(focused()));
});

test.each(["before", "after"])(
	"a click opens the work item when the edited project is removed %s it",
	async (when) => {
		await showEditedProject(greeting);
		if (when === "after") clickNotification();
		act(() =>
			useFarm.setState(({ farm }) => ({
				farm: { ...farm, projects: [gadgets] },
			})),
		);
		if (when === "before") clickNotification();
		expect(
			await screen.findByRole("dialog", { name: "Add a greeting" }),
		).toBeVisible();
		expect(screen.queryByRole("dialog", warning)).toBeNull();
	},
);

test("the latest notification wins while the warning shows", async () => {
	await showEditedProject(greeting);
	clickNotification();
	arrive(greeting, loggedOut);
	clickNotification();
	leave("Leave");
	expect(await screen.findByRole("dialog", { name: "Inbox" })).toBeVisible();
	expect(location.pathname).toBe("/projects/1");
});

test("a project dialog changed back to what is saved closes without a warning", async () => {
	await showEditedProject(greeting);
	rename("Widgets");
	clickNotification();
	expect(screen.queryByRole("dialog", warning)).toBeNull();
	expect(
		await screen.findByRole("dialog", { name: "Add a greeting" }),
	).toBeVisible();
});

test("Escape on the warning leaves an open folder browser alone", async () => {
	await showEditedProject(greeting);
	const listing = { path: "/work", parent: null, folders: [] };
	fetchMock.mockResolvedValueOnce(Response.json(listing));
	fireEvent.click(screen.getByRole("button", { name: "Browse: Clone path" }));
	const browser = await screen.findByRole("dialog", { name: /folder/ });
	await waitFor(() => expect(browser).toContainElement(focused()));
	clickNotification();
	const asked = screen.getByRole("dialog", warning);
	await waitFor(() => expect(asked).toContainElement(focused()));
	fireEvent.keyDown(focused(), { key: "Escape" });
	await waitFor(() => expect(screen.queryByRole("dialog", warning)).toBeNull());
	expect(screen.getByRole("dialog", { name: /folder/ })).toBeVisible();
});

function holdSave() {
	let resolve = (_response: Response) => {};
	fetchMock.mockReturnValueOnce(
		new Promise((r) => {
			resolve = r;
		}),
	);
	fireEvent.click(screen.getByRole("button", { name: "Save" }));
	return (body: object, status = 200) =>
		act(async () => resolve(Response.json(body, { status })));
}

test.each([null, "Auth check failed: HTTP 404"])(
	"a save on its way has to end before leaving, and then nothing is lost (warning: %s)",
	async (authWarning) => {
		await showEditedProject(greeting);
		const answer = holdSave();
		clickNotification();
		const asked = within(screen.getByRole("dialog", warning));
		expect(asked.getByRole("button", { name: "Leave" })).toHaveAttribute(
			"aria-disabled",
			"true",
		);
		const project = { ...widgets, name: "Gizmos" };
		await answer({ project, warning: authWarning });
		expect(
			await screen.findByRole("dialog", { name: "Add a greeting" }),
		).toBeVisible();
		expect(screen.queryByRole("dialog", warning)).toBeNull();
		expect(location.pathname).toBe("/projects/2/work-items/9");
	},
);

test.each([
	["changed", "Gizmos"],
	["unchanged", "Widgets"],
])(
	"a save that fails under the warning still lets the dev choose (%s project)",
	async (_, name) => {
		await showEditedProject(greeting);
		rename(name);
		const answer = holdSave();
		clickNotification();
		await answer({ error: "gh: HTTP 502" }, 502);
		leave("Cancel");
		expect(nameField()).toHaveValue(name);
		expect(screen.getByRole("alert")).toHaveTextContent("gh: HTTP 502");
	},
);

test("a project that was just saved needs no warning", async () => {
	await showEditedProject(greeting);
	const project = { ...widgets, name: "Gizmos" };
	await holdSave()({ project, warning: "Auth check failed: HTTP 404" });
	expect(nameField()).toBeVisible();
	clickNotification();
	expect(
		await screen.findByRole("dialog", { name: "Add a greeting" }),
	).toBeVisible();
});

test("a click does not touch the add-project dialog once no project is left", async () => {
	await showSwitchedOn();
	fireEvent.click(screen.getByRole("button", { name: "Close the inbox" }));
	arrive(greeting);
	act(() =>
		useFarm.setState(({ farm }) => ({
			inbox: [],
			farm: { ...farm, projects: [] },
		})),
	);
	rename("Gizmos");
	clickNotification();
	expect(screen.getAllByRole("dialog")).toHaveLength(1);
	expect(nameField()).toHaveValue("Gizmos");
	expect(location.pathname).toBe("/projects/1");
});

test("a click on a project-level notification opens the inbox, also from a work item", async () => {
	await showSwitchedOn();
	arrive(loggedOut);
	act(() => useFarm.setState({ path: "/projects/1/work-items/7" }));
	expect(screen.queryByRole("dialog", { name: "Inbox" })).toBeNull();
	clickNotification();
	expect(await screen.findByRole("dialog", { name: "Inbox" })).toBeVisible();
	expect(location.pathname).toBe("/projects/1");
});

test("a click on a project-level notification opens a pinned inbox that was closed since", async () => {
	await showSwitchedOn();
	arrive(loggedOut);
	fireEvent.click(screen.getByRole("button", { name: "Pin" }));
	fireEvent.click(screen.getByRole("button", { name: "Close the inbox" }));
	expect(screen.queryByRole("complementary")).toBeNull();
	act(() => useFarm.setState({ path: "/projects/1/work-items/7" }));
	clickNotification();
	expect(screen.getByRole("complementary", { name: "Inbox" })).toBeVisible();
	expect(screen.getByRole("dialog", { name: "Add a farewell" })).toBeVisible();
});

test("a key press asks too, but not one that is no gesture to the browser", async () => {
	stubNotifications();
	const ask = vi.spyOn(FakeNotification, "requestPermission");
	show([]);
	Object.assign(navigator.userActivation, { isActive: false });
	fireEvent.keyDown(document.body, { key: "Escape" });
	expect(ask).not.toHaveBeenCalled();
	Object.assign(navigator.userActivation, { isActive: true });
	fireEvent.keyDown(document.body, { key: "Tab" });
	fireEvent.click(document.body);
	await act(async () => {});
	expect(ask).toHaveBeenCalledOnce();
});

test("the switch is on while the browser's question is open, and flips off when the dev refuses", async () => {
	stubNotifications("denied");
	show([]);
	openInbox(0);
	expect(notifySwitch()).toBeChecked();
	expect(notifySwitch()).toHaveAccessibleDescription(
		"Not allowed by the browser yet. Answer its question. Nothing arrives when the tab is closed.",
	);
	await act(async () => {});
	expect(notifySwitch()).not.toBeChecked();
	await flipSwitch();
	expect(notifySwitch()).not.toBeChecked();
	expect(notifySwitch()).toHaveAccessibleDescription(
		/browser blocks notifications.*Nothing arrives when the tab is closed/,
	);
	arrive(farewell);
	expect(shown()).toEqual([]);
});

test("a question that is closed without an answer flips the switch off until a reload", async () => {
	stubNotifications("default");
	const ask = vi.spyOn(FakeNotification, "requestPermission");
	await showAsked([]);
	expect(notifySwitch()).not.toBeChecked();
	expect(notifySwitch()).toHaveAccessibleDescription(
		/^Not allowed.*Turn this on/,
	);
	fireEvent.click(screen.getByRole("dialog", { name: "Inbox" }));
	expect(ask).toHaveBeenCalledOnce();
	await flipSwitch();
	expect(ask).toHaveBeenCalledTimes(2);

	cleanup();
	await showAsked([]);
	expect(ask).toHaveBeenCalledTimes(3);
});

test("a switch that the dev turned off asks nothing until it is turned on", async () => {
	await showSwitchedOn();
	await flipSwitch();
	cleanup();
	FakeNotification.permission = "default";
	const ask = vi.spyOn(FakeNotification, "requestPermission");
	await showAsked([]);
	expect(notifySwitch()).not.toBeChecked();
	expect(notifySwitch()).toHaveAccessibleDescription(
		"Your system settings must allow them too. Nothing arrives when the tab is closed.",
	);
	expect(ask).not.toHaveBeenCalled();
	await flipSwitch();
	expect(ask).toHaveBeenCalledOnce();
	expect(notifySwitch()).toBeChecked();
});

test("the switch follows a permission that is taken away and given back", async () => {
	const status = new EventTarget();
	const change = (permission: NotificationPermission) =>
		act(() => {
			FakeNotification.permission = permission;
			status.dispatchEvent(new Event("change"));
		});
	stubNotifications();
	Object.assign(navigator, { permissions: { query: async () => status } });
	await showAsked([]);

	change("denied");
	expect(notifySwitch()).not.toBeChecked();
	expect(notifySwitch()).toHaveAccessibleDescription(/browser blocks/);
	arrive(farewell);
	expect(shown()).toEqual([]);
	change("default");
	expect(notifySwitch()).toHaveAccessibleDescription(/Not allowed/);
	change("granted");
	expect(notifySwitch()).toBeChecked();
	arrive(farewell, greeting);
	expect(FakeNotification.shown).toHaveLength(1);
});

test("turning the switch off stops the notifications, also after a reload", async () => {
	await showSwitchedOn();
	await flipSwitch();
	arrive(farewell);
	expect(shown()).toEqual([]);
	cleanup();
	show([]);
	openInbox(0);
	expect(notifySwitch()).not.toBeChecked();
});

const otherTabWrote = (key: string | null, newValue: string | null) =>
	act(() => {
		if (key === null) localStorage.clear();
		else if (newValue === null) localStorage.removeItem(key);
		else localStorage.setItem(key, newValue);
		window.dispatchEvent(new StorageEvent("storage", { key, newValue }));
	});

test("the switch follows another tab at once, and cleared site data turns it on", async () => {
	await showSwitchedOn();
	otherTabWrote("desktopNotificationsOff", "true");
	expect(notifySwitch()).not.toBeChecked();
	arrive(farewell);
	expect(shown()).toEqual([]);

	otherTabWrote("desktopNotificationsOff", null);
	expect(notifySwitch()).toBeChecked();
	arrive(farewell, greeting);
	expect(FakeNotification.shown).toHaveLength(1);

	otherTabWrote("desktopNotificationsOff", "true");
	otherTabWrote("inboxPinned", null);
	expect(notifySwitch()).not.toBeChecked();
	otherTabWrote(null, null);
	expect(notifySwitch()).toBeChecked();
});

test("following another tab writes nothing back, so two quick flips settle", async () => {
	await showSwitchedOn();
	act(() => {
		const late = { key: "desktopNotificationsOff", newValue: "true" };
		window.dispatchEvent(new StorageEvent("storage", late));
	});
	expect(localStorage.getItem("desktopNotificationsOff")).toBeNull();
});

test("the inbox pin stays as it is when another tab changes it", () => {
	show([]);
	openInbox(0);
	otherTabWrote("inboxPinned", "true");
	expect(screen.getByRole("button", { name: "Pin" })).toBeVisible();
	fireEvent.click(screen.getByRole("button", { name: "Pin" }));
	otherTabWrote(null, null);
	expect(screen.getByRole("button", { name: "Unpin" })).toBeVisible();
});

test("the switch is disabled in a browser without desktop notifications", () => {
	show([farewell]);
	openInbox(1);
	expect(notifySwitch()).toHaveAttribute("aria-disabled", "true");
	expect(notifySwitch()).toHaveAccessibleDescription(
		"This browser has no desktop notifications.",
	);
	arrive(farewell, greeting);
	expect(screen.getAllByRole("listitem")).toHaveLength(2);
});

test("notifications work for the visit when the browser blocks site data", async () => {
	vi.spyOn(window, "localStorage", "get").mockImplementation(() => {
		throw new DOMException("denied", "SecurityError");
	});
	await showSwitchedOn();
	arrive(farewell);
	expect(FakeNotification.shown).toHaveLength(1);
});
