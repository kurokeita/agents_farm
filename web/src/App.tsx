import { Button } from "@base-ui/react/button";
import { useState } from "react";
import { Farm } from "./Farm";
import { SeedBag, Warehouse } from "./Panels";
import { ProjectDialog } from "./ProjectDialog";
import { activeProject, navigate, useFarm } from "./store";

export function App({ reconnect }: { reconnect: () => void }) {
	const live = useFarm((s) => s.live);
	const projects = useFarm((s) => s.farm.projects);
	const active = useFarm(activeProject);
	const poll = useFarm((s) => (active ? s.farm.polls[active.id] : undefined));
	const items = poll?.workItems ?? [];
	const [dialog, setDialog] = useState<"add" | "edit" | null>(null);
	const [panel, setPanel] = useState<"seeds" | "warehouse" | null>(null);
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
				{live && poll && poll.status !== "ok" && (
					<div className="banner" role="status">
						{poll.status === "failed"
							? "Tracker data is stale: the last poll failed."
							: "Waiting for the first poll…"}
					</div>
				)}
				{active && <Farm name={active.name} poll={poll} onOpen={setPanel} />}
			</main>
			<footer className="toolbar">
				<Button className="pixel-button" onClick={() => setPanel("seeds")}>
					Seed bag
				</Button>
				<Button className="pixel-button" onClick={() => setPanel("warehouse")}>
					Warehouse
				</Button>
				<a className="source" href="https://github.com/kurokeita/agents_farm">
					Source
				</a>
			</footer>
			<SeedBag
				open={panel === "seeds"}
				onClose={() => setPanel(null)}
				items={items}
			/>
			<Warehouse
				open={panel === "warehouse"}
				onClose={() => setPanel(null)}
				items={items}
			/>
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
