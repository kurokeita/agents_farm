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
import {
	choose,
	gadgets,
	item,
	jsonPost,
	pausedNotice,
	pollBrings,
	proposedReply,
	runDefaults,
	running,
	runSettings,
	widgets,
} from "./fixtures";
import {
	type Farmhands,
	type InboxEntry,
	type NoticeEntry,
	type Poll,
	type Project,
	type Run,
	useFarm,
	type WorkItem,
} from "./store";

const farmhands: Farmhands = { limit: 12, busy: [] };
const farm = () => useFarm.getState().farm;
const focused = () => document.activeElement as HTMLElement;

beforeEach(() => {
	useFarm.setState({
		live: true,
		farm: { farmhands, polls: {}, projects: [] },
		inbox: [],
		runDefaults,
		tabTitlePrefix: "Agents Farm",
		hideOthers: false,
		filters: {},
		unsavedFilters: {},
		path: "/",
	});
	history.replaceState(null, "", "/");
});

const listings: Record<string, unknown> = {
	"": { path: "/work", parent: "/", folders: ["widgets", "gadgets"] },
	"/work/widgets": {
		path: "/work/widgets",
		parent: "/work",
		folders: ["docs"],
		files: ["setup.sh"],
	},
	"/work/widgets/docs": {
		path: "/work/widgets/docs",
		parent: "/work/widgets",
		folders: [],
		files: ["style.md"],
	},
	"/": { path: "/", parent: null, folders: ["work"] },
};

function stubFetch(status: number, body: unknown) {
	const fetchMock = vi.fn(async (url: string) => {
		if (url.startsWith("/api/folders")) {
			const path = new URL(url, "http://x").searchParams.get("path") ?? "";
			return path in listings
				? Response.json(listings[path])
				: Response.json({ error: `${path} is not a folder` }, { status: 400 });
		}
		return Response.json(body, { status });
	});
	vi.stubGlobal("fetch", fetchMock);
	return fetchMock;
}

async function pickWidgetsFolder() {
	browse("Clone path");
	fireEvent.click(await screen.findByRole("button", { name: "widgets" }));
	await screen.findByText("/work/widgets");
	fireEvent.click(screen.getByRole("button", { name: "Choose this folder" }));
	await waitFor(() =>
		expect(screen.getByLabelText("Clone path")).toHaveValue("/work/widgets"),
	);
}

function browse(label: string) {
	fireEvent.click(screen.getByRole("button", { name: `Browse: ${label}` }));
}

async function pickFile(label: string, ...names: string[]) {
	browse(label);
	for (const name of names)
		fireEvent.click(await screen.findByRole("button", { name }));
	await waitFor(() =>
		expect(screen.getByLabelText(label)).toHaveValue(names.join("")),
	);
}

function showProjects(path: string, ...projects: Project[]) {
	useFarm.setState({ farm: { farmhands, polls: {}, projects }, path });
	render(<App reconnect={() => {}} />);
}

function fill(label: string, value: string) {
	fireEvent.change(screen.getByLabelText(label), { target: { value } });
}

test("shows the reconnecting banner with a retry button while the stream is down", () => {
	useFarm.setState({ live: false });
	const reconnect = vi.fn();
	render(<App reconnect={reconnect} />);
	expect(screen.getByRole("status")).toHaveTextContent("Reconnecting");
	fireEvent.click(screen.getByRole("button", { name: "Retry now" }));
	expect(reconnect).toHaveBeenCalledOnce();
});

test("hides the banner once the stream is live", () => {
	render(<App reconnect={() => {}} />);
	expect(screen.queryByRole("status")).toBeNull();
});

test("with no project the add-project dialog is open and holds the four fields", () => {
	render(<App reconnect={() => {}} />);
	const dialog = screen.getByRole("dialog", { name: "Add project" });
	expect(dialog).toBeVisible();
	for (const label of ["Name", "Tracker URL", "Clone path"]) {
		expect(screen.getByLabelText(label)).toBeVisible();
	}
	expect(screen.getByRole("combobox", { name: "Tracker" })).toBeVisible();
});

test("the second click of a double click leaves the dialog that the first one opened open", () => {
	showProjects("/projects/1", widgets);
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	const dialog = screen.getByRole("dialog", { name: "Edit project" });
	const backdrop = document.querySelector(".dialog-backdrop") as HTMLElement;
	fireEvent.pointerDown(backdrop);
	fireEvent.click(backdrop, { detail: 2 });
	expect(dialog).toBeVisible();
	fireEvent.pointerDown(backdrop);
	fireEvent.click(backdrop, { detail: 1 });
	expect(dialog).not.toBeInTheDocument();
});

test("the add-project dialog keeps what was typed while the stream is down", () => {
	render(<App reconnect={() => {}} />);
	fill("Name", "Widgets");

	act(() => useFarm.setState({ live: false }));

	expect(screen.getByRole("dialog", { name: "Add project" })).toBeVisible();
	expect(screen.getByLabelText("Name")).toHaveValue("Widgets");
});

test("the tracker dropdown offers Azure DevOps and GitHub", async () => {
	render(<App reconnect={() => {}} />);
	fireEvent.click(screen.getByRole("combobox", { name: "Tracker" }));
	expect(
		await screen.findByRole("option", { name: "Azure DevOps" }),
	).toBeVisible();
	expect(screen.getByRole("option", { name: "GitHub" })).toBeVisible();
});

test("the top bar has one tab per project and the URL picks the open one", () => {
	showProjects("/projects/2", widgets, gadgets);
	expect(screen.queryByRole("dialog")).toBeNull();
	expect(screen.getByRole("tab", { name: "Gadgets" })).toHaveAttribute(
		"aria-selected",
		"true",
	);
	fireEvent.click(screen.getByRole("tab", { name: "Widgets" }));
	expect(location.pathname).toBe("/projects/1");
	expect(screen.getByRole("tab", { name: "Widgets" })).toHaveAttribute(
		"aria-selected",
		"true",
	);
});

test("a project's tab counts the farmhands that work in the project", () => {
	const gizmos = { ...widgets, id: 3, name: "Gizmos" };
	showProjects("/projects/1", widgets, gadgets, gizmos);
	const tabs = () => screen.getAllByRole("tab").map((t) => t.textContent);
	const work = (...inProjects: number[]) => {
		const agent = { workItem: 7, waitingOnDev: false, planted: true };
		const busy = inProjects.map((project, farmhand) => ({
			...agent,
			farmhand,
			project,
		}));
		const at = { ...farm(), farmhands: { limit: 12, busy } };
		act(() => useFarm.setState({ farm: at }));
	};

	work(1, 2, 1);
	expect(tabs()).toEqual(["Widgets (2)", "Gadgets (1)", "Gizmos"]);
	expect(screen.getByRole("tab", { name: "Widgets (2)" })).toBeVisible();

	work(1, 3);
	expect(tabs()).toEqual(["Widgets (1)", "Gadgets", "Gizmos (1)"]);
});

test("the plus opens an empty dialog to add a project", () => {
	showProjects("/projects/1", widgets);
	fireEvent.click(screen.getByRole("button", { name: "Add project" }));
	expect(screen.getByRole("dialog", { name: "Add project" })).toBeVisible();
	expect(screen.getByLabelText("Name")).toHaveValue("");
});

test.each(["/", "/projects/99"])(
	"at %s the address comes to name the project that is shown",
	(path) => {
		showProjects(path, widgets, gadgets);
		expect(location.pathname).toBe("/projects/1");
		expect(useFarm.getState().path).toBe("/projects/1");
	},
);

test("the gear opens the dialog filled with the active project", () => {
	showProjects("/projects/2", widgets, gadgets);
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	expect(screen.getByRole("dialog", { name: "Edit project" })).toBeVisible();
	expect(screen.getByLabelText("Name")).toHaveValue("Gadgets");
	expect(screen.getByLabelText("Clone path")).toHaveValue("/work/widgets");
});

test("saving posts the project, opens its tab and closes the dialog", async () => {
	const fetchMock = stubFetch(200, { project: widgets, warning: null });
	showProjects("/projects/2", gadgets);
	fireEvent.click(screen.getByRole("button", { name: "Add project" }));
	fill("Name", "Widgets");
	fill("Tracker URL", widgets.trackerUrl);
	await pickWidgetsFolder();
	fill("Quality gate commands (one per line)", "pnpm lint\npnpm test");
	fireEvent.click(screen.getByRole("button", { name: "Add variable" }));
	fireEvent.click(screen.getByRole("button", { name: "Add variable" }));
	fill("Variable 1 name", "CI");
	fill("Variable 1 value", "1");
	fireEvent.click(screen.getByRole("button", { name: "Add instruction file" }));
	await pickFile("Instruction file 1", "docs/", "style.md");
	fireEvent.click(screen.getByRole("button", { name: "Save" }));

	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(sentTo(fetchMock, "/api/projects")).toEqual({
		method: "POST",
		body: {
			name: "Widgets",
			tracker: "github",
			trackerUrl: widgets.trackerUrl,
			clonePath: widgets.clonePath,
			qualityGateCommands: ["pnpm lint", "pnpm test"],
			branchNameTemplate: "{kind}/{id}-{slug}",
			environmentVariables: [{ name: "CI", value: "1" }],
			instructionFiles: ["docs/style.md"],
			workingDirectories: [],
			defaultWorkingDirectory: null,
			browserSkill: "",
			worktreeSetup: { kind: "script", name: "", arguments: "" },
			worktreeTeardown: { kind: "script", name: "", arguments: "" },
		},
	});
	expect(location.pathname).toBe("/projects/1");
});

const isDefault = (place: number) =>
	screen.getByRole("radio", {
		name: `Working directory ${place} is the default`,
	});

