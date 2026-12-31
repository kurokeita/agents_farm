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
	choose,
	gadgets,
	item,
	pausedNotice,
	pollBrings,
	running,
	runSettings,
	widgets,
} from "./fixtures";
import {
	type NoticeEntry,
	navigate,
	type Poll,
	type Run,
	useFarm,
	type WorkItem,
} from "./store";
import { type LoggedEvent, loadTranscript, onAgentEvent } from "./transcript";

const url = "https://github.com/acme/widgets/issues/7";
const working: Run = {
	...running,
	stage: "implement",
	stages: [
		{ stage: "verify", agents: [4] },
		{ stage: "implement", agents: [5] },
	],
};
const reviewing: Run = {
	...working,
	stage: "review",
	stages: [...working.stages, { stage: "review", agents: [7, 8, 9] }],
	reviewers: 3,
};
const pausedByDev: Run = { ...running, state: "paused", interrupted: true };

/** With no work item, the tracker has not answered since the factory started. */
function show(
	workItem: WorkItem | null,
	{
		path = "/projects/1/work-items/7",
		run,
		older = [],
	}: { path?: string; run?: Run; older?: Run[] } = {},
) {
	const poll: Poll = {
		status: workItem ? "ok" : "failed",
		workItems: workItem && [workItem],
		plots: workItem?.state === "triaging" ? [7] : [null],
		runs: run ? { "7": [run, ...older] } : {},
		worktrees: {},
		removalBlockers: [],
		reading: false,
	};
	history.replaceState(null, "", path);
	useFarm.setState({
		live: true,
		path,
		paneTab: "overview",
		farm: {
			projects: [widgets],
			polls: { "1": poll },
			farmhands: { limit: 12, busy: [] },
		},
		inbox: [],
		feedbackDrafts: {},
	});
	render(<App reconnect={() => {}} />);
}

const focused = () => document.activeElement as HTMLElement;
const pane = () => screen.getByRole("dialog", { name: "Add a farewell" });
const openTranscriptTab = () =>
	fireEvent.click(screen.getByRole("tab", { name: "Transcript" }));

let loaded: (url: string, init?: RequestInit) => Response | Promise<Response>;
let related: () => Response | Promise<Response>;
const fetchMock = vi.fn(async (url: string, init?: RequestInit) =>
	url.endsWith("/related") ? related() : loaded(url, init),
);
const transcriptReads = () =>
	fetchMock.mock.calls
		.map(([url]) => url)
		.filter((url) => url.endsWith("/transcript"));
const transcriptOf = (
	events: LoggedEvent[],
	lastEventAt = Date.now(),
	earlier: LoggedEvent[] = [],
) => {
	loaded = () => Response.json({ earlier, events, lastEventAt });
};
const live = (line: number, event: LoggedEvent["event"], agent = 5) =>
	act(async () => {
		onAgentEvent({ agent, line, event });
		await new Promise(requestAnimationFrame);
	});
const start: LoggedEvent = { line: 0, event: { type: "stage-start" } };

beforeEach(() => {
	// jsdom lays nothing out, and a virtual list with no height renders no row.
	vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(600);
	vi.stubGlobal("fetch", fetchMock);
	related = () => Response.json([]);
	transcriptOf([start]);
});

test("the seed bag opens the pane, puts it in the URL and comes back on close", async () => {
	show(item(), { path: "/projects/1" });
	fireEvent.click(screen.getAllByRole("button", { name: "Seed bag · 1" })[0]);
	fireEvent.click(screen.getByRole("button", { name: "Add a farewell" }));

	expect(location.pathname).toBe("/projects/1/work-items/7");
	await waitFor(() =>
		expect(pane()).toContainElement(document.activeElement as HTMLElement),
	);
	expect(screen.queryByRole("dialog", { name: /^Seed bag/ })).toBeNull();

	fireEvent.keyDown(document.activeElement as HTMLElement, { key: "Escape" });
	expect(location.pathname).toBe("/projects/1");
	expect(screen.getByRole("dialog", { name: /^Seed bag/ })).toBeVisible();
	await waitFor(() =>
		expect(
			screen.getByRole("button", { name: "Add a farewell" }),
		).toHaveFocus(),
	);
});

test("a run shows before the tracker's first answer", async () => {
	show(null, { run: running });
	const waiting = screen.getByRole("dialog", { name: "#7" });
	expect(waiting).toHaveTextContent("Waiting for the tracker…");
	openTranscriptTab();
	expect(waiting).toHaveTextContent("RUNNING at triage");
	expect(await screen.findByRole("log")).toHaveTextContent("triage started");
});

test("a warehouse row opens the pane, and its number links to the tracker", () => {
	show(item({ state: "done" }), { path: "/projects/1" });
	fireEvent.click(screen.getAllByRole("button", { name: "Warehouse · 1" })[0]);
	expect(screen.getByRole("link", { name: "#7" })).toHaveAttribute("href", url);
	fireEvent.click(screen.getByRole("button", { name: "Add a farewell" }));
	expect(pane()).toBeVisible();
});

