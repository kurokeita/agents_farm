import { create } from "zustand";

export type Project = {
	id: number;
	name: string;
	tracker: "github" | "azure_devops";
	trackerUrl: string;
	clonePath: string;
	repoUrl: string;
};

export type WorkItem = {
	number: number;
	title: string;
	url: string;
	labels: string[];
	assignees: string[];
	state:
		| "new"
		| "needs-info"
		| "ready-for-agent"
		| "ready-for-human"
		| "working"
		| "drafted"
		| "ready-for-merge"
		| "done";
	owner: "mine" | "unassigned" | "other";
	noAgent: boolean;
};

export type Poll = {
	status: "waiting" | "failed" | "ok";
	workItems: WorkItem[] | null;
	plots: (number | null)[];
};

export type Snapshot = {
	farm: { projects: Project[]; polls: Record<string, Poll> };
	inbox: unknown[];
};

type FarmState = Snapshot & {
	live: boolean;
	path: string;
};

export const useFarm = create<FarmState>(() => ({
	farm: { projects: [], polls: {} },
	inbox: [],
	live: false,
	path: location.pathname,
}));

export function navigate(path: string) {
	history.pushState(null, "", path);
	useFarm.setState({ path });
}

export function upsertProject(project: Project) {
	useFarm.setState((s) => {
		const others = s.farm.projects.filter((p) => p.id !== project.id);
		const projects = [...others, project].sort((a, b) => a.id - b.id);
		return { farm: { ...s.farm, projects } };
	});
}

export function activeProject({ farm, path }: FarmState): Project | undefined {
	const id = Number(/^\/projects\/(\d+)$/.exec(path)?.[1]);
	return farm.projects.find((p) => p.id === id) ?? farm.projects[0];
}