test("working directories are picked inside the clone, the first one as the default", async () => {
	const fetchMock = stubFetch(200, { project: widgets, warning: null });
	showProjects("/projects/1", widgets);
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	const group = screen.getByRole("group", { name: /^Working directories/ });
	expect(group).toHaveAccessibleDescription(/\.claude\/settings\.json/);
	const add = screen.getByRole("button", { name: "Add working directory" });
	for (const place of [1, 2, 3]) {
		fireEvent.click(add);
		expect(isDefault(place)).toBeDisabled();
	}

	browse("Working directory 1");
	fireEvent.click(await screen.findByRole("button", { name: "docs" }));
	await screen.findByText("/work/widgets/docs");
	expect(screen.queryByRole("button", { name: "style.md" })).toBeNull();
	fireEvent.click(screen.getByRole("button", { name: "Choose this folder" }));
	await waitFor(() =>
		expect(screen.getByLabelText("Working directory 1")).toHaveValue("docs"),
	);
	browse("Working directory 2");
	await screen.findByRole("button", { name: "docs" });
	expect(screen.queryByRole("button", { name: "Up one folder" })).toBeNull();
	fireEvent.click(screen.getByRole("button", { name: "Choose this folder" }));
	await waitFor(() =>
		expect(screen.getByLabelText("Working directory 2")).toHaveValue("."),
	);
	expect(isDefault(1)).toBeChecked();
	fireEvent.click(isDefault(2));
	expect(isDefault(1)).not.toBeChecked();
	fireEvent.click(screen.getByRole("button", { name: "Save" }));

	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(sentTo(fetchMock, "/api/projects/1").body).toMatchObject({
		workingDirectories: ["docs", "."],
		defaultWorkingDirectory: ".",
	});
});

test("the default follows its row to another folder, and goes to the first one left", async () => {
	stubFetch(200, {});
	showProjects("/projects/1", {
		...widgets,
		workingDirectories: ["apps/api", "apps/web"],
		defaultWorkingDirectory: "apps/web",
	});
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	expect(isDefault(2)).toBeChecked();

	browse("Working directory 2");
	fireEvent.click(await screen.findByRole("button", { name: "docs" }));
	await screen.findByText("/work/widgets/docs");
	fireEvent.click(screen.getByRole("button", { name: "Choose this folder" }));
	await waitFor(() =>
		expect(screen.getByLabelText("Working directory 2")).toHaveValue("docs"),
	);
	expect(isDefault(2)).toBeChecked();

	fireEvent.click(
		screen.getByRole("button", { name: "Remove working directory 2" }),
	);
	expect(isDefault(1)).toBeChecked();
});

test("a corrected duplicate of the default leaves the default where it is", async () => {
	stubFetch(200, {});
	showProjects("/projects/1", {
		...widgets,
		workingDirectories: ["docs", "apps/web"],
		defaultWorkingDirectory: "docs",
	});
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));

	browse("Working directory 2");
	fireEvent.click(await screen.findByRole("button", { name: "docs" }));
	await screen.findByText("/work/widgets/docs");
	fireEvent.click(screen.getByRole("button", { name: "Choose this folder" }));
	await waitFor(() =>
		expect(screen.getByLabelText("Working directory 2")).toHaveValue("docs"),
	);
	expect.soft(isDefault(1)).toBeChecked();
	expect.soft(isDefault(2)).not.toBeChecked();

	browse("Working directory 2");
	await screen.findByRole("button", { name: "docs" });
	fireEvent.click(screen.getByRole("button", { name: "Choose this folder" }));
	await waitFor(() =>
		expect(screen.getByLabelText("Working directory 2")).toHaveValue("."),
	);
	expect(isDefault(1)).toBeChecked();
});

test("a project's browser skill is optional, and the dialog says what it must do", async () => {
	const fetchMock = stubFetch(200, { project: widgets, warning: null });
	showProjects("/projects/1", { ...widgets, browserSkill: "sign-in" });
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	const skill = screen.getByLabelText("Browser skill (optional)");
	expect(skill).toHaveValue("sign-in");
	expect(skill).not.toBeRequired();
	expect(skill).toHaveAccessibleDescription(/WORKTREE_PORT.*signs in/);
	fill("Browser skill (optional)", "/open-app");
	fireEvent.click(screen.getByRole("button", { name: "Save" }));

	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	const saved = sentTo(fetchMock, "/api/projects/1").body;
	expect(saved.browserSkill).toBe("/open-app");
});

const farmOnAzure: Project = {
	...widgets,
	tracker: "azure_devops",
	trackerUrl: "https://dev.azure.com/acme/farm",
	areaPath: "farm\\Barn",
	iteration: { under: "farm\\Sprint 1" },
};

test("only an Azure DevOps project has an area path, an iteration and a team", async () => {
	const fetchMock = stubFetch(200, { project: farmOnAzure, warning: null });
	showProjects("/projects/2", gadgets);
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	expect(screen.queryByLabelText("Area path")).toBeNull();
	expect(screen.queryByRole("combobox", { name: "Iteration" })).toBeNull();

	await choose("Tracker", "Azure DevOps");
	expect(screen.getByLabelText("Area path")).toBeRequired();
	const team = "Team (empty for the default team)";
	expect(screen.getByLabelText(team)).not.toBeRequired();
	fill("Area path", "farm\\Barn");
	fill(team, "Growers");
	fireEvent.click(screen.getByRole("button", { name: "Save" }));

	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(sentTo(fetchMock, "/api/projects/2").body).toMatchObject({
		tracker: "azure_devops",
		areaPath: "farm\\Barn",
		iteration: "current",
		team: "Growers",
	});
});

test("a fixed iteration path is shown, and any iteration needs none", async () => {
	const fetchMock = stubFetch(200, { project: farmOnAzure, warning: null });
	showProjects("/projects/1", farmOnAzure);
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	expect(screen.getByLabelText("Area path")).toHaveValue("farm\\Barn");
	expect(screen.getByLabelText("Iteration path")).toHaveValue("farm\\Sprint 1");
	fill("Iteration path", "farm\\Sprint 2");
	fireEvent.click(screen.getByRole("button", { name: "Save" }));
	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(sentTo(fetchMock, "/api/projects/1").body.iteration).toEqual({
		under: "farm\\Sprint 2",
	});

	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	await choose("Iteration", "Any iteration");
	expect(screen.queryByLabelText("Iteration path")).toBeNull();
});

test("the worktree setup is a script or a skill, and the dialog says what it must do", async () => {
	const fetchMock = stubFetch(200, { project: widgets, warning: null });
	showProjects("/projects/1", {
		...widgets,
		worktreeSetup: { kind: "skill", name: "start-app", arguments: "" },
	});
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	const skill = screen.getByLabelText("Setup skill");
	expect(skill).toHaveValue("start-app");
	expect(skill).not.toBeRequired();
	expect(screen.queryByLabelText("Setup arguments (optional)")).toBeNull();
	const entry = screen.getByRole("group", {
		name: "Worktree setup (optional)",
	});
	const contract = [
		/WORKTREE_PORT/,
		/in the background/,
		/output .* to a file/,
		/without a restart/,
		/run twice/,
	];
	for (const rule of contract) expect(entry).toHaveAccessibleDescription(rule);
	const kind = screen.getByRole("combobox", { name: "Setup type" });
	expect(kind).toHaveTextContent("Skill");
	await choose("Setup type", "Script");
	expect(screen.getByLabelText("Setup script")).toHaveValue("");
	expect(screen.getByLabelText("Setup arguments (optional)")).toBeDisabled();
	await pickFile("Setup script", "setup.sh");
	fill("Setup arguments (optional)", "--fast");
	fireEvent.click(screen.getByRole("button", { name: "Save" }));

	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(sentTo(fetchMock, "/api/projects/1").body.worktreeSetup).toEqual({
		kind: "script",
		name: "setup.sh",
		arguments: "--fast",
	});
});

test("a setup script is removed with its arguments", async () => {
	const fetchMock = stubFetch(200, { project: widgets, warning: null });
	showProjects("/projects/1", {
		...widgets,
		worktreeSetup: { kind: "script", name: "setup.sh", arguments: "--fast" },
	});
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	await choose("Setup type", "Script");
	expect(screen.getByLabelText("Setup script")).toHaveValue("setup.sh");
	expect(screen.getByLabelText("Setup arguments (optional)")).toHaveValue(
		"--fast",
	);
	const remove = screen.getByRole("button", { name: "Remove setup script" });
	remove.focus();
	fireEvent.click(remove);
	expect(screen.getByRole("dialog")).toHaveFocus();
	fireEvent.click(screen.getByRole("button", { name: "Save" }));

	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(sentTo(fetchMock, "/api/projects/1").body.worktreeSetup).toEqual({
		kind: "script",
		name: "",
		arguments: "",
	});
});

test("a project's teardown skill is saved beside its setup", async () => {
	const fetchMock = stubFetch(200, { project: widgets, warning: null });
	const setup = { kind: "script", name: "setup.sh", arguments: "" } as const;
	showProjects("/projects/1", { ...widgets, worktreeSetup: setup });
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	await choose("Teardown type", "Skill");
	fill("Teardown skill", "tear-down");
	fireEvent.click(screen.getByRole("button", { name: "Save" }));

	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(sentTo(fetchMock, "/api/projects/1").body).toMatchObject({
		worktreeSetup: setup,
		worktreeTeardown: { kind: "skill", name: "tear-down", arguments: "" },
	});
});

test("files are picked inside the clone, never typed", async () => {
	stubFetch(200, {});
	render(<App reconnect={() => {}} />);
	fireEvent.click(screen.getByRole("button", { name: "Add instruction file" }));
	for (const label of ["Instruction file 1", "Setup script"]) {
		expect(screen.getByLabelText(label)).toBeDisabled();
		const button = screen.getByRole("button", { name: `Browse: ${label}` });
		expect(button).toBeDisabled();
	}
	await pickWidgetsFolder();

	browse("Setup script");
	await screen.findByRole("dialog", { name: "Choose setup script" });
	fireEvent.click(await screen.findByRole("button", { name: "docs/" }));
	fireEvent.click(await screen.findByRole("button", { name: "Up one folder" }));
	await screen.findByRole("button", { name: "setup.sh" });
	expect(screen.queryByRole("button", { name: "Up one folder" })).toBeNull();
	expect(
		screen.queryByRole("button", { name: "Choose this folder" }),
	).toBeNull();
});

