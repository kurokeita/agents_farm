import { Button } from "@base-ui/react/button";
import { useState } from "react";
import { ProjectDialog } from "./ProjectDialog";
import { activeProject, navigate, useFarm } from "./store";

export function App({ reconnect }: { reconnect: () => void }) {
	const live = useFarm((s) => s.live);
	const projects = useFarm((s) => s.farm.projects);
	const active = useFarm(activeProject);
	const [dialog, setDialog] = useState<"add" | "edit" | null>(null);
	const open = dialog !== null || (live && projects.length === 0);
	const mode = dialog ?? "add";

	return (
		<>
			<header className="top-bar" role="tablist" aria-label="Projects">
				{projects.map((p) => (
					<Button
						key={p.id}
						role="tab"
						aria-selected={p.id === active?.id}
						className="pixel-button tab"
						onClick={() => navigate(`/projects/${p.id}`)}
					>
						{p.name}
					</Button>
				))}
				<Button
					className="pixel-button"
					aria-label="Add project"
					onClick={() => setDialog("add")}
				>
					+
				</Button>
				{active && (
					<Button
						className="pixel-button"
						aria-label="Edit project"
						onClick={() => setDialog("edit")}
					>
						⚙
					</Button>
				)}
			</header>
			<main className="farm">
				{!live && (
					<div className="banner" role="status">
						Reconnecting to the factory…
						<Button className="pixel-button" onClick={reconnect}>
							Retry now
						</Button>
					</div>
				)}
				{active && <h1>{active.name}</h1>}
			</main>
			<ProjectDialog
				key={mode === "edit" ? `edit-${active?.id}` : "add"}
				open={open}
				project={mode === "edit" ? active : undefined}
				onClose={() => setDialog(null)}
				onWarned={() => setDialog(mode)}
			/>
		</>
	);
}
