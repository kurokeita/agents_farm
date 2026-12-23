import type { Project, WorkItem } from "./store";

export const widgets: Project = {
	id: 1,
	name: "Widgets",
	tracker: "github",
	trackerUrl: "https://github.com/acme/widgets",
	clonePath: "/work/widgets",
	repoUrl: "https://github.com/acme/widgets.git",
	qualityGateCommands: [],
	branchNameTemplate: "{kind}/{id}-{slug}",
	environmentVariables: [],
	worktreeSetup: null,
	areaPath: "",
	iteration: "current",
	team: "",
};
export const gadgets: Project = { ...widgets, id: 2, name: "Gadgets" };

export const jsonPost = {
	method: "POST",
	headers: { "content-type": "application/json" },
	body: "{}",
};

export function item({
	number = 7,
	...changes
}: Partial<WorkItem> = {}): WorkItem {
	return {
		number,
		title: "Add a farewell",
		url: `https://github.com/acme/widgets/issues/${number}`,
		kind: "Issue",
		body: "",
		bodyFormat: "markdown",
		labels: [],
		assignees: [],
		state: "new",
		owner: "unassigned",
		agentActive: false,
		pending: false,
		...changes,
	};
}