test("the file picker of a clone that is gone shows no other folder", async () => {
	const fetchMock = stubFetch(200, {});
	showProjects("/projects/1", { ...widgets, clonePath: "/gone" });
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	browse("Setup script");

	expect(await screen.findByRole("alert")).toHaveTextContent(
		"/gone is not a folder",
	);
	expect(fetchMock).toHaveBeenCalledOnce();
});

function sentTo(fetchMock: ReturnType<typeof stubFetch>, route: string) {
	const [, init] = fetchMock.mock.calls.find(
		([url]) => url === route,
	) as unknown as [string, RequestInit];
	return { method: init.method, body: JSON.parse(init.body as string) };
}

test("editing puts the changed settings to the project's own route", async () => {
	const fetchMock = stubFetch(200, { project: widgets, warning: null });
	showProjects("/projects/1", {
		...widgets,
		qualityGateCommands: ["./gate.sh", "cargo test"],
		branchNameTemplate: "{user}/{id}",
		environmentVariables: [
			{ name: "CI", value: "1" },
			{ name: "LEVEL", value: "debug" },
		],
		instructionFiles: ["AGENTS.md", "docs/style.md"],
	});
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	expect(
		screen.getByLabelText("Quality gate commands (one per line)"),
	).toHaveValue("./gate.sh\ncargo test");
	expect(screen.getByLabelText("Branch name template")).toHaveValue(
		"{user}/{id}",
	);
	fill("Branch name template", "{kind}/{slug}");
	const remove = screen.getByRole("button", { name: "Remove variable 1" });
	remove.focus();
	fireEvent.click(remove);
	expect(screen.getByLabelText("Variable 1 name")).toHaveValue("LEVEL");
	expect(remove).toHaveFocus();
	fireEvent.click(screen.getByRole("button", { name: "Add variable" }));
	const removeLast = screen.getByRole("button", { name: "Remove variable 2" });
	removeLast.focus();
	fireEvent.click(removeLast);
	expect(screen.getByRole("dialog")).toHaveFocus();
	fireEvent.click(
		screen.getByRole("button", { name: "Remove instruction file 1" }),
	);
	expect(screen.getByLabelText("Instruction file 1")).toHaveValue(
		"docs/style.md",
	);
	fireEvent.click(screen.getByRole("button", { name: "Save" }));

	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(sentTo(fetchMock, "/api/projects/1")).toMatchObject({
		method: "PUT",
		body: {
			qualityGateCommands: ["./gate.sh", "cargo test"],
			branchNameTemplate: "{kind}/{slug}",
			environmentVariables: [{ name: "LEVEL", value: "debug" }],
			instructionFiles: ["docs/style.md"],
		},
	});
});

test("the clone path is chosen in a folder browser, never typed", async () => {
	stubFetch(200, {});
	render(<App reconnect={() => {}} />);
	expect(screen.getByLabelText("Clone path")).toBeDisabled();
	expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();

	browse("Clone path");
	const picker = await screen.findByRole("dialog", {
		name: "Choose clone folder",
	});
	expect(picker).toHaveTextContent("/work");
	fireEvent.click(await screen.findByRole("button", { name: "Up one folder" }));
	await screen.findByRole("button", { name: "work" });
	expect(screen.queryByRole("button", { name: "Up one folder" })).toBeNull();
});

test("a clone folder that is gone opens the folder browser at the home folder", async () => {
	stubFetch(200, {});
	showProjects("/projects/1", { ...widgets, clonePath: "/gone" });
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	browse("Clone path");

	expect(await screen.findByRole("button", { name: "widgets" })).toBeVisible();
	expect(screen.getByRole("alert")).toHaveTextContent("/gone is not a folder");
	fireEvent.click(screen.getByRole("button", { name: "widgets" }));
	await screen.findByText("/work/widgets");
	expect(screen.queryByRole("alert")).toBeNull();
});

test("closing the folder browser keeps the earlier clone path", async () => {
	stubFetch(200, {});
	render(<App reconnect={() => {}} />);
	await pickWidgetsFolder();

	browse("Clone path");
	await screen.findByRole("dialog", { name: "Choose clone folder" });
	fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

	await waitFor(() =>
		expect(
			screen.queryByRole("dialog", { name: "Choose clone folder" }),
		).toBeNull(),
	);
	expect(screen.getByLabelText("Clone path")).toHaveValue("/work/widgets");
});

test("a failed auth check is saved and shown as a warning in the open dialog", async () => {
	stubFetch(200, { project: widgets, warning: "Auth check failed: HTTP 404" });
	render(<App reconnect={() => {}} />);
	fill("Name", "Widgets");
	fill("Tracker URL", widgets.trackerUrl);
	await pickWidgetsFolder();
	fireEvent.click(screen.getByRole("button", { name: "Save" }));

	expect(
		await screen.findByRole("status", { name: "Warning" }),
	).toHaveTextContent("HTTP 404");
	expect(screen.getByRole("dialog")).toBeVisible();
	expect(location.pathname).toBe("/projects/1");
});

test("a save on its way keeps the dialog, so its warning still shows", async () => {
	const warning = "Auth check failed: HTTP 404";
	const fetchMock = stubFetch(200, { project: widgets, warning });
	const answer = fetchMock.getMockImplementation();
	let send = () => {};
	const held = new Promise<void>((resolve) => {
		send = resolve;
	});
	fetchMock.mockImplementation(async (url) => {
		if (!url.startsWith("/api/folders")) await held;
		return (answer as NonNullable<typeof answer>)(url);
	});
	render(<App reconnect={() => {}} />);
	fill("Name", "Widgets");
	fill("Tracker URL", widgets.trackerUrl);
	await pickWidgetsFolder();
	fireEvent.click(screen.getByRole("button", { name: "Save" }));

	// The snapshot with the new project can come before the answer, and so can Escape.
	act(() => useFarm.setState({ farm: { ...farm(), projects: [widgets] } }));
	fireEvent.keyDown(document.activeElement as HTMLElement, { key: "Escape" });
	expect(screen.getByRole("button", { name: "Close" })).toBeDisabled();
	send();

	expect(
		await screen.findByRole("status", { name: "Warning" }),
	).toHaveTextContent("HTTP 404");
	expect(screen.getByLabelText("Name")).toHaveValue("Widgets");
});

test("a refused save shows the reason and keeps the dialog open", async () => {
	stubFetch(400, { error: "the clone's origin is on gitlab.com" });
	render(<App reconnect={() => {}} />);
	fill("Name", "Widgets");
	fill("Tracker URL", widgets.trackerUrl);
	await pickWidgetsFolder();
	fireEvent.click(screen.getByRole("button", { name: "Save" }));

	expect(await screen.findByRole("alert")).toHaveTextContent("gitlab.com");
	expect(screen.getByRole("dialog")).toBeVisible();
});

test("the dialog moves focus inside, closes on Escape and gives focus back", async () => {
	showProjects("/projects/1", widgets);
	const plus = screen.getByRole("button", { name: "Add project" });
	plus.focus();
	fireEvent.click(plus);

	const dialog = screen.getByRole("dialog");
	await waitFor(() =>
		expect(dialog).toContainElement(document.activeElement as HTMLElement),
	);

	fireEvent.keyDown(document.activeElement as HTMLElement, { key: "Escape" });
	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	await waitFor(() => expect(plus).toHaveFocus());
});

test("a detail pane that the address names waits, with the focus, until the project dialog is closed", async () => {
	editWidgets();
	const dialog = screen.getByRole("dialog");
	await waitFor(() => expect(dialog).toContainElement(focused()));
	fill("Name", "Typed");

	// What the browser's Back does to the page.
	act(() => useFarm.setState({ path: "/projects/1/work-items/7" }));
	expect(screen.getAllByRole("dialog", { hidden: true })).toEqual([dialog]);
	expect(dialog).toContainElement(focused());
	expect(screen.getByLabelText("Name")).toHaveValue("Typed");

	fireEvent.click(screen.getByRole("button", { name: "Close" }));
	const pane = await screen.findByRole("dialog", { name: "#7" });
	expect(dialog).not.toBeInTheDocument();
	await waitFor(() => expect(pane).toContainElement(focused()));
});

const removeProject = () =>
	screen.queryByRole("button", { name: "Remove project" });
const confirmRemoval = () =>
	screen.findByRole("dialog", { name: "Remove Widgets?" });

const blockRemoval = (...removalBlockers: string[]) =>
	act(() =>
		useFarm.setState((s) => {
			const poll: Poll = {
				status: "ok",
				workItems: [],
				plots: [null],
				runs: {},
				worktrees: {},
				removalBlockers,
				reading: false,
			};
			return { farm: { ...s.farm, polls: { "1": poll } } };
		}),
	);

const snapshotBringsOnly = (...left: Project[]) =>
	act(() =>
		useFarm.setState((s) => ({
			farm: { ...s.farm, projects: left, polls: {} },
		})),
	);

/** The gear is where the focus was before the dialog, as after a click in a browser. */
function editWidgets(...others: Project[]) {
	showProjects("/projects/1", widgets, ...others);
	const gear = screen.getByRole("button", { name: "Edit project" });
	gear.focus();
	fireEvent.click(gear);
}

test("Remove is offered for a project that is edited, never for a new one", () => {
	showProjects("/projects/1", widgets);
	fireEvent.click(screen.getByRole("button", { name: "Add project" }));
	expect(removeProject()).toBeNull();
	fireEvent.click(screen.getByRole("button", { name: "Close" }));
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	expect(removeProject()).toBeVisible();
});

