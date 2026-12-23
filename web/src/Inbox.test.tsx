import {
	act,
	fireEvent,
	render,
	screen,
	waitFor,
	within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import { type InboxEntry, type Project, useFarm, type WorkItem } from "./store";

const widgets: Project = {
	id: 1,
	name: "Widgets",
	tracker: "github",
	trackerUrl: "https://github.com/acme/widgets",
	clonePath: "/work/widgets",
	repoUrl: "https://github.com/acme/widgets.git",
};
const gadgets: Project = { ...widgets, id: 2, name: "Gadgets" };

function item(number: number, title: string): WorkItem {
	return {
		number,
		title,
		url: `https://github.com/acme/widgets/issues/${number}`,
		body: "",
		labels: [],
		assignees: [],
		state: "triaging",
		owner: "mine",
		noAgent: false,
		agentActive: true,
		pending: false,
	};
}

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

const fetchMock = vi.fn(async (_url: string, _init?: RequestInit) =>
	Response.json({}),
);

beforeEach(() => {
	fetchMock.mockClear();
	vi.stubGlobal("fetch", fetchMock);
});
afterEach(() => vi.unstubAllGlobals());

function show(inbox: InboxEntry[], path = "/projects/1") {
	const polled = (workItem: WorkItem) => ({
		status: "ok" as const,
		workItems: [workItem],
		plots: [workItem.number],
		runs: {},
	});
	history.replaceState(null, "", path);
	useFarm.setState({
		live: true,
		path,
		inbox,
		drafts: {},
		farm: {
			projects: [widgets, gadgets],
			polls: {
				"1": polled(item(7, "Add a farewell")),
				"2": polled(item(9, "Add a greeting")),
			},
			farmhands: { limit: 12, busy: [] },
		},
	});
	render(<App reconnect={() => {}} />);
}

const answered = () =>
	fetchMock.mock.calls
		.filter(([url]) => url.startsWith("/api/inbox/"))
		.map(([url, init]) => [url, JSON.parse(String(init?.body)).answers]);

function openInbox(count: number) {
	const button = screen.getByRole("button", { name: `Inbox (${count})` });
	button.focus();
	fireEvent.click(button);
	return screen.getByRole("dialog", { name: "Inbox" });
}

test("the tab title counts the open entries, and has no count at zero", () => {
	show([farewell, greeting]);
	expect(document.title).toBe("(2) agents_farm");
	act(() => useFarm.setState({ inbox: [] }));
	expect(document.title).toBe("agents_farm");
	expect(openInbox(0)).toHaveTextContent("Nothing waits on you.");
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
