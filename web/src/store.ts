import { create } from "zustand";

export type Project = {
	id: number;
	name: string;
	tracker: "github" | "azure_devops";
	trackerUrl: string;
	clonePath: string;
	repoUrl: string;
};

export type Snapshot = {
	farm: { projects: Project[] };
	inbox: unknown[];
};

type FarmState = Snapshot & {
	live: boolean;
	path: string;
};

export const useFarm = create<FarmState>(() => ({
	farm: { projects: [] },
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