test("Remove is disabled and says why while the factory names a blocker", async () => {
	stubFetch(200, { runs: 1, bytes: 0 });
	editWidgets();
	blockRemoval("#41 has an unfinished run", "#7 still has a worktree in /w");
	expect(removeProject()).toHaveAttribute("aria-disabled", "true");
	expect(removeProject()).toHaveAccessibleDescription(
		/#41 has an unfinished run.*#7 still has a worktree in \/w/,
	);
	fireEvent.click(removeProject() as HTMLElement);
	expect(screen.getAllByRole("dialog")).toHaveLength(1);

	blockRemoval();
	expect(removeProject()).not.toHaveAccessibleDescription();
	fireEvent.click(removeProject() as HTMLElement);
	await confirmRemoval();
	blockRemoval("#41 has an unfinished run");
	expect(screen.getAllByRole("dialog")).toHaveLength(1);
});

test("the confirm names the project, its runs and their size, and Cancel or Escape changes nothing", async () => {
	const fetchMock = stubFetch(200, { runs: 12, bytes: 48_200_000 });
	editWidgets();
	fill("Name", "Typed");
	for (const leave of ["Cancel", "Escape"]) {
		removeProject()?.focus();
		fireEvent.click(removeProject() as HTMLElement);
		const confirm = await confirmRemoval();
		await within(confirm).findByText("12 runs, 48.2 MB of transcripts");
		const buttons = within(confirm).getAllByRole("button");
		expect(buttons.map((b) => b.textContent)).toEqual(["Cancel", "Remove"]);
		await waitFor(() => expect(confirm).toContainElement(focused()));

		if (leave === "Cancel") fireEvent.click(buttons[0]);
		else fireEvent.keyDown(focused(), { key: "Escape" });
		await waitFor(() => expect(confirm).not.toBeInTheDocument());
		await waitFor(() => expect(removeProject()).toHaveFocus());
		expect(screen.getByLabelText("Name")).toHaveValue("Typed");
	}
	const urls = fetchMock.mock.calls.map(([url]) => url);
	expect(new Set(urls)).toEqual(new Set(["/api/projects/1/transcripts"]));
});

test.each([
	[[], null],
	[[proposedReply], "1 unsent Proposed reply goes too."],
	[
		[proposedReply, { ...proposedReply, id: 9 }],
		"2 unsent Proposed replies go too.",
	],
])(
	"the confirm says how many unsent replies of the project go: %#",
	async (replies, says) => {
		stubFetch(200, { runs: 1, bytes: 0 });
		const others: InboxEntry[] = [
			pausedNotice,
			{ ...proposedReply, id: 10, project: 2 },
		];
		editWidgets(gadgets);
		act(() => useFarm.setState({ inbox: [...others, ...replies] }));
		fireEvent.click(removeProject() as HTMLElement);
		const confirm = await confirmRemoval();
		if (says) expect(confirm).toHaveAccessibleDescription(RegExp(says));
		else expect(confirm).not.toHaveTextContent("unsent");
	},
);

async function confirmsRemoval() {
	fireEvent.click(removeProject() as HTMLElement);
	const confirm = within(await confirmRemoval());
	await confirm.findByText(/of transcripts/);
	fireEvent.click(confirm.getByRole("button", { name: "Remove" }));
}

test("after a removal the first project left shows, and the focus stays on the page", async () => {
	const fetchMock = stubFetch(200, { runs: 0, bytes: 0 });
	editWidgets(gadgets);
	await confirmsRemoval();
	snapshotBringsOnly(gadgets);

	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(sentTo(fetchMock, "/api/projects/1/remove")).toEqual({
		method: "POST",
		body: {},
	});
	expect(location.pathname).toBe("/projects/2");
	expect(screen.getByRole("tab", { name: "Gadgets" })).toHaveAttribute(
		"aria-selected",
		"true",
	);
	await waitFor(() =>
		expect(screen.getByRole("button", { name: "Edit project" })).toHaveFocus(),
	);
});

test("after the last project is removed the empty add-project dialog of a first start shows", async () => {
	stubFetch(200, { runs: 0, bytes: 0 });
	editWidgets();
	await confirmsRemoval();
	snapshotBringsOnly();

	const dialog = await screen.findByRole("dialog", { name: "Add project" });
	expect(screen.getAllByRole("dialog")).toEqual([dialog]);
	expect(screen.getByLabelText("Name")).toHaveValue("");
	expect(removeProject()).toBeNull();
	await waitFor(() => expect(dialog).toContainElement(focused()));
});

test("a refused removal keeps the dialog and says why", async () => {
	const fetchMock = stubFetch(200, { runs: 0, bytes: 0 });
	editWidgets();
	fireEvent.click(removeProject() as HTMLElement);
	const confirm = within(await confirmRemoval());
	await confirm.findByText(/of transcripts/);
	fetchMock.mockImplementation(async () =>
		Response.json({ error: "#41 is being moved" }, { status: 409 }),
	);
	fireEvent.click(confirm.getByRole("button", { name: "Remove" }));
	expect(await screen.findByRole("alert")).toHaveTextContent(
		"#41 is being moved",
	);
	expect(screen.getByRole("dialog", { name: "Edit project" })).toBeVisible();
});

test("a removal in another tab closes the project's open Edit dialog", () => {
	editWidgets(gadgets);
	snapshotBringsOnly(gadgets);
	expect(screen.queryByRole("dialog")).toBeNull();
});

test.each([{ left: [] }, { left: [gadgets] }])(
	"a removal in another tab closes the add dialog that saved the project with a warning ($left.length left)",
	async ({ left }) => {
		stubFetch(200, {
			project: widgets,
			warning: "Auth check failed: HTTP 404",
		});
		showProjects("/", ...left);
		if (left.length > 0) {
			fireEvent.click(screen.getByRole("button", { name: "Add project" }));
		}
		fill("Name", "Widgets");
		fireEvent.submit(screen.getByLabelText("Name"));
		await screen.findByRole("status", { name: "Warning" });

		snapshotBringsOnly(...left);
		expect(screen.queryByRole("status", { name: "Warning" })).toBeNull();
		if (left.length > 0) expect(screen.queryByRole("dialog")).toBeNull();
		else expect(screen.getByLabelText("Name")).toHaveValue("");
	},
);

test("a removal in another tab closes the project's open detail pane", () => {
	showProjects("/projects/1/work-items/7", widgets, gadgets);
	expect(screen.getByRole("dialog", { name: "#7" })).toBeVisible();
	snapshotBringsOnly(gadgets);
	expect(screen.queryByRole("dialog")).toBeNull();
	expect(location.pathname).toBe("/projects/2");
});

function workItem(
	number: number,
	state: WorkItem["state"],
	owner: WorkItem["owner"] = "unassigned",
) {
	return item({
		number,
		title: `Item ${number}`,
		assignees: owner === "unassigned" ? [] : ["someone"],
		state,
		owner,
	});
}

function polled(
	workItems: WorkItem[] | null,
	status: Poll["status"] = "ok",
	plots: Poll["plots"] = [null],
) {
	useFarm.setState({
		farm: {
			farmhands,
			projects: [widgets],
			polls: {
				"1": {
					status,
					workItems,
					plots,
					runs: {},
					worktrees: {},
					removalBlockers: [],
					reading: false,
				},
			},
		},
		path: "/projects/1",
	});
	render(<App reconnect={() => {}} />);
}

function toolbarButton(name: string) {
	const toolbar = document.querySelector<HTMLElement>(".toolbar");
	return within(toolbar as HTMLElement).getByRole("button", { name });
}

const refreshButton = () =>
	screen.getByRole("button", { name: "Refresh project" });

test("Refresh in the top bar asks for one poll, and none while a poll reads", () => {
	const fetchMock = vi.fn(() => new Promise<Response>(() => {}));
	vi.stubGlobal("fetch", fetchMock);
	polled([]);
	refreshButton().focus();

	fireEvent.click(refreshButton(), { detail: 1 });
	fireEvent.click(refreshButton(), { detail: 2 });
	expect(fetchMock.mock.calls).toEqual([["/api/projects/1/poll", jsonPost]]);

	pollBrings({ reading: true });
	expect(refreshButton()).toHaveAttribute("aria-disabled", "true");
	expect(refreshButton()).toHaveFocus();
	fireEvent.click(refreshButton());
	expect(fetchMock).toHaveBeenCalledOnce();

	pollBrings({ reading: false });
	expect(refreshButton()).not.toHaveAttribute("aria-disabled", "true");
	fireEvent.click(refreshButton());
	expect(fetchMock).toHaveBeenCalledTimes(2);
});

test("Refresh in the top bar shows why its poll failed until a poll succeeds", async () => {
	stubFetch(502, { error: "connection refused" });
	polled([]);

	fireEvent.click(refreshButton());
	const error = await screen.findByText("connection refused");
	expect(error).toHaveRole("alert");
	pollBrings({ status: "failed" });
	expect(error).toBeVisible();

	pollBrings({ status: "ok" });
	expect(error).not.toBeInTheDocument();
});

test("a Refresh error that came after a good poll goes at the next good poll", async () => {
	stubFetch(409, { error: "the project is being removed" });
	polled([]);

	fireEvent.click(refreshButton());
	const error = await screen.findByText("the project is being removed");
	pollBrings({ reading: true });
	expect(error).toBeVisible();

	pollBrings({ reading: false });
	expect(error).not.toBeInTheDocument();
});

test("the error of a Refresh does not show at another project", async () => {
	stubFetch(502, { error: "connection refused" });
	polled([]);
	fireEvent.click(refreshButton());
	const error = await screen.findByText("connection refused");

	const projects = [widgets, gadgets];
	act(() => useFarm.setState({ farm: { ...farm(), projects } }));
	fireEvent.click(screen.getByRole("tab", { name: "Gadgets" }));

	expect(error).not.toBeInTheDocument();
});