test("a plot opens the pane, and a click on the background closes it", async () => {
	show(item({ state: "triaging" }), { path: "/projects/1", run: running });
	fireEvent.click(screen.getByRole("button", { name: /#7 Add a farewell/ }));
	expect(pane()).toBeVisible();

	const backdrop = document.querySelector(".pane-backdrop") as HTMLElement;
	fireEvent.pointerDown(backdrop);
	fireEvent.mouseDown(backdrop);
	fireEvent.click(backdrop);
	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(location.pathname).toBe("/projects/1");
});

test("an unknown project in the URL opens no work item of another one", () => {
	show(item(), { path: "/projects/9/work-items/7" });
	expect(screen.queryByRole("dialog")).toBeNull();
});

test("a work item the tracker no longer shows says so", () => {
	show(item(), { path: "/projects/1/work-items/8" });
	expect(screen.getByRole("dialog", { name: "#8" })).toHaveTextContent(
		"not among this project's work items",
	);
});

test.each([
	[null, null],
	[0, null],
	[1, "1 unresolved thread"],
	[3, "3 unresolved threads"],
])(
	"the header of a work item with %s unresolved threads says %s",
	(count, text) => {
		show(item({ state: "drafted", unresolvedThreads: count }));
		const chip = within(pane()).queryByText(/unresolved/);
		expect(chip?.textContent ?? null).toBe(text);
	},
);

test("content is sanitized Markdown whose links open safely in a new tab", () => {
	const body = [
		"**Bold** [docs](https://example.com/x) [near](/acme/widgets/wiki)",
		'<script>window.hacked = 1</script><p style="position:fixed" class="dialog-backdrop" onclick="x()">raw</p>',
		"<style>body{display:none}</style>",
		"[bad](javascript:alert(1))",
	].join("\n\n");
	show(item({ body }));
	const content = pane().querySelector(".item-content") as HTMLElement;

	expect(within(content).getByText("Bold").tagName).toBe("STRONG");
	const docs = within(content).getByRole("link", { name: "docs" });
	expect(docs).toHaveAttribute("href", "https://example.com/x");
	expect(docs).toHaveAttribute("target", "_blank");
	expect(docs).toHaveAttribute("rel", "noopener");
	expect(within(content).getByRole("link", { name: "near" })).toHaveAttribute(
		"href",
		"https://github.com/acme/widgets/wiki",
	);
	expect(within(content).queryByRole("link", { name: "bad" })).toBeNull();
	expect(content.querySelector("script, style, [onclick]")).toBeNull();
	const raw = within(content).getByText("raw");
	expect(raw.getAttributeNames()).toEqual([]);
});

test("an image is a placeholder that links to the work item", () => {
	const body =
		'![Mockup](https://example.com/a.png)\n\n<img src="https://example.com/b.png"><video src="https://example.com/c.mp4"></video>';
	show(item({ body }));
	expect(pane().querySelector("img, video, [src]")).toBeNull();
	for (const name of [/Mockup/, /^🖼 Image/]) {
		const link = screen.getByRole("link", { name });
		expect(link).toHaveAttribute("href", url);
		expect(link).toHaveAttribute("target", "_blank");
		expect(link).toHaveAttribute("rel", "noopener");
	}
});

test("an HTML description is sanitized but not read as Markdown", () => {
	const body =
		'<div>Use **two** stars</div><img src="https://example.com/a.png" onerror="x()"><script>x()</script>';
	show(item({ kind: "Bug", body, bodyFormat: "html" }));
	const content = pane().querySelector(".item-content") as HTMLElement;
	expect(within(content).getByText("Use **two** stars")).toBeVisible();
	expect(content.querySelector("img, script, strong")).toBeNull();
	expect(within(content).getByRole("link")).toHaveAttribute("href", url);
	expect(pane()).toHaveTextContent("#7 · Bug · owner nobody");
});

test("a description too deep to parse says so and leaves the page standing", () => {
	show(item({ body: `${">".repeat(10_000)} deep` }));
	expect(
		within(pane()).getByText("The factory could not read this description."),
	).toBeVisible();
});

test("Refresh asks for one reread and shows why one failed", async () => {
	show(item());
	loaded = () => Response.json({ error: "HTTP 401" }, { status: 502 });
	fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
	expect(fetchMock).toHaveBeenCalledWith(
		"/api/projects/1/work-items/7/refresh",
		{
			method: "POST",
			headers: { "content-type": "application/json" },
			body: "{}",
		},
	);
	expect(await screen.findByRole("alert")).toHaveTextContent("HTTP 401");
});

test("the run bar shows a chip for the stage and the time since the last event", async () => {
	transcriptOf([start], Date.now() - 125_000);
	show(item({ state: "triaging" }), { run: running });
	expect(screen.queryByRole("group", { name: "Run" })).toBeNull();
	openTranscriptTab();
	const bar = screen.getByRole("group", { name: "Run" });
	expect(within(bar).getByText("triage")).toHaveClass("chip");
	await waitFor(() => expect(bar).toHaveTextContent("last event 2m 5s ago"));

	await live(1, { type: "activity" });
	expect(bar).toHaveTextContent("last event 0s ago");
});

test("every run has a header, and only the latest is open until another is clicked", async () => {
	const old: Run = {
		id: 2,
		stage: "implement",
		stages: [{ stage: "implement", agents: [4] }],
		reviewers: 0,
		browserChecks: false,
		rework: false,
		state: "stopped",
		interrupted: false,
		feedback: [],
		lastEventAt: Date.now() - 3_600_000,
		port: null,
	};
	show(item(), { run: running, older: [old] });
	openTranscriptTab();
	expect(await screen.findByRole("log")).toHaveTextContent("triage started");
	const [latest, older] = within(screen.getByRole("tabpanel")).getAllByRole(
		"button",
		{ name: /last event|RUNNING/ },
	);
	expect(latest).toHaveTextContent("RUNNING at triage");
	expect(latest).toHaveAttribute("aria-expanded", "true");
	expect(older).toHaveTextContent("STOPPED at implement · last event 1h 0m");
	expect(older).toHaveAttribute("aria-expanded", "false");
	const asked = fetchMock.mock.calls.map(([url]) => url);
	expect(asked).toContain("/api/agents/5/transcript");
	expect(asked).not.toContain("/api/agents/4/transcript");

	transcriptOf([start], old.lastEventAt ?? 0);
	fireEvent.click(older);
	await waitFor(() =>
		expect(screen.getByRole("log")).toHaveTextContent("implement started"),
	);
	expect(latest).toHaveAttribute("aria-expanded", "false");
	await live(1, { type: "activity" });
	expect(latest).toHaveTextContent("last event 0s ago");
	expect(older).toHaveTextContent("last event 1h 0m");

	fireEvent.click(older);
	expect(screen.queryByRole("log")).toBeNull();
});

test("the transcript keeps what earlier agents of the run did, and says how each went on", async () => {
	const says = (line: number, text: string): LoggedEvent => ({
		line,
		event: { type: "message", role: "assistant", text },
	});
	const ends = (status: string, summary: string): LoggedEvent => ({
		line: 9,
		event: { type: "stage-end", outcome: { status, summary } },
	});
	transcriptOf([start, says(1, "Third.")], Date.now(), [
		...[start, says(1, "First."), ends("interrupted", "Interrupted.")],
		...[start, says(1, "Second."), ends("failed", "It broke.")],
	]);
	show(item(), { run: running });
	openTranscriptTab();
	const log = await screen.findByRole("log");
	await live(2, { type: "text", text: "Live." });
	const parts = [
		...["triage started", "First.", "triage interrupted ──"],
		...["triage resumed", "Second.", "triage ended: failed", "It broke."],
		...["triage retried", "Third.", "Live."],
	];
	const places = parts.map((part) => log.textContent?.indexOf(part) ?? -1);
	expect(places).not.toContain(-1);
	expect(places).toEqual([...places].sort((a, b) => a - b));
});

test("the transcript folds the prompt, tool calls and results to one line each", async () => {
	transcriptOf([
		start,
		{
			line: 1,
			event: { type: "message", role: "user", text: "\nTriage #7\nBe brief" },
		},
		{
			line: 2,
			event: {
				type: "tool-call",
				id: "a",
				name: "Bash",
				input: { command: "ls", description: "List the files" },
			},
		},
		{
			line: 3,
			event: {
				type: "tool-result",
				id: "a",
				content: [{ type: "text", text: "README.md\nsrc" }],
				error: true,
			},
		},
		{
			line: 4,
			event: {
				type: "stage-end",
				outcome: { status: "blocked", summary: "No access" },
			},
		},
	]);
	show(item(), { run: { ...running, state: "paused" } });
	openTranscriptTab();
	const log = await screen.findByRole("log");
	for (const text of ["triage started", "triage ended: blocked", "No access"]) {
		expect(log).toHaveTextContent(text);
	}
	for (const [line, rest] of [
		["Factory Triage #7", "Be brief"],
		["Bash List the files", '"command": "ls"'],
		["Error README.md", "src"],
	]) {
		const row = within(log).getByRole("button", { name: line });
		expect(row).toHaveAttribute("aria-expanded", "false");
		expect(log).not.toHaveTextContent(rest);
		fireEvent.click(row);
		expect(row).toHaveAttribute("aria-expanded", "true");
		expect(log).toHaveTextContent(rest);
		fireEvent.click(row);
		expect(log).not.toHaveTextContent(rest);
	}
});

test("tokens grow one message until the whole message replaces them", async () => {
	show(item(), { run: running });
	openTranscriptTab();
	const log = await screen.findByRole("log");
	await live(1, { type: "text", text: "Hel" });
	await live(2, { type: "text", text: "lo" }, 99);
	await live(2, { type: "text", text: "lo wor" });
	expect(log).toHaveTextContent("Hello wor");
	const rows = log.querySelectorAll("[data-index]").length;
	await live(3, { type: "message", role: "assistant", text: "Hello world" });
	expect(log.textContent?.match(/Hello wor/g)).toHaveLength(1);
	expect(log).toHaveTextContent("Hello world");
	expect(log.querySelectorAll("[data-index]")).toHaveLength(rows);
});

test("events that arrive during the load are neither lost nor shown twice", async () => {
	let answer = (_: Response) => {};
	loaded = () => new Promise((resolve) => (answer = resolve));
	show(item(), { run: running });
	openTranscriptTab();
	const message = (line: number, text: string): LoggedEvent => ({
		line,
		event: { type: "message", role: "assistant", text },
	});
	await live(1, message(1, "first").event);
	await live(2, message(2, "second").event);
	await act(async () =>
		answer(
			Response.json({
				earlier: [],
				events: [start, message(1, "first")],
				lastEventAt: 1,
			}),
		),
	);
	const log = await screen.findByRole("log");
	expect(log.textContent?.match(/first/g)).toHaveLength(1);
	expect(log).toHaveTextContent("second");

	transcriptOf([start, message(1, "first"), message(2, "second")]);
	await act(() => loadTranscript());
	expect(log.textContent?.match(/second/g)).toHaveLength(1);
});

test("the agent's thinking folds to its first line", async () => {
	show(item(), { run: running });
	openTranscriptTab();
	const log = await screen.findByRole("log");
	await live(1, { type: "thinking", text: "Is it a bug?\nThe log says so." });
	const row = within(log).getByRole("button", { name: /^Thinking/ });
	expect(row).toHaveTextContent("Thinking Is it a bug?");
	expect(log).not.toHaveTextContent("The log says so.");
	fireEvent.click(row);
	expect(log).toHaveTextContent("The log says so.");
	expect(log.textContent?.match(/Is it a bug/g)).toHaveLength(1);
});

test("two events of one line both show when a frame falls between them", async () => {
	show(item(), { run: running });
	openTranscriptTab();
	const log = await screen.findByRole("log");
	await live(1, { type: "message", role: "assistant", text: "Reading." });
	await live(1, { type: "tool-call", id: "a", name: "Glob", input: {} });
	expect(log).toHaveTextContent("Reading.");
	expect(log).toHaveTextContent("Glob");
});

test("a load that ends in an open message still covers its later lines", async () => {
	const call: LoggedEvent = {
		line: 3,
		event: { type: "tool-call", id: "a", name: "Glob", input: {} },
	};
	transcriptOf([start, call, { line: 2, event: { type: "text", text: "Hm" } }]);
	show(item(), { run: running });
	openTranscriptTab();
	const log = await screen.findByRole("log");
	await live(call.line, call.event);
	expect(log.textContent?.match(/Glob/g)).toHaveLength(1);
});

test("a deleted stream log shows as a deleted transcript", async () => {
	loaded = () =>
		Response.json({ error: "transcript deleted" }, { status: 410 });
	show(item(), { run: { ...running, state: "finished" } });
	openTranscriptTab();
	expect(await screen.findByText("transcript deleted")).toBeVisible();
	expect(screen.queryByRole("log")).toBeNull();
});

test("a work item with no run says so in the Transcript tab", () => {
	show(item());
	openTranscriptTab();
	expect(
		screen.getByText("No agent has worked on this item yet."),
	).toBeVisible();
	expect(transcriptReads()).toEqual([]);
});

test("arrow keys move between the tabs", async () => {
	show(item());
	const overview = screen.getByRole("tab", { name: "Overview" });
	await waitFor(() =>
		expect(pane()).toContainElement(document.activeElement as HTMLElement),
	);
	act(() => overview.focus());
	fireEvent.keyDown(overview, { key: "ArrowRight" });
	const transcript = screen.getByRole("tab", { name: "Transcript" });
	await waitFor(() => expect(transcript).toHaveFocus());
});

const RUN_ACTION = /^(Pause|Stop|Resume|Retry stage)$/;
const posted = () =>
	fetchMock.mock.calls
		.filter(([, init]) => init?.method === "POST")
		.map(([url, init]) => [url, JSON.parse(String(init?.body))]);

const becomes = (state: Run["state"]) =>
	pollBrings({ runs: { "7": [{ ...running, state }] } });

test("a working run's bar has its five stages, and only those it reached are pressable", () => {
	show(item({ state: "working" }), { run: { ...working, state: "paused" } });
	openTranscriptTab();
	const bar = screen.getByRole("group", { name: "Run" });
	const chips = [...bar.querySelectorAll(".chip")];
	expect(chips.map((chip) => [chip.textContent, chip.tagName])).toEqual([
		["verify", "BUTTON"],
		["implement", "BUTTON"],
		["simplify", "SPAN"],
		["draft-pr", "SPAN"],
		["summary", "SPAN"],
	]);
	expect(chips[1]).toHaveClass("warn");
	expect(chips[1]).toHaveAttribute("aria-current", "step");
	expect(bar.querySelectorAll("[aria-current]")).toHaveLength(1);
	expect(bar.querySelector("button button")).toBeNull();
});

const withApp: Run = {
	...working,
	port: 4711,
	stages: [{ stage: "setup", agents: [3] }, ...working.stages],
};

test("a run whose worktree was set up starts with a setup chip and links to its app", () => {
	show(item({ state: "working" }), {
		run: { ...withApp, stage: "setup", stages: [withApp.stages[0]] },
	});
	const app = screen.getByRole("link", { name: "app on port 4711" });
	expect(app).toHaveAttribute("href", "http://localhost:4711");
	openTranscriptTab();
	const bar = screen.getByRole("group", { name: "Run" });
	const chips = [...bar.querySelectorAll(".chip")].map((c) => c.textContent);
	expect(chips).toEqual([
		"setup",
		"verify",
		"implement",
		"simplify",
		"draft-pr",
		"summary",
	]);
});

test("a run without a setup entry has no app and no setup to run", () => {
	show(item({ state: "working" }), { run: { ...working, state: "stopped" } });
	openTranscriptTab();
	expect(screen.queryByRole("link", { name: /^app on/ })).toBeNull();
	expect(screen.queryByRole("button", { name: SETUP })).toBeNull();
});

const SETUP = "Run setup again";

test("setup runs again on the newest run with an app once no agent is live", async () => {
	const triage: Run = { ...running, id: 4, state: "finished" };
	const ended: Run = { ...withApp, state: "finished" };
	show(item({ state: "working" }), {
		run: triage,
		older: [ended, { ...ended, id: 2, port: 4710 }],
	});
	openTranscriptTab();
	fireEvent.click(screen.getByRole("button", { name: SETUP }));
	await act(async () => {});
	expect(posted()).toEqual([["/api/runs/3/setup", {}]]);

	pollBrings({ runs: { "7": [{ ...withApp, state: "paused" }] } });
	expect(screen.getByRole("button", { name: SETUP })).toBeVisible();
	const refused: Run[][] = [
		[withApp],
		[{ ...withApp, stage: "setup", state: "paused" }],
		[{ ...triage, state: "running" }, ended],
	];
	for (const runs of refused) {
		pollBrings({ runs: { "7": runs } });
		expect(screen.queryByRole("button", { name: SETUP })).toBeNull();
	}
});

const idle = { tearingDown: false, waiting: false };
const idleWorktree = { worktrees: { "7": idle } };
const tearDown = () => screen.queryByRole("button", { name: "Tear down" });
const confirmTearDown = () =>
	screen.getByRole("dialog", { name: "Tear down the worktree of #7?" });

test("Tear down names the uncommitted and unpushed work before it starts", async () => {
	show(item({ state: "done" }), { run: { ...withApp, state: "finished" } });
	expect(tearDown()).toBeNull();
	pollBrings(idleWorktree);
	loaded = () =>
		Response.json({
			uncommitted: ["?? notes.md"],
			lost: ["5d6e7f8 on no branch"],
			commits: ["1a2b3c4 wip"],
		});
	fireEvent.click(tearDown() as HTMLElement);
	const confirm = within(confirmTearDown());
	const go = confirm.getByRole("button", { name: "Tear down" });
	expect(go).toHaveAttribute("aria-disabled", "true");
	expect(await confirm.findByText("?? notes.md")).toBeVisible();
	expect(confirm.getByText("5d6e7f8 on no branch")).toBeVisible();
	expect(confirm.getByText("1a2b3c4 wip")).toBeVisible();
	expect(confirm.getByText(/^The worktree is deleted/)).toBeVisible();
	expect(posted()).toEqual([]);

	loaded = () => Response.json({ error: "all busy" }, { status: 409 });
	fireEvent.click(go);
	expect(await screen.findByRole("alert")).toHaveTextContent("all busy");
	expect(posted()).toEqual([["/api/projects/1/work-items/7/teardown", {}]]);

	pollBrings({ worktrees: { "7": { ...idle, tearingDown: true } } });
	pollBrings(idleWorktree);
	expect(screen.queryByRole("alert")).toBeNull();
});

test("a work item that someone else took stays readable and offers nothing but Tear down", async () => {
	const stopped: Run = { ...withApp, state: "stopped" };
	show(item({ state: "working", owner: "mine" }), { run: stopped });
	pollBrings(idleWorktree);
	openTranscriptTab();
	expect(screen.getByRole("button", { name: SETUP })).toBeVisible();
	expect(deleteTranscripts()).toBeVisible();

	pollBrings({ workItems: [item({ state: "working", owner: "other" })] });

	expect(await screen.findByRole("log")).toBeVisible();
	for (const name of [SETUP, DELETE_TRANSCRIPTS, "Start work", "Move to…"])
		expect(screen.queryByRole("button", { name })).toBeNull();
	expect(screen.queryByRole("textbox", { name: "Feedback" })).toBeNull();
	expect(tearDown()).toBeEnabled();
	expect(tearDown()).not.toHaveAttribute("aria-disabled", "true");
});

test("a paused run on a work item that someone else took offers only Stop", () => {
	const paused: Run = { ...withApp, state: "paused" };
	show(item({ state: "working", owner: "mine" }), { run: paused });
	openTranscriptTab();
	expect(screen.getByRole("button", { name: "Retry stage" })).toBeVisible();

	pollBrings({ workItems: [item({ state: "working", owner: "other" })] });

	expect(screen.queryByRole("button", { name: "Retry stage" })).toBeNull();
	expect(screen.getByRole("button", { name: "Stop" })).toBeVisible();
});

test("Tear down still works when the check for unsaved work fails", async () => {
	show(item({ state: "done" }));
	pollBrings(idleWorktree);
	loaded = () => Response.json({ error: "no remote" }, { status: 502 });
	fireEvent.click(tearDown() as HTMLElement);
	const confirm = within(confirmTearDown());
	expect(await confirm.findByRole("alert")).toHaveTextContent("no remote");
	fireEvent.click(confirm.getByRole("button", { name: "Tear down" }));
	await waitFor(() => expect(posted()).toHaveLength(1));
});

test("Tear down waits for an unfinished run and for a teardown under way", () => {
	show(item({ state: "working" }), { run: { ...withApp, state: "paused" } });
	pollBrings(idleWorktree);
	expect(tearDown()).toHaveAttribute("aria-disabled", "true");
	const tornDown: Run = {
		...withApp,
		stage: "teardown",
		stages: [...withApp.stages, { stage: "teardown", agents: [9] }],
	};
	pollBrings({ worktrees: { "7": { tearingDown: true, waiting: true } } });
	expect(
		screen.getByRole("button", { name: "Teardown waits for a farmhand" }),
	).toHaveAttribute("aria-disabled", "true");
	pollBrings({
		runs: { "7": [tornDown] },
		worktrees: { "7": { ...idle, tearingDown: true } },
	});
	const busy = screen.getByRole("button", { name: "Tearing down…" });
	expect(busy).toHaveAttribute("aria-disabled", "true");
	openTranscriptTab();
	expect(screen.getByRole("button", { name: "teardown" })).toBeVisible();
	expect(screen.queryByRole("textbox", { name: "Feedback" })).toBeNull();
});

test("the pane gets the focus when its worktree is gone under the open Tear down confirm", async () => {
	show(item({ state: "done" }));
	pollBrings(idleWorktree);
	loaded = () => Response.json({ uncommitted: [], lost: [], commits: [] });
	act(() => tearDown()?.focus());
	fireEvent.click(tearDown() as HTMLElement);
	const confirm = confirmTearDown();
	await waitFor(() => expect(confirm).toContainElement(focused()));
	pollBrings({ worktrees: {} });
	expect(confirm).not.toBeInTheDocument();
	await act(async () => {});
	expect(tearDown()).toBeNull();
	expect(pane()).toContainElement(focused());
});

test("the header says which projects an unasked teardown waits for", () => {
	show(item({ state: "done" }));
	pollBrings({ worktrees: { "7": { ...idle, waitsFor: ["Web", "Docs"] } } });
	const chip = within(pane()).getByText(
		"Teardown waits for the first good poll of Web, Docs",
	);
	expect(chip).toHaveRole("status");
	expect(tearDown()).toBeEnabled();
	pollBrings(idleWorktree);
	expect(within(pane()).queryByText(/first good poll/)).toBeNull();
});

const DELETE_TRANSCRIPTS = "Delete transcripts";
const deleteTranscripts = () =>
	screen.getByRole("button", { name: DELETE_TRANSCRIPTS });
const confirmDelete = () =>
	screen.findByRole("dialog", { name: "Delete the transcripts of #7?" });

test("Delete transcripts names the runs and megabytes first, and the pane then says they are deleted", async () => {
	const older: Run = { ...running, id: 2, state: "stopped" };
	show(item({ state: "done" }), {
		run: { ...running, state: "finished" },
		older: [older],
	});
	openTranscriptTab();
	await screen.findByRole("log");
	let gone = false;
	loaded = (url) => {
		if (url.endsWith("/delete-transcripts")) gone = true;
		else if (url.startsWith("/api/agents/") && gone)
			return Response.json({ error: "transcript deleted" }, { status: 410 });
		return Response.json({ runs: 2, bytes: 3_449_000 });
	};
	deleteTranscripts().focus();
	fireEvent.click(deleteTranscripts());

	const confirm = await confirmDelete();
	expect(
		await within(confirm).findByText("2 runs, 3.4 MB of transcripts"),
	).toBeVisible();
	await waitFor(() => expect(confirm).toContainElement(focused()));
	fireEvent.keyDown(focused(), { key: "Escape" });
	await waitFor(() => expect(confirm).not.toBeInTheDocument());
	await waitFor(() => expect(deleteTranscripts()).toHaveFocus());
	expect(pane()).toBeVisible();
	expect(posted()).toEqual([]);

	fireEvent.click(deleteTranscripts());
	const again = within(await confirmDelete());
	await again.findByText("2 runs, 3.4 MB of transcripts");
	fireEvent.click(again.getByRole("button", { name: "Delete" }));
	expect(await screen.findByText("transcript deleted")).toBeVisible();
	expect(posted()).toEqual([
		["/api/projects/1/work-items/7/delete-transcripts", {}],
	]);
	const runs = [{ ...running, state: "finished" as const }, older];
	pollBrings({ runs: { "7": runs } });
	const headers = screen.getAllByRole("button", { name: /FINISHED|STOPPED/ });
	expect(headers).toHaveLength(2);
	expect(headers[0]).not.toHaveTextContent("last event");
});

test("the pane keeps the focus when its item goes to somebody else under the open confirm", async () => {
	const done = item({ state: "done" });
	show(done, { run: { ...running, state: "finished" } });
	openTranscriptTab();
	fireEvent.click(deleteTranscripts());
	const confirm = await confirmDelete();
	await waitFor(() => expect(confirm).toContainElement(focused()));
	pollBrings({ workItems: [{ ...done, owner: "other" }] });
	await waitFor(() => expect(confirm).not.toBeInTheDocument());
	await act(async () => {});
	expect(pane()).toContainElement(focused());
});

const checked: Run = {
	...running,
	state: "finished",
	stage: "summary",
	stages: [
		{ stage: "final-browser-check", agents: [5] },
		{ stage: "summary", agents: [6] },
	],
	browserChecks: true,
};
const checkEnds = (outcome: object): LoggedEvent[] => [
	start,
	{
		line: 1,
		event: {
			type: "stage-end",
			outcome: { status: "done", summary: "All hold.", ...outcome },
		},
	},
];
const openFinalCheck = async () => {
	openTranscriptTab();
	fireEvent.click(screen.getByRole("button", { name: "final-browser-check" }));
	return screen.findByRole("log");
};
const player = () => screen.queryByLabelText("Clip of the final browser check");

test("the clip plays above the transcript of its stage, and a snapshot leaves it alone", async () => {
	transcriptOf(checkEnds({ clip: "walk.webm" }));
	show(item({ state: "drafted" }), { run: checked });
	const log = await openFinalCheck();

	const video = player() as HTMLVideoElement;
	expect(video.compareDocumentPosition(log)).toBe(
		Node.DOCUMENT_POSITION_FOLLOWING,
	);
	expect(video).toHaveAttribute("src", "/api/agents/5/clip");
	expect(video).toHaveAttribute("controls");
	expect(video).toHaveAttribute("preload", "metadata");
	expect(video).not.toHaveAttribute("autoplay");

	pollBrings({ runs: { "7": [{ ...checked }] } });
	await act(loadTranscript);
	expect(player()).toBe(video);

	fireEvent.click(screen.getByRole("button", { name: "summary" }));
	await screen.findByRole("log");
	expect(player()).toBeNull();
});

test("a final browser check without a clip has no player", async () => {
	transcriptOf(checkEnds({ clipFailed: "the agent named no clip" }));
	show(item({ state: "drafted" }), { run: checked });
	await openFinalCheck();
	expect(player()).toBeNull();
});

test("the player goes with the transcripts, and the run stays listed", async () => {
	transcriptOf(checkEnds({ clip: "walk.webm" }));
	show(item({ state: "done" }), { run: checked });
	await openFinalCheck();
	expect(player()).toBeVisible();

	loaded = (url) =>
		url.startsWith("/api/agents/")
			? Response.json({ error: "transcript deleted" }, { status: 410 })
			: Response.json({ runs: 1, bytes: 3_449_000 });
	fireEvent.click(deleteTranscripts());
	const confirm = within(await confirmDelete());
	fireEvent.click(await confirm.findByRole("button", { name: "Delete" }));

	expect(await screen.findByText("transcript deleted")).toBeVisible();
	expect(player()).toBeNull();
	expect(screen.getByRole("button", { name: /FINISHED/ })).toBeVisible();
});

test("Delete transcripts waits for every run, and shows why the factory refused", async () => {
	show(item(), {
		run: { ...running, state: "stopped" },
		older: [{ ...running, id: 2, state: "paused" }],
	});
	openTranscriptTab();
	expect(deleteTranscripts()).toHaveAttribute("aria-disabled", "true");
	pollBrings({ runs: { "7": [{ ...running, state: "stopped" }] } });
	loaded = () => Response.json({ error: "being set up" }, { status: 409 });
	fireEvent.click(deleteTranscripts());
	const confirm = within(await confirmDelete());
	expect(await confirm.findByRole("alert")).toHaveTextContent("being set up");
	fireEvent.click(confirm.getByRole("button", { name: "Delete" }));
	await waitFor(() => expect(screen.queryAllByRole("dialog")).toHaveLength(1));
	expect(await screen.findByRole("alert")).toHaveTextContent("being set up");

	fireEvent.click(deleteTranscripts());
	await confirmDelete();
	becomes("running");
	expect(screen.queryAllByRole("dialog")).toHaveLength(1);

	pollBrings({ runs: {} });
	expect(screen.queryByRole("button", { name: DELETE_TRANSCRIPTS })).toBeNull();
});

test("a stage's chip shows its transcript until the current stage's chip follows the run again", async () => {
	show(item({ state: "working" }), { run: working });
	openTranscriptTab();
	const log = () => screen.getByRole("log");
	const chip = (name: string) => screen.getByRole("button", { name });
	await waitFor(() => expect(log()).toHaveTextContent("implement started"));

	fireEvent.click(chip("verify"));
	await waitFor(() => expect(log()).toHaveTextContent("verify started"));
	expect(fetchMock).toHaveBeenLastCalledWith(
		"/api/agents/4/transcript",
		undefined,
	);
	expect(chip("verify")).toHaveAttribute("aria-pressed", "true");
	expect(chip("implement")).toHaveAttribute("aria-pressed", "false");

	const simplify: Run = {
		...working,
		stage: "simplify",
		stages: [...working.stages, { stage: "simplify", agents: [6] }],
	};
	pollBrings({ runs: { "7": [simplify] } });
	expect(log()).toHaveTextContent("verify started");

	fireEvent.click(chip("simplify"));
	await waitFor(() => expect(log()).toHaveTextContent("simplify started"));
	pollBrings({
		runs: {
			"7": [
				{
					...simplify,
					stage: "draft-pr",
					stages: [...simplify.stages, { stage: "draft-pr", agents: [8] }],
				},
			],
		},
	});
	await waitFor(() => expect(log()).toHaveTextContent("draft-pr started"));
	expect(chip("draft-pr")).toHaveAttribute("aria-pressed", "true");
});

test("a run with reviewers has a chip for Review, Judge and Fix too", () => {
	show(item({ state: "working" }), { run: reviewing });
	openTranscriptTab();
	const bar = screen.getByRole("group", { name: "Run" });
	const chips = [...bar.querySelectorAll(".chip")].map((c) => c.textContent);
	expect(chips).toEqual([
		"verify",
		"implement",
		"simplify",
		"review",
		"judge",
		"fix",
		"draft-pr",
		"summary",
	]);
	expect(screen.queryByRole("button", { name: "Interrupt now" })).toBeNull();

	pollBrings({ runs: { "7": [{ ...reviewing, stage: "judge" }] } });
	expect(screen.queryByRole("button", { name: "Interrupt now" })).toBeNull();
	pollBrings({ runs: { "7": [{ ...reviewing, stage: "fix" }] } });
	expect(screen.getByRole("button", { name: "Interrupt now" })).toBeVisible();
});

const names = () => {
	const bar = screen.getByRole("group", { name: "Run" });
	return [...bar.querySelectorAll(".chip")].map((c) => c.textContent);
};

test("a run with browser checks has their two chips, with and without reviewers", () => {
	show(item({ state: "working" }), {
		run: { ...reviewing, browserChecks: true },
	});
	openTranscriptTab();
	expect(names()).toEqual([
		"verify",
		"implement",
		"browser-check",
		"simplify",
		"review",
		"judge",
		"fix",
		"final-browser-check",
		"draft-pr",
		"summary",
	]);

	pollBrings({ runs: { "7": [{ ...working, browserChecks: true }] } });
	expect(names()).toEqual([
		"verify",
		"implement",
		"browser-check",
		"simplify",
		"final-browser-check",
		"draft-pr",
		"summary",
	]);
});

test("a rework run has the chips of its own stages", () => {
	const reworking: Run = {
		...running,
		stage: "rework",
		stages: [
			{ stage: "setup", agents: [4] },
			{ stage: "rework", agents: [5] },
		],
		reviewers: 1,
		browserChecks: true,
		rework: true,
	};
	show(item({ state: "drafted" }), { run: reworking });
	openTranscriptTab();
	expect(names()).toEqual([
		"setup",
		"rework",
		"review",
		"judge",
		"fix",
		"final-browser-check",
		"push",
		"summary",
	]);

	const small: Run = {
		...reworking,
		stage: "push",
		stages: [
			{ stage: "rework", agents: [5] },
			{ stage: "push", agents: [6] },
		],
		reviewers: 0,
		browserChecks: false,
	};
	pollBrings({ runs: { "7": [small] } });
	expect(names()).toEqual(["rework", "push", "summary"]);
	expect(screen.getByRole("button", { name: "push" })).toHaveAttribute(
		"aria-current",
		"step",
	);
});

test("a stage with several agents shows the one that is picked, also after a Resume", async () => {
	show(item({ state: "working" }), { run: reviewing });
	openTranscriptTab();
	const shows = (agent: number) =>
		waitFor(() =>
			expect(transcriptReads().at(-1)).toBe(`/api/agents/${agent}/transcript`),
		);
	const picked = () =>
		within(screen.getByRole("group", { name: "Reviewers" }))
			.getAllByRole("button")
			.map((button) => [button.textContent, button.ariaPressed]);
	await shows(7);
	expect(picked()).toEqual([
		["Reviewer 1", "true"],
		["Reviewer 2", "false"],
		["Reviewer 3", "false"],
	]);

	fireEvent.click(screen.getByRole("button", { name: "Reviewer 3" }));
	await shows(9);
	expect(picked()[2]).toEqual(["Reviewer 3", "true"]);

	const stages: Run["stages"] = [
		...working.stages,
		{ stage: "review", agents: [7, 10, 11] },
	];
	pollBrings({ runs: { "7": [{ ...reviewing, stages }] } });
	await shows(11);

	fireEvent.click(screen.getByRole("button", { name: "implement" }));
	await shows(5);
	expect(screen.queryByRole("group", { name: "Reviewers" })).toBeNull();
});

test("a chip of a closed run opens it at that stage", async () => {
	const old: Run = {
		...working,
		id: 2,
		state: "stopped",
		stages: [
			{ stage: "verify", agents: [1] },
			{ stage: "implement", agents: [2] },
		],
	};
	show(item(), { run: running, older: [old] });
	openTranscriptTab();
	const verify = screen.getByRole("button", { name: "verify" });
	expect(verify).toHaveAttribute("aria-pressed", "false");
	fireEvent.click(verify);
	await waitFor(() =>
		expect(screen.getByRole("log")).toHaveTextContent("verify started"),
	);
	expect(screen.getByRole("button", { name: /STOPPED/ })).toHaveAttribute(
		"aria-expanded",
		"true",
	);
});

test("Start work asks for the run settings first, and Escape leaves the pane open", async () => {
	show(item({ state: "working", owner: "mine" }));
	const start = screen.getByRole("button", { name: "Start work" });
	act(() => start.focus());
	fireEvent.click(start);
	const ask = screen.getByRole("dialog", { name: "Start work on #7" });
	await waitFor(() =>
		expect(ask).toContainElement(document.activeElement as HTMLElement),
	);

	fireEvent.keyDown(document.activeElement as HTMLElement, { key: "Escape" });

	expect(ask).not.toBeInTheDocument();
	expect(pane()).toBeVisible();
	await waitFor(() => expect(start).toHaveFocus());
	expect(posted()).toEqual([]);
});

test("the pane gets the focus back from a Start work dialog whose item is gone", async () => {
	show(item({ state: "working", owner: "mine" }));
	const start = screen.getByRole("button", { name: "Start work" });
	act(() => start.focus());
	fireEvent.click(start);
	const ask = screen.getByRole("dialog", { name: "Start work on #7" });
	await waitFor(() => expect(ask).toContainElement(focused()));
	pollBrings({ workItems: [] });
	fireEvent.keyDown(focused(), { key: "Escape" });
	expect(ask).not.toBeInTheDocument();
	await act(async () => {});
	expect(screen.getByRole("dialog", { name: "#7" })).toContainElement(
		focused(),
	);
});

test("a Working item with no agent offers Start work, and a failed start shows why", async () => {
	const idle = item({ state: "working", owner: "mine" });
	let answer = (_: Response) => {};
	loaded = () => new Promise((resolve) => (answer = resolve));
	show(idle);
	const start = () => screen.queryByRole("button", { name: "Start work" });
	act(() => start()?.focus());
	fireEvent.click(start() as HTMLElement);
	await choose("Reviewers", "2");
	fireEvent.click(screen.getByRole("button", { name: "Start run" }));
	expect(posted()).toEqual([
		["/api/projects/1/work-items/7/work", { ...runSettings, reviewerCount: 2 }],
	]);
	await waitFor(() => expect(start()).toHaveFocus());
	pollBrings({ workItems: [{ ...idle, pending: true }] });
	expect(start()).toBeNull();
	expect(pane()).toHaveFocus();
	await act(async () =>
		answer(Response.json({ error: "gh: HTTP 502" }, { status: 502 })),
	);
	pollBrings({ workItems: [idle] });
	expect(screen.getByRole("alert")).toHaveTextContent("gh: HTTP 502");
	expect(start()).toBeEnabled();
});

test("a start that fails after the pane is closed shows its error on the farm", async () => {
	let answer = (_: Response) => {};
	loaded = () => new Promise((resolve) => (answer = resolve));
	show(item({ state: "working", owner: "mine" }));
	fireEvent.click(screen.getByRole("button", { name: "Start work" }));
	fireEvent.click(screen.getByRole("button", { name: "Start run" }));
	fireEvent.click(screen.getByRole("button", { name: "Close" }));
	expect(screen.queryByRole("dialog")).toBeNull();
	await act(async () =>
		answer(Response.json({ error: "gh: HTTP 502" }, { status: 502 })),
	);
	expect(screen.getByRole("alert")).toHaveTextContent(
		"Start work failed. #7: gh: HTTP 502",
	);
});

test.each([
	["Start work", "working"],
	["Move", "ready-for-agent"],
	["Plant", "ready-for-agent"],
] as const)("a failed %s shows only in its project", async (what, state) => {
	let answer = (_: Response) => {};
	loaded = () => new Promise((resolve) => (answer = resolve));
	const seven = item({ state, owner: "mine" });
	show(seven, what === "Plant" ? { path: "/projects/1" } : {});
	useFarm.setState(({ farm }) => {
		const polls = { ...farm.polls, "2": farm.polls["1"] };
		return { farm: { ...farm, projects: [widgets, gadgets], polls } };
	});
	const press = (name: string | RegExp) =>
		fireEvent.click(screen.getAllByRole("button", { name })[0]);
	if (what === "Move") {
		fireEvent.click(screen.getByRole("button", { name: "Move to… #7" }));
		fireEvent.click(await screen.findByRole("menuitem", { name: "New" }));
	} else {
		if (what === "Plant") press("Seed bag · 1");
		press(what === "Plant" ? /^Plant.* #7$/ : what);
		press("Start run");
	}
	act(() => navigate("/projects/2/work-items/7"));
	await act(async () =>
		answer(Response.json({ error: "gh: HTTP 502" }, { status: 502 })),
	);
	expect(screen.queryByRole("alert")).toBeNull();
	act(() => navigate("/projects/2"));
	expect(screen.queryByRole("alert")).toBeNull();
	act(() => navigate("/projects/1"));
	expect(screen.getByRole("alert")).toHaveTextContent(
		`${what} failed. #7: gh: HTTP 502`,
	);
});

test.each([
	["Start work", "working"],
	["Plant", "ready-for-agent"],
	["Move", "ready-for-agent"],
] as const)("a new run ends the error of a start: %s", async (what, state) => {
	loaded = () => Promise.reject(new Error("The factory has ended"));
	const earlier: Run = { ...running, state: "finished" };
	const plant = what === "Plant";
	show(item({ state, owner: "mine" }), {
		run: earlier,
		path: plant ? "/projects/1" : undefined,
	});
	const press = (name: string | RegExp) =>
		fireEvent.click(screen.getAllByRole("button", { name })[0]);
	if (what === "Move") {
		press("Move to… #7");
		fireEvent.click(await screen.findByRole("menuitem", { name: "New" }));
	} else {
		if (plant) press("Seed bag · 1");
		press(plant ? /^Plant.* #7$/ : what);
		press("Start run");
	}
	const says = `${what} failed. #7: Could not reach the factory.`;
	expect(await screen.findByText(says)).toBeVisible();
	pollBrings({ runs: { "7": [{ ...earlier, lastEventAt: 9 }] } });
	expect(screen.getByText(says)).toBeVisible();

	const taken: Run = { ...running, id: earlier.id + 1 };
	pollBrings({ runs: { "7": [taken, earlier] } });
	expect(screen.queryAllByText(says)).toHaveLength(what === "Move" ? 1 : 0);
	pollBrings({ runs: { "7": [earlier] } });
	expect(screen.queryAllByText(says)).toHaveLength(what === "Move" ? 1 : 0);
});

test.each([
	{ agentActive: true },
	{ owner: "other" },
	{ state: "drafted" },
] as const)("a work item with %o offers no Start work", (changes) => {
	show(item({ state: "working", owner: "mine", ...changes }));
	expect(screen.queryByRole("button", { name: "Start work" })).toBeNull();
});

const REWORK = "/api/projects/1/work-items/7/rework";
const reviewed = item({
	state: "drafted",
	owner: "mine",
	unresolvedThreads: 1,
});
const leaks = {
	run: 2,
	number: 3,
	title: "The pump leaks",
	file: "src/pump.ts",
	line: 4,
	body: "Close it, **always**.<img src=x onerror=alert(1)>",
	score: 60,
	verdict: "confirmed",
	reason: "It leaks only at night.",
};
const slow = {
	id: "a",
	url: "https://github.com/acme/widgets/pull/9#discussion_a",
	file: null,
	line: null,
	comments: [
		{ author: "someone", body: "Too `slow`." },
		{ author: "ghost", body: "Still." },
	],
	addressed: true,
};
const fixButton = () => screen.queryByRole("button", { name: "Fix" });
const fixDialog = () => screen.getByRole("dialog", { name: "Fix #7" });
const inFix = () => within(fixDialog());
const row = (name: string) => within(inFix().getByRole("group", { name }));
const leaksRow = () => row("The pump leaks");
const slowRow = () => row("Thread on the pull request");
const typeIn = (box: HTMLElement, value: string) =>
	fireEvent.change(box, { target: { value } });
function reworkAnswers(list: object, start = { status: 200, body: {} }) {
	loaded = (_, init) =>
		init?.method === "POST"
			? Response.json(start.body, { status: start.status })
			: Response.json(list);
}
async function openFix() {
	const button = fixButton() as HTMLElement;
	act(() => button.focus());
	fireEvent.click(button);
	await waitFor(() =>
		expect(inFix().queryByText("Reading what is left to fix…")).toBeNull(),
	);
}

test.each([
	[{}, true],
	[{ state: "ready-for-merge", unresolvedThreads: 0 }, true],
	[{ unresolvedThreads: null }, false],
	[{ state: "working" }, false],
	[{ agentActive: true }, false],
	[{ pending: true }, false],
	[{ owner: "other" }, false],
] as const)("a drafted work item with %o offers Fix: %s", (changes, offers) => {
	show({ ...reviewed, ...changes });
	expect(fixButton() !== null).toBe(offers);
});

test("the Fix dialog lists findings and threads, and sends the picked ones", async () => {
	reworkAnswers({ findings: [leaks], threads: [slow] });
	show(reviewed);
	useFarm.setState({
		farm: {
			...useFarm.getState().farm,
			projects: [
				{
					...widgets,
					instructionFiles: ["AGENTS.md"],
					workingDirectories: ["apps/web", "apps/api"],
					defaultWorkingDirectory: "apps/web",
				},
			],
		},
	});
	const button = fixButton();
	await openFix();
	await waitFor(() => expect(fixDialog()).toHaveFocus());

	expect(fixDialog()).toHaveTextContent("src/pump.ts:4 · 60 confirmed · run 2");
	expect(leaksRow().getByText("always").tagName).toBe("STRONG");
	expect(fixDialog().querySelector("img")).toBeNull();
	expect(leaksRow().getByText(/It leaks only at night/)).toBeVisible();
	expect(slowRow().getByText("addressed")).toBeVisible();
	expect(slowRow().getByText("someone")).toBeVisible();
	expect(slowRow().getByText("Still.")).toBeVisible();
	expect(slowRow().getByRole("link", { name: /tracker/ })).toHaveAttribute(
		"href",
		slow.url,
	);
	expect(leaksRow().queryByText("addressed")).toBeNull();
	expect(
		inFix().getByRole("combobox", { name: "Reviewers" }),
	).toHaveTextContent("1");
	expect(
		inFix().getByRole("checkbox", { name: "AGENTS.md" }),
	).not.toBeChecked();
	expect(inFix().getByRole("combobox", { name: "Start in" })).toHaveTextContent(
		"apps/web",
	);
	fireEvent.click(inFix().getByRole("checkbox", { name: "Add apps/api" }));

	const fix = inFix().getByRole("button", { name: "Fix" });
	expect(fix).toHaveAttribute("aria-disabled", "true");
	fireEvent.click(fix);
	expect(leaksRow().queryByRole("textbox")).toBeNull();
	fireEvent.click(leaksRow().getByRole("checkbox", { name: "The pump leaks" }));
	typeIn(leaksRow().getByRole("textbox"), "Close it at the end.");
	fireEvent.click(leaksRow().getByRole("checkbox", { name: "Details" }));
	expect(fix).not.toHaveAttribute("aria-disabled", "true");
	fireEvent.click(fix);

	await waitFor(() =>
		expect(screen.queryByRole("dialog", { name: "Fix #7" })).toBeNull(),
	);
	expect(button).toHaveFocus();
	const picked = {
		finding: { run: 2, number: 3 },
		instruction: "Close it at the end.",
		details: true,
	};
	const settings = {
		...runSettings,
		reviewerCount: 1,
		startDirectory: "apps/web",
		addedDirectories: ["apps/api"],
	};
	expect(posted()).toEqual([
		[REWORK, { settings, rows: [picked], instructions: "" }],
	]);
});

test("what the dev typed outlives a poll and a refused start, which reads the list again", async () => {
	const why = "A picked row is no longer in the list";
	const refused = { status: 409, body: { error: why } };
	reworkAnswers({ findings: [leaks], threads: [slow] }, refused);
	show(reviewed);
	await openFix();
	fireEvent.click(leaksRow().getByRole("checkbox"));
	fireEvent.click(slowRow().getByRole("checkbox"));
	typeIn(slowRow().getByRole("textbox"), "Cache it.");
	const all = inFix().getByRole("textbox", { name: /anything else/i });
	typeIn(all, "Keep it small.");

	pollBrings({ workItems: [{ ...reviewed, pending: true }] });
	const actions = document.querySelector(".pane-actions");
	expect(actions).not.toHaveTextContent("Fix");
	expect(all).toHaveValue("Keep it small.");
	expect(slowRow().getByRole("textbox")).toHaveValue("Cache it.");

	reworkAnswers({ findings: [], threads: [slow] }, refused);
	fireEvent.click(inFix().getByRole("button", { name: "Fix" }));

	expect(await inFix().findByRole("alert")).toHaveTextContent(why);
	expect(inFix().queryByRole("group", { name: "The pump leaks" })).toBeNull();
	expect(all).toHaveValue("Keep it small.");
	expect(slowRow().getByRole("textbox")).toHaveValue("Cache it.");

	reworkAnswers({ findings: [], threads: [] });
	fireEvent.click(inFix().getByRole("button", { name: "Fix" }));
	await waitFor(() =>
		expect(screen.queryByRole("dialog", { name: "Fix #7" })).toBeNull(),
	);
	expect(pane()).toContainElement(focused());
	const thread = { thread: { id: "a" }, instruction: "Cache it." };
	expect(posted().at(-1)?.[1]).toMatchObject({
		rows: [{ ...thread, details: false }],
		instructions: "Keep it small.",
	});
});

test("with nothing left to fix, instructions alone start a rework run", async () => {
	reworkAnswers({ findings: [], threads: [] });
	show(reviewed);
	await openFix();
	expect(fixDialog()).toHaveTextContent("Nothing is left to fix");
	const all = inFix().getByRole("textbox");
	const fix = inFix().getByRole("button", { name: "Fix" });
	typeIn(all, "  ");
	expect(fix).toHaveAttribute("aria-disabled", "true");
	typeIn(all, "Rename the pump.");
	fireEvent.click(fix);
	await waitFor(() => expect(posted()).toHaveLength(1));
	expect(posted()[0][1]).toMatchObject({
		rows: [],
		instructions: "Rename the pump.",
	});
});

test("the Fix dialog says that it reads the list, and why a read failed", async () => {
	let answer = (_: Response) => {};
	loaded = () => new Promise((resolve) => (answer = resolve));
	show(reviewed);
	fireEvent.click(fixButton() as HTMLElement);
	expect(inFix().getByRole("status")).toHaveTextContent(
		"Reading what is left to fix…",
	);
	await act(async () =>
		answer(Response.json({ error: "#7 is not on the board" }, { status: 404 })),
	);
	expect(inFix().getByRole("alert")).toHaveTextContent(
		"Could not read what is left to fix. #7 is not on the board",
	);
	expect(inFix().getByRole("status")).toBeEmptyDOMElement();
});

const comment = (body: string, changes: object = {}) => ({
	author: "someone",
	body,
	format: "markdown",
	url: `${url}#issuecomment-1`,
	...changes,
});
const discussion = (id: string, changes: object = {}) => ({
	id,
	url: `https://github.com/acme/widgets/pull/9#discussion_${id}`,
	file: "src/farewell.ts",
	line: 9,
	comments: [{ author: "someone", body: `Look at **${id}**.` }],
	resolved: false,
	unread: 0,
	...changes,
});
const pullRequest = (number: number, part: object) => ({
	url: `https://github.com/acme/widgets/pull/${number}`,
	...part,
});
const reads = () =>
	fetchMock.mock.calls.filter(([url]) => url.endsWith("/threads"));
const threadsTab = () => screen.getByRole("tab", { name: "Threads" });
const threadsPanel = () => screen.getByRole("tabpanel", { name: "Threads" });
/** Each read of the tab waits for `answers`, in the order they were asked. */
function holdThreads() {
	const answers: ((body: object) => Promise<void>)[] = [];
	loaded = (url) =>
		url.endsWith("/threads")
			? new Promise((resolve) => {
					answers.push((body) => act(async () => resolve(Response.json(body))));
				})
			: Response.json({});
	return answers;
}

test("the Threads tab reads the comments and threads when it opens, and never with a poll", async () => {
	fetchMock.mockClear();
	const answers = holdThreads();
	show(item());
	expect(reads()).toEqual([]);

	fireEvent.click(threadsTab());

	expect(within(threadsPanel()).getByRole("status")).toHaveTextContent(
		"Reading the comments and threads…",
	);
	await answers[0]({
		comments: {
			read: [
				comment("It says **hi**."),
				comment("<p>From <i>Azure</i></p>", { author: "ada", format: "html" }),
			],
		},
		pullRequests: [
			pullRequest(9, {
				read: [
					discussion("a", { resolved: true }),
					discussion("b", { file: null, line: null, unread: 1 }),
				],
			}),
		],
	});

	const panel = within(threadsPanel());
	expect(panel.getByRole("status")).toBeEmptyDOMElement();
	const comments = panel.getByRole("region", {
		name: "Work item comments · 2",
	});
	expect(within(comments).getByText("hi").tagName).toBe("STRONG");
	expect(within(comments).getByText("Azure").tagName).toBe("I");
	const threads = panel.getByRole("region", {
		name: "Review threads of #9 · 2",
	});
	const [resolved, open] = within(threads).getAllByRole("listitem");
	expect(resolved).toHaveTextContent("src/farewell.ts:9");
	expect(resolved).toHaveTextContent("resolved");
	expect(
		within(resolved).getByRole("link", { name: "Open it in the tracker" }),
	).toHaveAttribute("href", discussion("a").url);
	expect(open).toHaveTextContent("the pull request");
	expect(open).not.toHaveTextContent("resolved");
	expect(open).toHaveTextContent("1 more comment is in the tracker only.");
	// It is read-only.
	expect(panel.queryAllByRole("button")).toEqual([]);
	expect(panel.queryAllByRole("textbox")).toEqual([]);

	pollBrings({ workItems: [item({ title: "Add a farewell", body: "New" })] });
	expect(reads()).toHaveLength(1);
	fireEvent.click(screen.getByRole("tab", { name: "Overview" }));
	fireEvent.click(threadsTab());
	expect(reads()).toHaveLength(2);
});

test("a part of the Threads tab that failed hides no other part", async () => {
	const answers = holdThreads();
	show(item());
	fireEvent.click(threadsTab());
	await answers[0]({
		comments: { error: "gh: HTTP 502" },
		pullRequests: [
			pullRequest(9, { read: [discussion("a")] }),
			pullRequest(5, { error: "no access" }),
		],
	});

	const panel = within(threadsPanel());
	expect(
		panel.getByRole("region", { name: "Work item comments" }),
	).toHaveTextContent("Could not read this part. gh: HTTP 502");
	expect(
		panel.getByRole("region", { name: "Review threads of #9 · 1" }),
	).toHaveTextContent("Look at a.");
	expect(
		panel.getByRole("region", { name: "Review threads of #5" }),
	).toHaveTextContent("Could not read this part. no access");
});

test("the Threads tab says when it is empty or failed, and Refresh reads it again", async () => {
	loaded = () =>
		Response.json({ error: "#7 is not on the board" }, { status: 404 });
	show(item());
	fireEvent.click(threadsTab());
	expect(await within(threadsPanel()).findByRole("alert")).toHaveTextContent(
		"Could not read the comments and threads. #7 is not on the board",
	);

	loaded = () =>
		Response.json({
			comments: { read: [] },
			pullRequests: [pullRequest(9, { read: [] })],
		});
	fireEvent.click(screen.getByRole("button", { name: "Refresh" }));

	await waitFor(() =>
		expect(within(threadsPanel()).getByRole("status")).toHaveTextContent(
			"The work item has no comments and its pull requests have no review threads.",
		),
	);
	expect(within(threadsPanel()).queryByRole("alert")).toBeNull();
});

test("the Threads tab drops an answer that comes after a Refresh or for another work item", async () => {
	const answers = holdThreads();
	const says = (body: string) => ({
		comments: { read: [comment(body)] },
		pullRequests: [],
	});
	show(item());
	pollBrings({
		workItems: [item(), item({ number: 8, title: "Add a greeting" })],
	});
	fireEvent.click(threadsTab());
	fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
	await waitFor(() => expect(answers).toHaveLength(2));

	await answers[1](says("Newer"));
	await answers[0](says("Older"));
	expect(threadsPanel()).toHaveTextContent("Newer");
	expect(threadsPanel()).not.toHaveTextContent("Older");

	fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
	await waitFor(() => expect(answers).toHaveLength(3));
	act(() => useFarm.setState({ path: "/projects/1/work-items/8" }));
	expect(answers).toHaveLength(4);
	await answers[2](says("Of number 7"));
	expect(threadsPanel()).not.toHaveTextContent("Of number 7");
	await answers[3](says("Of number 8"));
	expect(threadsPanel()).toHaveTextContent("Of number 8");
});

test("comments and threads from strangers run nothing, load nothing and submit nothing", async () => {
	const nasty =
		'<img src="https://evil.example/x.png" onerror="alert(1)"><script>alert(1)</script><form action="https://evil.example"><button>Go</button></form><a href="javascript:alert(1)">bad</a> <a href="https://example.com">good</a>';
	const answers = holdThreads();
	show(item());
	fireEvent.click(threadsTab());
	await answers[0]({
		comments: { read: [comment(nasty), comment(nasty, { format: "html" })] },
		pullRequests: [
			pullRequest(9, {
				read: [
					discussion("a", { comments: [{ author: "<b>x</b>", body: nasty }] }),
				],
			}),
		],
	});

	const panel = threadsPanel();
	expect(panel.querySelectorAll("script, img, form, button")).toHaveLength(0);
	expect(panel.innerHTML).not.toMatch(/onerror|javascript:/);
	expect(panel).toHaveTextContent("<b>x</b>");
	const links = within(panel).getAllByRole("link", { name: "good" });
	expect(links).toHaveLength(3);
	for (const link of links) expect(link).toHaveAttribute("rel", "noopener");
});

test("the keyboard reaches the Threads tab from the other three", async () => {
	holdThreads();
	show(item());
	const tab = (name: string) => screen.getByRole("tab", { name });
	await waitFor(() => expect(pane()).toContainElement(focused()));
	act(() => tab("Overview").focus());
	const press = async (key: string, name: string) => {
		fireEvent.keyDown(focused(), { key });
		await waitFor(() => expect(tab(name)).toHaveFocus());
	};
	await press("End", "Threads");
	await press("ArrowRight", "Overview");
	await press("ArrowLeft", "Threads");
	await press("ArrowLeft", "Inbox (0)");
});

const relatedItem = (number: number, changes: object = {}) => ({
	number,
	url: `https://github.com/acme/widgets/issues/${number}`,
	title: `Title ${number}`,
	kind: null,
	state: "open",
	closed: false,
	...changes,
});
const relatedReads = () =>
	fetchMock.mock.calls.filter(([url]) => url.endsWith("/related"));
const overviewPanel = () => screen.getByRole("tabpanel", { name: "Overview" });
const relatedSection = () => screen.findByRole("region", { name: "Related" });

test("the Overview lists the related work items by kind, above the description", async () => {
	related = () =>
		Response.json([
			{
				kind: "Parent",
				items: [relatedItem(3, { kind: "Epic", title: "<b>Farm</b>" })],
				unread: 0,
			},
			{
				kind: "Sub-issues",
				items: [
					relatedItem(8),
					relatedItem(9, { state: "done", closed: true }),
				],
				unread: 249,
			},
			{
				kind: "Remote Related",
				items: [relatedItem(12, { title: null, state: null })],
				unread: 1,
			},
		]);
	show(item({ body: "Say goodbye." }));

	const section = await relatedSection();

	const inSection = within(section);
	expect(
		inSection.getAllByRole("heading").map((heading) => heading.textContent),
	).toEqual([
		"Related",
		"Parent · 1",
		"Sub-issues · 251",
		"Remote Related · 2",
	]);
	const [parent, open, closed, untitled] = inSection.getAllByRole("listitem");
	expect(parent).toHaveTextContent("#3 · Epic");
	expect(parent).toHaveTextContent("<b>Farm</b>");
	expect(open).toHaveTextContent("#8");
	expect(within(open).getByText("open")).not.toHaveClass("passed");
	expect(within(open).getByText("Title 8").tagName).not.toBe("S");
	expect(within(closed).getByText("done")).toHaveClass("passed");
	expect(within(closed).getByText("Title 9").tagName).toBe("S");
	expect(untitled).toHaveTextContent("#12");
	expect(
		within(untitled).getByRole("link", { name: "Open it in the tracker" }),
	).toHaveAttribute("href", relatedItem(12).url);
	expect(section).toHaveTextContent("249 more are in the tracker only.");
	expect(section).toHaveTextContent("1 more is in the tracker only.");
	const description = within(overviewPanel()).getByText("Say goodbye.");
	expect(section.compareDocumentPosition(description)).toBe(
		Node.DOCUMENT_POSITION_FOLLOWING,
	);
});

test("the Overview reads the related work items when it opens, and never with a poll", async () => {
	fetchMock.mockClear();
	let answer: (response: Response) => void = () => {};
	related = () => new Promise((resolve) => (answer = resolve));
	show(item({ body: "Say goodbye." }));

	expect(relatedReads()).toEqual([
		["/api/projects/1/work-items/7/related", undefined],
	]);
	expect(within(overviewPanel()).getByRole("status")).toHaveTextContent(
		"Reading the related work items…",
	);
	expect(overviewPanel()).toHaveTextContent("Say goodbye.");
	await act(async () => answer(Response.json([])));
	expect(within(overviewPanel()).queryByRole("status")).toBeNull();
	expect(screen.queryByRole("region", { name: "Related" })).toBeNull();

	pollBrings({ workItems: [item({ body: "New" })] });
	expect(relatedReads()).toHaveLength(1);
	openTranscriptTab();
	fireEvent.click(screen.getByRole("tab", { name: "Overview" }));
	expect(relatedReads()).toHaveLength(2);
});

test("a failed read of the related work items leaves the description, and Refresh reads them again", async () => {
	related = () => Response.json({ error: "gh: HTTP 502" }, { status: 502 });
	show(item({ body: "Say goodbye." }));
	expect(await relatedSection()).toHaveTextContent(
		"Could not read the related work items. gh: HTTP 502",
	);
	expect(overviewPanel()).toHaveTextContent("Say goodbye.");

	related = () =>
		Response.json([{ kind: "Parent", items: [relatedItem(3)], unread: 0 }]);
	fireEvent.click(screen.getByRole("button", { name: "Refresh" }));

	expect(await screen.findByText("Title 3")).toBeVisible();
	expect(within(overviewPanel()).queryByRole("alert")).toBeNull();
});

test("a related work item opens in the pane when the project shows it, else on the tracker", async () => {
	// Number 8 of another repository is another work item than the one that the project shows.
	const elsewhere = "https://github.com/acme/gadgets/issues/8";
	related = () =>
		Response.json([
			{
				kind: "Blocking",
				items: [
					relatedItem(8),
					relatedItem(8, { url: elsewhere, title: "Elsewhere" }),
				],
				unread: 0,
			},
		]);
	show(item());
	pollBrings({
		workItems: [item(), item({ number: 8, title: "Add a greeting" })],
	});

	const link = await screen.findByRole("link", { name: "Elsewhere" });
	expect(link).toHaveAttribute("href", elsewhere);
	expect(link).toHaveAttribute("target", "_blank");
	expect(link).toHaveAttribute("rel", "noopener");

	related = () => Response.json([]);
	fireEvent.click(screen.getByRole("button", { name: "Title 8" }));

	expect(location.pathname).toBe("/projects/1/work-items/8");
	const opened = screen.getByRole("dialog", { name: "Add a greeting" });
	await waitFor(() => expect(opened).toContainElement(focused()));
	history.back();
	await waitFor(() =>
		expect(location.pathname).toBe("/projects/1/work-items/7"),
	);
});

test("a running run offers Pause and Stop", async () => {
	show(item(), { run: running });
	openTranscriptTab();
	const bar = within(screen.getByRole("group", { name: "Run" }));
	expect(bar.queryByRole("button", { name: "Resume" })).toBeNull();
	expect(bar.queryByRole("textbox")).toBeNull();
	fireEvent.click(bar.getByRole("button", { name: "Pause" }));
	await act(async () => {});
	fireEvent.click(bar.getByRole("button", { name: "Stop" }));
	await act(async () => {});
	expect(posted()).toEqual([
		["/api/runs/3/pause", {}],
		["/api/runs/3/stop", {}],
	]);
});

test("a double click on Resume does not press the Pause that takes its place", async () => {
	show(item(), { run: pausedByDev });
	openTranscriptTab();
	const bar = within(screen.getByRole("group", { name: "Run" }));
	fireEvent.click(bar.getByRole("button", { name: "Resume" }), { detail: 1 });
	await act(async () => {});
	becomes("running");
	fireEvent.click(bar.getByRole("button", { name: "Pause" }), { detail: 2 });
	await act(async () => {});
	expect(posted()).toEqual([["/api/runs/3/retry", {}]]);
});

test("a run the dev paused offers Resume, and one that failed offers Retry stage", () => {
	show(item(), { run: pausedByDev });
	openTranscriptTab();
	const bar = within(screen.getByRole("group", { name: "Run" }));
	expect(bar.getByRole("button", { name: "Resume" })).toBeVisible();
	becomes("paused");
	expect(bar.queryByRole("button", { name: "Resume" })).toBeNull();
	expect(bar.getByRole("button", { name: "Retry stage" })).toBeVisible();
});

test("a run bar offers Continue in place of Retry stage when the run's Notice does", async () => {
	show(item(), { run: { ...working, state: "paused" } });
	const notice = (run: number, actions: NoticeEntry["actions"]) =>
		act(() => useFarm.setState({ inbox: [{ ...pausedNotice, run, actions }] }));
	openTranscriptTab();
	const bar = within(screen.getByRole("group", { name: "Run" }));
	for (const [run, actions] of [
		[3, ["retry", "stop"]],
		[2, ["continue", "stop"]],
	] as const) {
		notice(run, [...actions]);
		expect(bar.getByRole("button", { name: "Retry stage" })).toBeVisible();
		expect(bar.queryByRole("button", { name: "Continue" })).toBeNull();
	}

	notice(3, ["continue", "stop"]);
	expect(bar.queryByRole("button", { name: "Retry stage" })).toBeNull();
	expect(bar.getByRole("button", { name: "Stop" })).toBeVisible();
	fireEvent.click(bar.getByRole("button", { name: "Continue" }));
	await act(async () => {});
	expect(posted()).toEqual([["/api/runs/3/continue", {}]]);
});

test("a waiting run says so, offers Pause and Stop, and still takes feedback", async () => {
	show(item(), { run: { ...running, state: "waiting", feedback: ["Go."] } });
	openTranscriptTab();
	const bar = within(screen.getByRole("group", { name: "Run" }));
	expect(bar.getByText(/WAITING FOR A FARMHAND at triage/)).toBeVisible();
	expect(bar.queryByRole("textbox")).toBeNull();
	fireEvent.click(bar.getByRole("button", { name: "Pause" }));
	await act(async () => {});
	expect(posted()).toEqual([["/api/runs/3/pause", {}]]);
	expect(bar.getByRole("button", { name: "Stop" })).toBeVisible();
	expect(screen.getByRole("list")).toHaveAccessibleName(
		"Not read yet: it goes into the next prompt",
	);
	expect(screen.queryByRole("button", { name: "Interrupt now" })).toBeNull();
});

test("a Plant that waits offers only Un-plant", async () => {
	show(item(), { run: { ...running, state: "waiting", stages: [] } });
	openTranscriptTab();
	const bar = within(screen.getByRole("group", { name: "Run" }));
	expect(bar.queryByRole("button", { name: RUN_ACTION })).toBeNull();
	fireEvent.click(bar.getByRole("button", { name: "Un-plant" }));
	await act(async () => {});
	expect(posted()).toEqual([["/api/runs/3/stop", {}]]);
});

test("a rework run that waits for its first farmhand offers only Stop", async () => {
	const waiting = { ...running, stages: [], rework: true };
	show(item({ state: "drafted" }), {
		run: { ...waiting, stage: "rework", state: "waiting" },
	});
	openTranscriptTab();
	const bar = within(screen.getByRole("group", { name: "Run" }));
	const actions = bar.getAllByRole("button", { name: RUN_ACTION });
	expect(actions.map((button) => button.textContent)).toEqual(["Stop"]);
	expect(bar.queryByRole("button", { name: "Un-plant" })).toBeNull();
	fireEvent.click(actions[0]);
	await act(async () => {});
	expect(posted()).toEqual([["/api/runs/3/stop", {}]]);
});

test("a paused run takes a note that outlives a look at another tab", async () => {
	show(item(), { run: pausedByDev });
	openTranscriptTab();
	const bar = () => within(screen.getByRole("group", { name: "Run" }));
	expect(bar().queryByRole("button", { name: "Pause" })).toBeNull();
	fireEvent.change(bar().getByRole("textbox"), {
		target: { value: "Use S3." },
	});
	fireEvent.click(screen.getByRole("tab", { name: "Overview" }));
	openTranscriptTab();
	expect(bar().getByRole("textbox")).toHaveValue("Use S3.");
	fireEvent.click(bar().getByRole("button", { name: "Resume" }));
	await act(async () => {});
	expect(posted()).toEqual([["/api/runs/3/retry", { note: "Use S3." }]]);
	expect(bar().getByRole("textbox")).toHaveValue("");
});

test("the transcript tab has each run's own actions, and a note for the latest only", async () => {
	const old: Run = { ...pausedByDev, id: 2 };
	show(item(), {
		run: pausedByDev,
		older: [old, { ...old, id: 1, state: "stopped" }],
	});
	openTranscriptTab();
	const [latest, older, ended] = screen
		.getAllByRole("group", { name: "Run" })
		.map((card) => within(card));
	expect(latest.getByRole("button", { name: "Stop" })).toBeVisible();
	expect(older.getByRole("button", { name: "Resume" })).toBeVisible();
	expect(older.queryByRole("textbox")).toBeNull();
	expect(ended.queryByRole("button", { name: RUN_ACTION })).toBeNull();

	fireEvent.change(latest.getByRole("textbox"), {
		target: { value: "Go on." },
	});
	fireEvent.click(latest.getByRole("button", { name: "Resume" }));
	fireEvent.click(older.getByRole("button", { name: "Stop" }));
	await act(async () => {});
	expect(posted()).toEqual([
		["/api/runs/3/retry", { note: "Go on." }],
		["/api/runs/2/stop", {}],
	]);
});

test("the pane keeps the focus when a run action goes away", () => {
	show(item(), { run: running });
	openTranscriptTab();
	act(() => screen.getByRole("button", { name: "Pause" }).focus());
	becomes("paused");
	expect(screen.queryByRole("button", { name: "Pause" })).toBeNull();
	expect(screen.getByRole("tabpanel", { name: "Transcript" })).toHaveFocus();
});

test("a run that ended offers no run action", () => {
	for (const state of ["stopped", "finished"] as const) {
		show(item(), { run: { ...running, state } });
		openTranscriptTab();
		const bar = within(screen.getByRole("group", { name: "Run" }));
		expect(bar.queryByRole("button", { name: RUN_ACTION })).toBeNull();
		cleanup();
	}
});

const feedbackBox = () => screen.getByRole("textbox", { name: "Feedback" });
const type = (value: string) => typeIn(feedbackBox(), value);

test("the feedback box sends to the latest run, or interrupts its agent", async () => {
	const old: Run = { ...running, id: 2, state: "stopped" };
	show(item(), { run: running, older: [old] });
	openTranscriptTab();
	const send = screen.getByRole("button", { name: "Send" });
	expect(send).toHaveAttribute("aria-disabled", "true");

	type("  ");
	fireEvent.submit(feedbackBox());
	type("Use S3.");
	fireEvent.click(screen.getByRole("tab", { name: "Overview" }));
	openTranscriptTab();
	expect(feedbackBox()).toHaveValue("Use S3.");
	fireEvent.submit(feedbackBox());
	await act(async () => {});
	expect(feedbackBox()).toHaveValue("");
	type("Skip the docs.");
	fireEvent.click(screen.getByRole("button", { name: "Interrupt now" }));
	await act(async () => {});
	expect(posted()).toEqual([
		["/api/runs/3/feedback", { text: "Use S3.", now: false }],
		["/api/runs/3/feedback", { text: "Skip the docs.", now: true }],
	]);
});

test("typed feedback outlives the pane, for its own run only, until it is sent", async () => {
	show(item(), { run: running });
	pollBrings({
		workItems: [item(), item({ number: 8, title: "Add a greeting" })],
		runs: { "7": [running], "8": [{ ...running, id: 4 }] },
	});
	const close = () =>
		fireEvent.click(screen.getByRole("button", { name: "Close" }));
	const open = (number: number) => {
		act(() => navigate(`/projects/1/work-items/${number}`));
		openTranscriptTab();
	};
	openTranscriptTab();
	type("Use S3.");
	close();
	expect(screen.queryByRole("dialog")).toBeNull();
	open(8);
	expect(feedbackBox()).toHaveValue("");
	open(7);
	expect(feedbackBox()).toHaveValue("Use S3.");

	fireEvent.submit(feedbackBox());
	close();
	await act(async () => {});
	open(7);
	expect(feedbackBox()).toHaveValue("");
});

test("refused feedback says why and stays in the box", async () => {
	show(item(), { run: running });
	openTranscriptTab();
	loaded = () =>
		Response.json({ error: "This run has ended" }, { status: 409 });
	type("Use S3.");
	fireEvent.submit(feedbackBox());
	expect(await screen.findByRole("alert")).toHaveTextContent("has ended");
	expect(feedbackBox()).toHaveValue("Use S3.");
});

test("feedback that no agent has read shows with what becomes of it", () => {
	const feedback = ["Use S3.", "Be brief."];
	show(item(), { run: { ...running, feedback } });
	openTranscriptTab();
	const unread = () => screen.getByRole("list", { name: /^Not read yet/ });
	expect(unread()).toHaveAccessibleName(
		"Not read yet: the agent reads it after its current step",
	);
	expect(
		within(unread())
			.getAllByRole("listitem")
			.map((row) => row.textContent),
	).toEqual(feedback);

	pollBrings({ runs: { "7": [{ ...pausedByDev, feedback }] } });
	expect(unread()).toHaveAccessibleName(
		"Not read yet: it goes into the next prompt",
	);
	expect(screen.getByRole("button", { name: "Send" })).toBeVisible();
	expect(screen.queryByRole("button", { name: "Interrupt now" })).toBeNull();

	pollBrings({ runs: { "7": [{ ...running, stage: "setup", feedback }] } });
	expect(unread()).toHaveAccessibleName(
		"Not read yet: it goes into the next prompt",
	);
	expect(screen.queryByRole("button", { name: "Interrupt now" })).toBeNull();

	pollBrings({ runs: { "7": [{ ...running, state: "finished", feedback }] } });
	expect(
		screen.getByRole("list", { name: "No agent read this" }),
	).toBeVisible();
	expect(screen.queryByRole("textbox")).toBeNull();
	expect(pane()).toHaveTextContent("This run has ended and takes no feedback.");
});

test("the pane keeps the focus when the feedback box goes away", () => {
	show(item(), { run: running });
	openTranscriptTab();
	act(() => screen.getByRole("button", { name: "Interrupt now" }).focus());
	becomes("paused");
	expect(screen.getByRole("tabpanel", { name: "Transcript" })).toHaveFocus();
	act(() => feedbackBox().focus());
	becomes("finished");
	expect(screen.getByRole("tabpanel", { name: "Transcript" })).toHaveFocus();
});

test("the dev's feedback stands out in the transcript", async () => {
	show(item(), { run: running });
	openTranscriptTab();
	const log = await screen.findByRole("log");
	await live(1, { type: "message", role: "dev", text: "Use S3.\nNot disk." });
	expect(log).toHaveTextContent("You Use S3. Not disk.");
	expect(within(log).queryByRole("button")).toBeNull();
});

test("a failed Stop shows its error although the run is paused by then", async () => {
	let answer = (_: Response) => {};
	loaded = () => new Promise((resolve) => (answer = resolve));
	show(item(), { run: running });
	openTranscriptTab();
	fireEvent.click(screen.getByRole("button", { name: "Stop" }));
	becomes("paused");
	await act(async () =>
		answer(Response.json({ error: "gh: HTTP 502" }, { status: 502 })),
	);
	expect(screen.getByRole("button", { name: "Retry stage" })).toBeVisible();
	expect(screen.getByRole("alert")).toHaveTextContent("gh: HTTP 502");
});
