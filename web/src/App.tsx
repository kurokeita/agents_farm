import { Button } from "@base-ui/react/button";
import { useState } from "react";
import { Farm } from "./Farm";
import { isSeed, SeedBag, Warehouse } from "./Panels";
import { ProjectDialog } from "./ProjectDialog";
import { activeProject, navigate, useFarm, type WorkItem } from "./store";

export function App({ reconnect }: { reconnect: () => void }) {
	const live = useFarm((s) => s.live);
	const projects = useFarm((s) => s.farm.projects);
	const active = useFarm(activeProject);
	const poll = useFarm((s) => (active ? s.farm.polls[active.id] : undefined));
	const farmhands = useFarm((s) => s.farm.farmhands);
	const items = poll?.workItems ?? [];
	const [dialog, setDialog] = useState<"add" | "edit" | null>(null);
	const [panel, setPanel] = useState<"seeds" | "warehouse" | null>(null);
	const open = dialog !== null || (live && projects.length === 0);
	const mode = dialog ?? "add";
	const counted = (label: string, belongs: (item: WorkItem) => boolean) =>
		poll?.workItems ? `${label} · ${items.filter(belongs).length}` : label;
	const seedsLabel = counted("Seed bag", isSeed);
	const warehouseLabel = counted("Warehouse", (w) => w.state === "done");

	return (
		<>
			<header className="top-bar">
				<h1>
					<span aria-hidden="true">🌻 </span>agents_farm
				</h1>
				<div className="tabs" role="tablist" aria-label="Projects">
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
				</div>
				{active && (
					<Button
						className="pixel-button"
						aria-label="Edit project"
						onClick={() => setDialog("edit")}
					>
						⚙
					</Button>
				)}
				<Button
					className="pixel-button"
					aria-label="Add project"
					onClick={() => setDialog("add")}
				>
					+
				</Button>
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
				{active && (
					<div className="scene">
						<Farm
							key={active.id}
							project={active.id}
							name={active.name}
							poll={poll}
							farmhands={farmhands}
							seedsLabel={seedsLabel}
							warehouseLabel={warehouseLabel}
							onOpen={setPanel}
						/>
					</div>
				)}
				<footer className="toolbar">
					<Button className="pixel-button go" onClick={() => setPanel("seeds")}>
						<span aria-hidden="true">🌰 </span>
						{seedsLabel}
					</Button>
					<Button
						className="pixel-button"
						onClick={() => setPanel("warehouse")}
					>
						<span aria-hidden="true">🏚 </span>
						{warehouseLabel}
					</Button>
					<a
						className="source"
						href="https://github.com/kurokeita/agents_farm"
						target="_blank"
						rel="noreferrer"
					>
						Source
					</a>
				</footer>
			</main>
			<SeedBag
				key={active?.id}
				projectId={active?.id}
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