test("the rest bed's sign counts the farmhands that are free across every farm", () => {
	const agent = { workItem: 7, waitingOnDev: false, planted: true };
	useFarm.setState({
		farm: {
			projects: [widgets, gadgets],
			polls: {},
			farmhands: {
				limit: 12,
				busy: [
					{ ...agent, farmhand: 0, project: 1 },
					{ ...agent, farmhand: 4, project: 2 },
				],
			},
		},
	});
	render(<App reconnect={() => {}} />);
	expect(screen.getByText("Rest bed · 10 of 12")).toBeVisible();
});

test("the Notice of a finished run marks its own plot as waiting on you", () => {
	const notice: NoticeEntry = {
		id: 5,
		project: 1,
		workItem: 40,
		run: 3,
		stage: "summary",
		agent: 9,
		createdAt: 0,
		title: "Run finished",
		body: "Opened it.",
		kind: "notice",
		reason: "run finished",
		actions: ["dismiss"],
	};
	const ofAnotherProject = { ...notice, id: 6, project: 2, workItem: 41 };
	useFarm.setState({ inbox: [notice, ofAnotherProject] });
	polled([workItem(40, "drafted"), workItem(41, "drafted")], "ok", [40, 41]);
	const signs = [...document.querySelectorAll(".plot-sign")];
	expect(signs.map((sign) => sign.classList.contains("warn"))).toEqual([
		true,
		false,
	]);
	expect(signs[0]).toHaveTextContent("Drafted · waiting on you");
});

test.each([
	["stays until a farmhand has destroyed it", false, 2],
	["goes at once with reduced motion", true, 1],
])("an emptied last plot %s", (_, reduced, plotsLeft) => {
	vi.stubGlobal("matchMedia", () => ({
		matches: reduced,
		addEventListener: () => {},
		removeEventListener: () => {},
	}));
	const drafted = [workItem(40, "drafted"), workItem(41, "drafted")];
	polled(drafted, "ok", [40, 41]);
	const poll: Poll = {
		status: "ok",
		workItems: drafted,
		plots: [40],
		runs: {},
		worktrees: {},
		removalBlockers: [],
		reading: false,
	};
	act(() =>
		useFarm.setState({
			farm: { farmhands, projects: [widgets], polls: { "1": poll } },
		}),
	);
	expect(document.querySelectorAll(".plot-sign")).toHaveLength(plotsLeft);
});

test("the seed bag groups not-started work items and marks others' read-only", () => {
	polled([
		workItem(1, "new"),
		workItem(2, "needs-info"),
		workItem(3, "ready-for-human"),
		workItem(4, "ready-for-agent", "other"),
		workItem(5, "done"),
		workItem(6, "working", "other"),
		workItem(7, "drafted"),
	]);
	fireEvent.click(toolbarButton("Seed bag · 4"));

	const bag = screen.getByRole("dialog", { name: /^Seed bag · 4 / });
	const group = (name: string) => within(bag).getByRole("region", { name });
	expect(group("New")).toHaveTextContent("New · 1#1 Item 1");
	expect(group("Needs-info")).toHaveTextContent("#2 Item 2");
	expect(group("Ready-for-human")).toHaveTextContent("#3 Item 3");
	expect(group("Ready-for-agent")).toHaveTextContent("#4 Item 4");
	expect(group("Ready-for-agent")).toHaveTextContent(
		"Read-only · assigned to someone",
	);
	expect(group("New")).not.toHaveTextContent("Read-only");
	for (const absent of ["Item 5", "Item 6", "Item 7"]) {
		expect(bag).not.toHaveTextContent(absent);
	}
});

function openSeedBag(...items: WorkItem[]) {
	polled(items);
	fireEvent.click(toolbarButton(`Seed bag · ${items.length}`));
	return within(screen.getByRole("dialog", { name: /^Seed bag/ }));
}

const startRun = () =>
	fireEvent.click(screen.getByRole("button", { name: "Start run" }));

test("Plant on a Needs-info seed asks only for the settings a triage run uses", async () => {
	const fetchMock = stubFetch(200, { run: 1 });
	const bag = openSeedBag(workItem(2, "needs-info"));
	fireEvent.click(bag.getByRole("button", { name: "Plant for triage #2" }));

	const ask = within(screen.getByRole("dialog", { name: "Triage #2" }));
	expect(ask.queryByRole("button", { name: "Start work" })).toBeNull();
	const shown = ask.getAllByRole("combobox").map((c) => c.textContent);
	expect(shown).toEqual(["opus", "unset"]);
	expect(ask.queryByRole("checkbox")).toBeNull();
	expect(fetchMock).not.toHaveBeenCalled();
	startRun();
	await waitFor(() =>
		expect(sentTo(fetchMock, "/api/projects/1/work-items/2/triage")).toEqual({
			method: "POST",
			body: runSettings,
		}),
	);
	expect(bag.queryByRole("alert")).toBeNull();
});

test("the run settings start from the factory's defaults and send what the dev chose", async () => {
	const fetchMock = stubFetch(200, { run: 1 });
	useFarm.setState({
		runDefaults: {
			reviewerCount: 1,
			browserChecks: true,
			judging: { model: "fable", effort: "high" },
			doing: { model: "opus", effort: null },
		},
	});
	const bag = openSeedBag(workItem(4, "ready-for-agent"));
	const instructionFiles = ["AGENTS.md", "docs/style.md"];
	const projects = [{ ...widgets, instructionFiles }];
	act(() => useFarm.setState({ farm: { ...farm(), projects } }));
	const plant = bag.getByRole("button", { name: "Plant and start work #4" });
	fireEvent.click(plant);

	const ask = within(screen.getByRole("dialog", { name: "Start work on #4" }));
	const shown = ask.getAllByRole("combobox").map((c) => c.textContent);
	expect(shown).toEqual(["1", "fable", "high", "opus", "unset"]);
	const browserChecks = ask.getByRole("checkbox", { name: "Browser checks" });
	expect(browserChecks).not.toBeChecked();
	expect(browserChecks).toHaveAttribute("aria-disabled", "true");
	expect(browserChecks).toHaveAccessibleDescription(/browser skill/);
	for (const file of instructionFiles)
		expect(ask.getByRole("checkbox", { name: file })).not.toBeChecked();

	await choose("Reviewers", "0");
	await choose("Judging model", "haiku");
	await choose("Judging effort", "unset");
	await choose("Doing effort", "max");
	fireEvent.click(ask.getByRole("checkbox", { name: "AGENTS.md" }));
	fireEvent.click(ask.getByRole("checkbox", { name: "docs/style.md" }));
	fireEvent.click(ask.getByRole("checkbox", { name: "AGENTS.md" }));
	startRun();

	await waitFor(() =>
		expect(sentTo(fetchMock, "/api/projects/1/work-items/4/work").body).toEqual(
			{
				reviewerCount: 0,
				browserChecks: false,
				judging: { model: "haiku", effort: null },
				doing: { model: "opus", effort: "max" },
				instructionFiles: ["docs/style.md"],
				startDirectory: null,
				addedDirectories: [],
			},
		),
	);
});

const monorepo: Project = {
	...widgets,
	workingDirectories: [".", "apps/api", "apps/web"],
	defaultWorkingDirectory: "apps/api",
};

test.each([
	["needs-info", "Plant for triage #4", "triage"],
	["ready-for-agent", "Plant and start work #4", "work"],
] as const)(
	"a run of a %s seed starts in a working directory and can add the others",
	async (state, plant, command) => {
		const fetchMock = stubFetch(200, { run: 1 });
		const bag = openSeedBag(workItem(4, state));
		act(() => useFarm.setState({ farm: { ...farm(), projects: [monorepo] } }));
		fireEvent.click(bag.getByRole("button", { name: plant }));
		const added = () =>
			screen
				.getAllByRole("checkbox", { name: /^Add / })
				.map((tick) => [
					tick.parentElement?.textContent?.replace("✔", ""),
					tick.getAttribute("aria-checked"),
				]);
		expect(
			screen.getByRole("combobox", { name: "Start in" }),
		).toHaveTextContent("apps/api");
		expect(added()).toEqual([
			["Add .", "false"],
			["Add apps/web", "false"],
		]);

		fireEvent.click(screen.getByRole("checkbox", { name: "Add apps/web" }));
		fireEvent.click(screen.getByRole("checkbox", { name: "Add ." }));
		await choose("Start in", "apps/web");
		expect(added()).toEqual([
			["Add .", "true"],
			["Add apps/api", "false"],
		]);
		startRun();

		await waitFor(() =>
			expect(
				sentTo(fetchMock, `/api/projects/1/work-items/4/${command}`).body,
			).toMatchObject({
				startDirectory: "apps/web",
				addedDirectories: ["."],
			}),
		);
	},
);

test("a project without working directories offers none for a run", () => {
	const bag = openSeedBag(workItem(4, "ready-for-agent"));
	fireEvent.click(bag.getByRole("button", { name: "Plant and start work #4" }));
	expect(screen.getByRole("combobox", { name: "Reviewers" })).toBeVisible();
	expect(
		screen.queryByRole("group", { name: "Working directories" }),
	).toBeNull();
});

test.each([true, false])(
	"with a browser skill, Browser checks starts from the factory default (%s) and can be switched",
	async (byDefault) => {
		const fetchMock = stubFetch(200, { run: 1 });
		useFarm.setState({
			runDefaults: { ...runDefaults, browserChecks: byDefault },
		});
		const bag = openSeedBag(workItem(4, "ready-for-agent"));
		const projects = [{ ...widgets, browserSkill: "sign-in" }];
		act(() => useFarm.setState({ farm: { ...farm(), projects } }));
		const plant = () => {
			fireEvent.click(
				bag.getByRole("button", { name: "Plant and start work #4" }),
			);
			return screen.getByRole("checkbox", { name: "Browser checks" });
		};
		const sent = () =>
			sentTo(fetchMock, "/api/projects/1/work-items/4/work").body;

		const browserChecks = plant();
		expect(browserChecks).toHaveAttribute("aria-checked", `${byDefault}`);
		expect(browserChecks).not.toHaveAttribute("aria-disabled", "true");
		expect(browserChecks).not.toHaveAccessibleDescription();
		fireEvent.click(browserChecks);
		expect(browserChecks).toHaveAttribute("aria-checked", `${!byDefault}`);
		startRun();

		await waitFor(() => expect(sent().browserChecks).toBe(!byDefault));
	},
);

test("a triage run never asks for browser checks, whatever the factory default is", async () => {
	const fetchMock = stubFetch(200, { run: 1 });
	useFarm.setState({ runDefaults: { ...runDefaults, browserChecks: true } });
	const bag = openSeedBag(workItem(2, "needs-info"));
	const projects = [{ ...widgets, browserSkill: "sign-in" }];
	act(() => useFarm.setState({ farm: { ...farm(), projects } }));
	fireEvent.click(bag.getByRole("button", { name: "Plant for triage #2" }));
	startRun();
	await waitFor(() =>
		expect(
			sentTo(fetchMock, "/api/projects/1/work-items/2/triage").body,
		).toEqual(runSettings),
	);
});

test.each(["Cancel", "Escape"])(
	"%s in the run settings starts nothing and gives the focus back",
	async (way) => {
		const fetchMock = stubFetch(200, { run: 1 });
		const bag = openSeedBag(workItem(4, "ready-for-agent"));
		const plant = bag.getByRole("button", { name: "Plant and start work #4" });
		act(() => plant.focus());
		fireEvent.click(plant);
		const ask = screen.getByRole("dialog", { name: "Start work on #4" });
		await waitFor(() => expect(ask).toContainElement(focused()));

		if (way === "Escape") fireEvent.keyDown(focused(), { key: "Escape" });
		else fireEvent.click(within(ask).getByRole("button", { name: way }));

		expect(ask).not.toBeInTheDocument();
		await waitFor(() => expect(plant).toHaveFocus());
		expect(screen.getByRole("dialog", { name: /^Seed bag/ })).toBeVisible();
		expect(fetchMock).not.toHaveBeenCalled();
	},
);

test.each([
	["new", "triage"],
	["ready-for-human", "work"],
] as const)(
	"Plant on a %s seed asks first, then starts the chosen %s run",
	async (state, command) => {
		const fetchMock = stubFetch(200, { run: 1 });
		const bag = openSeedBag(workItem(3, state));
		fireEvent.click(bag.getByRole("button", { name: "Plant… #3" }));
		const ask = within(
			await screen.findByRole("dialog", { name: "Plant #3: triage or work?" }),
		);
		const triage = ask.getByRole("button", { name: "Run triage" });
		const work = ask.getByRole("button", { name: "Start work" });
		expect(triage).toHaveAttribute("aria-pressed", "true");
		expect(work).toHaveAttribute("aria-pressed", "false");
		expect(ask.queryByRole("combobox", { name: "Reviewers" })).toBeNull();
		if (command === "work") {
			fireEvent.click(work);
			expect(triage).toHaveAttribute("aria-pressed", "false");
			expect(work).toHaveAttribute("aria-pressed", "true");
			expect(ask.getByRole("combobox", { name: "Reviewers" })).toBeVisible();
		}
		expect(fetchMock).not.toHaveBeenCalled();
		startRun();

		await waitFor(() => expect(fetchMock).toHaveBeenCalledOnce());
		sentTo(fetchMock, `/api/projects/1/work-items/3/${command}`);
	},
);

test("a planted seed leaves the focus with the seed bag, which skips others' seeds", async () => {
	const fetchMock = stubFetch(200, { run: 1 });
	const bag = openSeedBag(
		workItem(4, "ready-for-agent"),
		workItem(5, "new", "other"),
	);
	expect(bag.queryByRole("button", { name: /#5/ })).toBeNull();
	const plant = bag.getByRole("button", { name: "Plant and start work #4" });
	act(() => plant.focus());
	fireEvent.click(plant);
	startRun();

	await waitFor(() => expect(plant).toHaveFocus());
	expect(fetchMock).toHaveBeenCalledOnce();
	const poll = farm().polls["1"];
	const workItems = [{ ...workItem(4, "working"), pending: true }];
	act(() =>
		useFarm.setState({
			farm: { ...farm(), polls: { "1": { ...poll, workItems } } },
		}),
	);
	expect(screen.getByRole("dialog", { name: /^Seed bag/ })).toHaveFocus();
});

test.each(["Cancel", "Escape", "Start run"])(
	"the seed bag gets the focus when its seed went away under the Plant dialog, closed by %s",
	async (end) => {
		stubFetch(200, { run: 1 });
		polled([workItem(4, "ready-for-agent")]);
		const seedBag = toolbarButton("Seed bag · 1");
		act(() => seedBag.focus());
		fireEvent.click(seedBag);
		const bag = screen.getByRole("dialog", { name: /^Seed bag/ });
		const plant = within(bag).getByRole("button", { name: /^Plant.* #4$/ });
		act(() => plant.focus());
		fireEvent.click(plant);
		const ask = screen.getByRole("dialog", { name: "Start work on #4" });
		await waitFor(() => expect(ask).toContainElement(focused()));

		pollBrings({ workItems: [] });
		expect(plant).not.toBeInTheDocument();
		// A choice draws the dialog again, now that the button is gone.
		await choose("Reviewers", "2");
		if (end === "Escape") fireEvent.keyDown(focused(), { key: end });
		else fireEvent.click(within(ask).getByRole("button", { name: end }));
		await waitFor(() => expect(ask).not.toBeInTheDocument());
		await act(async () => {});
		expect(bag).toHaveFocus();
	},
);

test("a Plant that fails shows the error in the seed bag", async () => {
	stubFetch(502, { error: "HTTP 403: Must have triage rights" });
	const bag = openSeedBag(workItem(2, "needs-info"));
	fireEvent.click(bag.getByRole("button", { name: "Plant for triage #2" }));
	startRun();
	expect(await bag.findByRole("alert")).toHaveTextContent(
		"#2: HTTP 403: Must have triage rights",
	);
});

test("a Plant that fails after the seed bag is closed shows the error on the farm", async () => {
	stubFetch(502, { error: "HTTP 403: Must have triage rights" });
	const bag = openSeedBag(workItem(2, "needs-info"));
	fireEvent.click(bag.getByRole("button", { name: "Plant for triage #2" }));
	startRun();
	fireEvent.click(bag.getByRole("button", { name: "Close the bag" }));

	const banner = await screen.findByRole("alert");
	expect(banner).toHaveTextContent("#2: HTTP 403: Must have triage rights");
	fireEvent.click(within(banner).getByRole("button", { name: "Dismiss" }));
	expect(screen.queryByRole("alert")).toBeNull();
});

const NO_FREE_FARMHAND = /^No farmhand is free/;

test("the run settings say that the run will wait only while no farmhand is free", () => {
	const bag = openSeedBag(workItem(2, "needs-info"));
	fireEvent.click(bag.getByRole("button", { name: "Plant for triage #2" }));
	expect(screen.queryByText(NO_FREE_FARMHAND)).toBeNull();

	const busy = { workItem: 7, project: 1, waitingOnDev: false, planted: true };
	const full = { limit: 1, busy: [{ ...busy, farmhand: 0 }] };
	act(() => useFarm.setState({ farm: { ...farm(), farmhands: full } }));
	const ask = screen.getByRole("dialog", { name: "Triage #2" });
	expect(within(ask).getByText(NO_FREE_FARMHAND)).toBeVisible();
	expect(within(ask).getByRole("button", { name: "Start run" })).toBeEnabled();
});

test("a waiting seed is marked and leaves the line by the keyboard", async () => {
	const fetchMock = stubFetch(409, { error: "The run is starting" });
	const seed = { ...workItem(2, "needs-info"), agentActive: true };
	const bag = openSeedBag(seed);
	const waiting: Run = { ...running, id: 9, stages: [], state: "waiting" };
	pollBrings({ runs: { "2": [waiting] } });
	expect(bag.getByText("Waiting for a farmhand")).toBeVisible();
	expect(bag.queryByRole("button", { name: /^Plant/ })).toBeNull();
	expect(bag.queryByRole("button", { name: /^Pause/ })).toBeNull();

	const popup = screen.getByRole("dialog", { name: /^Seed bag/ });
	await waitFor(() => expect(popup).toContainElement(focused()));
	const unPlant = bag.getByRole("button", { name: "Un-plant #2" });
	act(() => unPlant.focus());
	expect(unPlant).toHaveFocus();
	// What a browser sends for Enter on a focused button.
	fireEvent.click(unPlant, { detail: 0 });
	expect(await bag.findByRole("alert")).toHaveTextContent("is starting");
	expect(sentTo(fetchMock, "/api/runs/9/stop")).toEqual({
		method: "POST",
		body: {},
	});
	expect(unPlant).toHaveFocus();

	pollBrings({
		runs: { "2": [{ ...waiting, state: "stopped" }] },
		workItems: [workItem(2, "needs-info")],
	});
	expect(bag.queryByText("Waiting for a farmhand")).toBeNull();
	expect(
		bag.getByRole("button", { name: "Plant for triage #2" }),
	).toBeEnabled();
	expect(popup).toHaveFocus();
});

test("a work item on a plot is no seed, whatever its state is", () => {
	polled([workItem(2, "needs-info"), workItem(3, "new")], "ok", [2]);
	fireEvent.click(toolbarButton("Seed bag · 1"));
	const bag = screen.getByRole("dialog", { name: /^Seed bag · 1 / });
	expect(bag).toHaveTextContent("Item 3");
	expect(bag).not.toHaveTextContent("Item 2");
});

test("the warehouse lists Done work items, newest first, linked to the tracker", () => {
	polled([
		workItem(3, "done"),
		workItem(9, "done", "other"),
		workItem(4, "new"),
	]);
	fireEvent.click(toolbarButton("Warehouse · 2"));

	const rows = within(
		screen.getByRole("dialog", { name: /^Warehouse/ }),
	).getAllByRole("listitem");
	expect(rows.map((r) => r.textContent)).toEqual([
		"📦 #9 · done Item 9Read-only · assigned to someone",
		"📦 #3 · done Item 3",
	]);
	expect(within(rows[1]).getByRole("link")).toHaveAttribute(
		"href",
		"https://github.com/acme/widgets/issues/3",
	);
});

test("others' work items take no command, and Hide others' items takes only them out of both panels", () => {
	polled([
		workItem(1, "new"),
		workItem(2, "ready-for-agent", "mine"),
		workItem(3, "new", "other"),
		workItem(4, "done"),
		workItem(5, "done", "other"),
	]);
	fireEvent.click(toolbarButton("Seed bag · 3"));
	const bag = within(screen.getByRole("dialog", { name: /^Seed bag · 3 / }));
	const row = bag.getByText("Item 3").closest("li") as HTMLElement;
	expect(
		within(row)
			.getAllByRole("button")
			.map((b) => b.textContent),
	).toEqual(["Item 3"]);

	act(() => useFarm.setState({ hideOthers: true }));

	expect(row).not.toBeInTheDocument();
	expect(bag.getByText("Item 1")).toBeVisible();
	expect(bag.getByText("Item 2")).toBeVisible();
	fireEvent.click(bag.getByRole("button", { name: "Close the bag" }));
	expect(toolbarButton("Seed bag · 2")).toBeVisible();
	fireEvent.click(toolbarButton("Warehouse · 1"));
	const warehouse = screen.getByRole("dialog", { name: /^Warehouse · 1 / });
	expect(within(warehouse).getAllByRole("listitem")).toHaveLength(1);
	expect(warehouse).toHaveTextContent("Item 4");
});

const tagged = (number: number, ...labels: string[]) => ({
	...workItem(number, "done"),
	labels,
});

function openWarehouse(...items: WorkItem[]) {
	polled(items);
	fireEvent.click(toolbarButton(`Warehouse · ${items.length}`));
	return screen.getByRole("dialog", { name: /^Warehouse/ });
}

const rowsOf = (panel: HTMLElement) =>
	[...panel.querySelectorAll(".card-title")].map((title) => title.textContent);

async function toggleTags(...tags: string[]) {
	const trigger = screen.getByRole("combobox", { name: "Tags" });
	fireEvent.click(trigger);
	for (const tag of tags) {
		const option = await screen.findByRole("option", { name: tag });
		fireEvent.pointerDown(option);
		fireEvent.click(option);
	}
	fireEvent.keyDown(focused(), { key: "Escape" });
	await waitFor(() => expect(screen.queryAllByRole("option")).toEqual([]));
}

test("the tag filter takes any of its tags, or all of them once it is switched to and", async () => {
	stubFetch(200, {});
	const warehouse = openWarehouse(
		tagged(1, "bug"),
		tagged(2, "bug", "ui"),
		tagged(3, "ui"),
		tagged(4),
	);
	expect(warehouse).not.toHaveTextContent("Filtered");

	await toggleTags("bug", "ui");
	expect(rowsOf(warehouse)).toEqual(["Item 3", "Item 2", "Item 1"]);
	expect(warehouse).toHaveTextContent("Filtered: 3 of 4 shown");

	await choose("Match", "and (all of them)");
	expect(rowsOf(warehouse)).toEqual(["Item 2"]);
	fireEvent.click(screen.getByRole("button", { name: "Close the warehouse" }));
	expect(toolbarButton("Warehouse · 4")).toBeVisible();
});

test("the tag filter offers the tags of its own panel without the triage tags", async () => {
	polled([
		{ ...workItem(1, "needs-info"), labels: ["ui", "needs-info", "api"] },
		{ ...workItem(2, "new"), labels: ["ui", "needs-triage"] },
		tagged(3, "released"),
	]);
	fireEvent.click(toolbarButton("Seed bag · 2"));
	fireEvent.click(screen.getByRole("combobox", { name: "Tags" }));
	const offered = await screen.findAllByRole("option");
	expect(offered.map((option) => option.textContent)).toEqual(["api", "ui"]);
});

test("the id filter matches any part of the id, together with the tags, and one button clears both", async () => {
	stubFetch(200, {});
	const warehouse = openWarehouse(
		tagged(12, "bug"),
		tagged(312, "ui"),
		tagged(125, "ui"),
		tagged(7, "ui"),
	);
	fill("Work item id", "#12");
	expect(screen.getByLabelText("Work item id")).toHaveValue("12");
	expect(rowsOf(warehouse)).toEqual(["Item 312", "Item 125", "Item 12"]);

	await toggleTags("ui");
	expect(rowsOf(warehouse)).toEqual(["Item 312", "Item 125"]);

	const clear = screen.getByRole("button", { name: "Clear filters" });
	act(() => clear.focus());
	fireEvent.click(clear);
	expect(rowsOf(warehouse)).toHaveLength(4);
	expect(warehouse).not.toHaveTextContent("Filtered");
	expect(screen.getByLabelText("Work item id")).toHaveValue("");
	expect(screen.getByRole("combobox", { name: "Tags" })).toHaveTextContent(
		"No tags chosen",
	);
	expect(warehouse).toHaveFocus();
	const cleared = { tags: [], match: "or", id: "" };
	await waitFor(() =>
		expect(useFarm.getState().filters["1"]?.warehouse).toEqual(cleared),
	);
});

test("a saved filter is on when its own panel opens, with a tag that no work item carries any more", async () => {
	stubFetch(200, {});
	const filters = {
		"1": { warehouse: { tags: ["gone"], match: "or" as const, id: "" } },
		"2": { "seed-bag": { tags: [], match: "or" as const, id: "9" } },
	};
	useFarm.setState({ filters });
	polled([workItem(1, "new"), tagged(2, "bug")]);
	fireEvent.click(toolbarButton("Seed bag · 1"));
	const bag = screen.getByRole("dialog", { name: /^Seed bag/ });
	expect(rowsOf(bag)).toEqual(["Item 1"]);
	fireEvent.click(within(bag).getByRole("button", { name: "Close the bag" }));

	fireEvent.click(toolbarButton("Warehouse · 1"));
	const warehouse = screen.getByRole("dialog", { name: /^Warehouse/ });
	expect(rowsOf(warehouse)).toEqual([]);
	expect(warehouse).toHaveTextContent("Filtered: 0 of 1 shown");
	expect(screen.getByRole("combobox", { name: "Tags" })).toHaveTextContent(
		"gone",
	);

	await toggleTags("gone");
	expect(rowsOf(warehouse)).toEqual(["Item 2"]);
});

test("each change of a filter is one save, typing waits for a pause, and a snapshot in between undoes nothing", async () => {
	const fetchMock = stubFetch(200, {});
	const warehouse = openWarehouse(tagged(12, "bug"), tagged(7, "bug"));
	const saves = () =>
		fetchMock.mock.calls.map((call) => {
			const [url, init] = call as unknown as [string, RequestInit];
			return [url, init.method, JSON.parse(init.body as string)];
		});
	const route = "/api/projects/1/filters/warehouse";

	fill("Work item id", "1");
	fill("Work item id", "12");
	act(() => useFarm.setState({ filters: {} }));
	expect(rowsOf(warehouse)).toEqual(["Item 12"]);
	expect(fetchMock).not.toHaveBeenCalled();
	fireEvent.click(screen.getByRole("button", { name: "Close the warehouse" }));

	const typed = { tags: [], match: "or", id: "12" };
	await waitFor(() => expect(saves()).toEqual([[route, "PUT", typed]]));
	await waitFor(() =>
		expect(useFarm.getState().filters["1"]?.warehouse).toEqual(typed),
	);

	fireEvent.click(toolbarButton("Warehouse · 2"));
	await toggleTags("bug");
	const both = { ...typed, tags: ["bug"] };
	await waitFor(() =>
		expect(saves()).toEqual([
			[route, "PUT", typed],
			[route, "PUT", both],
		]),
	);
});

test("a filter that is not saved stays on and says why, also after a look at another project", async () => {
	stubFetch(500, { error: "not saved: disk full" });
	openWarehouse(tagged(12), tagged(7));
	const warehouse = () => screen.getByRole("dialog", { name: /^Warehouse/ });
	fill("Work item id", "12");
	const why = "Saving the filter failed. not saved: disk full";
	expect(await within(warehouse()).findByRole("alert")).toHaveTextContent(why);
	expect(rowsOf(warehouse())).toEqual(["Item 12"]);

	const { polls } = farm();
	act(() =>
		useFarm.setState({
			farm: {
				...farm(),
				projects: [widgets, gadgets],
				polls: { "2": polls[1] },
			},
			path: "/projects/2",
		}),
	);
	expect(rowsOf(warehouse())).toEqual(["Item 12", "Item 7"]);
	expect(warehouse()).not.toHaveTextContent(why);

	act(() =>
		useFarm.setState({ farm: { ...farm(), polls }, path: "/projects/1" }),
	);
	expect(rowsOf(warehouse())).toEqual(["Item 12"]);
	expect(warehouse()).toHaveTextContent(why);
});

test("a tag that no work item carries keeps its option, and so the focus, once it is unticked", async () => {
	stubFetch(200, {});
	const gone = { tags: ["gone"], match: "or" as const, id: "" };
	useFarm.setState({ filters: { "1": { warehouse: gone } } });
	openWarehouse(tagged(1));
	fireEvent.click(screen.getByRole("combobox", { name: "Tags" }));
	const option = await screen.findByRole("option", { name: "gone" });
	expect(option).toHaveAttribute("aria-selected", "true");

	fireEvent.pointerDown(option);
	fireEvent.click(option);

	expect(option).toBeInTheDocument();
	expect(option).toHaveAttribute("aria-selected", "false");
});

test("Edit project does not take the place of the seed bag", () => {
	const complaint = vi.spyOn(console, "error").mockReturnValue();
	polled([workItem(1, "new")]);
	fireEvent.click(screen.getByRole("button", { name: "Edit project" }));
	expect(screen.getByRole("dialog", { name: /Edit/ })).toBeVisible();
	expect(complaint).not.toHaveBeenCalled();
	complaint.mockRestore();
});

test("clicking the barn opens the warehouse", () => {
	polled([workItem(3, "done")]);
	const farm = within(screen.getByRole("main"));
	fireEvent.click(farm.getAllByRole("button", { name: "Warehouse · 1" })[0]);
	expect(screen.getByRole("dialog", { name: /^Warehouse/ })).toBeVisible();
});

test("clicking the shed opens the seed bag", () => {
	polled([workItem(1, "new"), workItem(2, "needs-info"), workItem(3, "done")]);
	const farm = within(screen.getByRole("main"));
	fireEvent.click(farm.getAllByRole("button", { name: "Seed bag · 2" })[0]);
	expect(screen.getByRole("dialog", { name: /^Seed bag/ })).toBeVisible();
});

test("each plot has a sign with its work item, or says bare soil", () => {
	polled([workItem(9, "working")], "ok", [9, null]);
	expect(screen.getByText("#9 Item 9")).toBeVisible();
	expect(screen.getByText("Working · no agent")).toBeVisible();
	expect(screen.getAllByText("Bare soil")).toHaveLength(1);
});

test("the seed bag and warehouse show no count before the first poll", () => {
	polled(null, "waiting");
	expect(screen.getAllByRole("button", { name: "Seed bag" })).toHaveLength(2);
	expect(screen.getAllByRole("button", { name: "Warehouse" })).toHaveLength(2);
});

test("a failed poll shows the stale banner, the first poll too", () => {
	polled(null, "failed");
	expect(screen.getByRole("status")).toHaveTextContent("Tracker data is stale");
});

test("a good poll shows no banner", () => {
	polled([]);
	expect(screen.queryByRole("status")).toBeNull();
});

test("before the first poll the farm says it is waiting", () => {
	polled(null, "waiting");
	expect(screen.getByRole("status")).toHaveTextContent(
		"Waiting for the first poll",
	);
});

test("the toolbar's Source link opens the product's repository in a new tab", () => {
	polled([]);
	const source = screen.getByRole("link", { name: "Source" });
	expect(source).toHaveAttribute(
		"href",
		"https://github.com/kurokeita/agents_farm",
	);
	expect(source).toHaveAttribute("target", "_blank");
});

test("the Farmhands pane edits the factory's run defaults, and the next dialog has them", async () => {
	const fetchMock = stubFetch(200, {});
	polled([workItem(4, "ready-for-agent")]);
	fireEvent.click(toolbarButton("Farmhands"));
	const pane = screen.getByRole("dialog", { name: "Farmhands" });
	const shown = within(pane).getAllByRole("combobox");
	expect(shown.map((c) => c.textContent)).toEqual([
		"3",
		"opus",
		"unset",
		"sonnet",
		"unset",
	]);
	const browserChecks = screen.getByRole("checkbox", {
		name: "Browser checks",
	});
	expect(browserChecks).not.toBeChecked();

	await choose("Reviewers", "1");
	fireEvent.click(browserChecks);
	await choose("Doing model", "fable");
	await choose("Doing effort", "low");
	fireEvent.click(screen.getByRole("button", { name: "Save" }));

	await waitFor(() => expect(pane).not.toBeInTheDocument());
	expect(sentTo(fetchMock, "/api/run-defaults")).toEqual({
		method: "PUT",
		body: {
			reviewerCount: 1,
			browserChecks: true,
			judging: { model: "opus", effort: null },
			doing: { model: "fable", effort: "low" },
		},
	});
	fireEvent.click(toolbarButton("Seed bag · 1"));
	fireEvent.click(screen.getByRole("button", { name: /^Plant and start/ }));
	expect(screen.getByRole("combobox", { name: "Reviewers" })).toHaveTextContent(
		"1",
	);
});

test("the Farmhands pane saves the tab title prefix, and the title shows what the factory stored", async () => {
	const fetchMock = stubFetch(200, { tabTitlePrefix: "My Farm" });
	polled([]);
	fireEvent.click(toolbarButton("Farmhands"));
	const pane = screen.getByRole("dialog", { name: "Farmhands" });
	const field = screen.getByRole("textbox", { name: "Tab title prefix" });
	expect(field).toHaveValue("Agents Farm");

	fireEvent.change(field, { target: { value: " My Farm " } });
	fireEvent.click(screen.getByRole("button", { name: "Save" }));

	await waitFor(() => expect(pane).not.toBeInTheDocument());
	expect(sentTo(fetchMock, "/api/tab-title-prefix")).toEqual({
		method: "PUT",
		body: { tabTitlePrefix: " My Farm " },
	});
	expect(document.title).toBe("My Farm ● Widgets");
});

test("the Farmhands pane saves Hide others' items by itself, and stays open when only that fails", async () => {
	const fetchMock = stubFetch(200, {});
	polled([workItem(1, "new", "other")]);
	fireEvent.click(toolbarButton("Farmhands"));
	const pane = screen.getByRole("dialog", { name: "Farmhands" });
	const hide = screen.getByRole("checkbox", { name: "Hide others' items" });
	expect(hide).not.toBeChecked();
	fireEvent.click(hide);

	fetchMock.mockImplementation(async (url) =>
		url === "/api/hide-others"
			? Response.json({ error: "not saved: disk full" }, { status: 500 })
			: Response.json({}),
	);
	fireEvent.click(screen.getByRole("button", { name: "Save" }));
	expect(await screen.findByRole("alert")).toHaveTextContent("disk full");
	expect(hide).toBeChecked();
	expect(useFarm.getState().hideOthers).toBe(false);

	fetchMock.mockImplementation(async () => Response.json({}));
	fireEvent.click(screen.getByRole("button", { name: "Save" }));
	await waitFor(() => expect(pane).not.toBeInTheDocument());
	expect(sentTo(fetchMock, "/api/hide-others")).toEqual({
		method: "PUT",
		body: { hideOthers: true },
	});
	expect(toolbarButton("Seed bag · 0")).toBeVisible();
});

test("the Farmhands pane saves the farmhand limit by itself, and stays open when only that fails", async () => {
	const fetchMock = stubFetch(200, {});
	const range = "The farmhand limit is a whole number from 1 to 30";
	fetchMock.mockImplementation(async (url) =>
		url === "/api/farmhand-limit"
			? Response.json({ error: range }, { status: 400 })
			: Response.json({}),
	);
	useFarm.setState({ maxFarmhands: 30 });
	polled([]);
	fireEvent.click(toolbarButton("Farmhands"));
	const pane = screen.getByRole("dialog", { name: "Farmhands" });
	const field = screen.getByRole("spinbutton", { name: "Farmhand limit" });
	expect(field).toHaveValue(12);
	expect(field).toHaveAttribute("min", "1");
	expect(field).toHaveAttribute("max", "30");

	fireEvent.change(field, { target: { value: "31" } });
	fireEvent.click(screen.getByRole("button", { name: "Save" }));
	expect(await screen.findByRole("alert")).toHaveTextContent(range);
	expect(field).toHaveValue(31);
	expect(sentTo(fetchMock, "/api/run-defaults").method).toBe("PUT");

	fetchMock.mockClear();
	fetchMock.mockImplementation(async () => Response.json({}));
	fireEvent.change(field, { target: { value: "2" } });
	fireEvent.click(screen.getByRole("button", { name: "Save" }));
	await waitFor(() => expect(pane).not.toBeInTheDocument());
	expect(sentTo(fetchMock, "/api/farmhand-limit")).toEqual({
		method: "PUT",
		body: { farmhandLimit: 2 },
	});
});

test("the Farmhands pane opens only once the factory's run defaults are known", () => {
	useFarm.setState({ live: false });
	polled([]);
	const button = toolbarButton("Farmhands");
	fireEvent.click(button);
	expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

	const stored = { ...runDefaults, reviewerCount: 1 };
	act(() => useFarm.setState({ live: true, runDefaults: stored }));
	fireEvent.click(button);
	expect(screen.getByRole("combobox", { name: "Reviewers" })).toHaveTextContent(
		"1",
	);
	act(() => useFarm.setState({ live: false }));
	expect(screen.getByRole("dialog", { name: "Farmhands" })).toBeVisible();
});

test("a failed save keeps the Farmhands pane open, and Escape closes it and drops the changes", async () => {
	stubFetch(500, { error: "not saved: disk full" });
	polled([]);
	const button = toolbarButton("Farmhands");
	act(() => button.focus());
	fireEvent.click(button);
	const pane = screen.getByRole("dialog", { name: "Farmhands" });
	await waitFor(() => expect(pane).toContainElement(focused()));
	await choose("Reviewers", "5");
	fireEvent.click(screen.getByRole("button", { name: "Save" }));
	expect(await screen.findByRole("alert")).toHaveTextContent("disk full");

	fireEvent.keyDown(focused(), { key: "Escape" });

	await waitFor(() => expect(button).toHaveFocus());
	expect(pane).not.toBeInTheDocument();
	fireEvent.click(button);
	expect(screen.getByRole("combobox", { name: "Reviewers" })).toHaveTextContent(
		"3",
	);
});

test("the top bar says so while tracker writes are off", () => {
	render(<App reconnect={() => {}} />);
	expect(screen.queryByText("Tracker writes off")).toBeNull();
	act(() => useFarm.setState({ trackerWrites: false }));
	expect(screen.getByText("Tracker writes off")).toBeVisible();
	act(() => useFarm.setState({ trackerWrites: true }));
	expect(screen.queryByText("Tracker writes off")).toBeNull();
});
