import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { type ReactNode, useState } from "react";
import type { WorkItem } from "./store";

const SEED_GROUPS = [
	{ state: "new", label: "New", plant: "Plant…" },
	{ state: "needs-info", label: "Needs-info", plant: "Plant for triage" },
	{ state: "ready-for-human", label: "Ready-for-human", plant: "Plant…" },
	{
		state: "ready-for-agent",
		label: "Ready-for-agent",
		plant: "Plant and start work",
	},
] as const;

const NO_WORK_YET = "Working runs are not built yet";

export const isSeed = (item: WorkItem) =>
	SEED_GROUPS.some((group) => group.state === item.state);

type PanelProps = { open: boolean; onClose: () => void; items: WorkItem[] };

function Panel({
	icon,
	title,
	close,
	className,
	open,
	onClose,
	children,
}: {
	icon: string;
	title: string;
	close: string;
	className: string;
	open: boolean;
	onClose: () => void;
	children: ReactNode;
}) {
	return (
		<Dialog.Root open={open} onOpenChange={(next) => !next && onClose()}>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop" />
				<Dialog.Popup className={`dialog panel ${className}`}>
					<Dialog.Title>
						<span aria-hidden="true">{icon} </span>
						{title}
					</Dialog.Title>
					{children}
					<Button className="pixel-button" onClick={onClose}>
						{close}
					</Button>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}

function Card({
	item,
	icon,
	note,
	children,
}: {
	item: WorkItem;
	icon?: string;
	note?: string;
	children?: ReactNode;
}) {
	return (
		<li className="card">
			<a href={item.url} target="_blank" rel="noreferrer">
				<small>
					{icon && <span aria-hidden="true">{icon} </span>}#{item.number}
					{note}
				</small>{" "}
				{item.title}
			</a>
			{children}
		</li>
	);
}

function PlantDialog({
	seed,
	onClose,
	onStart,
}: {
	seed: WorkItem;
	onClose: () => void;
	onStart: () => void;
}) {
	return (
		<Dialog.Root open onOpenChange={(next) => !next && onClose()}>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop" forceRender />
				<Dialog.Popup className="dialog plant-dialog">
					<Dialog.Title>Plant #{seed.number}: triage or work?</Dialog.Title>
					<div className="plant-choice">
						<Button className="pixel-button go" aria-pressed="true">
							<span aria-hidden="true">🌱 </span>Run triage
						</Button>
						<Button className="pixel-button" disabled title={NO_WORK_YET}>
							<span aria-hidden="true">🌿 </span>Start work
						</Button>
					</div>
					<div className="form-actions">
						<Button className="pixel-button" onClick={onClose}>
							Cancel
						</Button>
						<Button className="pixel-button go" onClick={onStart}>
							Start run
						</Button>
					</div>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}

export function SeedBag({
	projectId,
	items,
	...props
}: PanelProps & { projectId: number | undefined }) {
	const [error, setError] = useState<string>();
	const [asking, setAsking] = useState<WorkItem>();

	async function triage(seed: WorkItem) {
		setAsking(undefined);
		setError(undefined);
		try {
			const res = await fetch(
				`/api/projects/${projectId}/work-items/${seed.number}/triage`,
				{
					method: "POST",
					headers: { "content-type": "application/json" },
					body: "{}",
				},
			);
			if (!res.ok) setError(`#${seed.number}: ${(await res.json()).error}`);
		} catch {
			setError(`#${seed.number}: Could not reach the factory.`);
		}
	}

	return (
		<Panel
			icon="🌰"
			title={`Seed bag · ${items.filter(isSeed).length} items not planted yet`}
			close="Close the bag"
			className="seed-bag"
			{...props}
		>
			{error && (
				<p className="form-error" role="alert">
					{error}
				</p>
			)}
			<div className="seed-groups">
				{SEED_GROUPS.map(({ state, label, plant }) => {
					const seeds = items.filter((w) => w.state === state);
					return (
						<section key={state} aria-label={label} className="seed-group">
							<h3>
								{label} · {seeds.length}
							</h3>
							<ul className="cards">
								{seeds.map((seed) => (
									<Card key={seed.number} item={seed}>
										{seed.owner === "other" ? (
											<small>Not yours to plant</small>
										) : (
											<Button
												className="pixel-button go tiny"
												aria-label={`${plant} #${seed.number}`}
												disabled={state === "ready-for-agent"}
												title={
													state === "ready-for-agent" ? NO_WORK_YET : undefined
												}
												onClick={() =>
													state === "needs-info"
														? triage(seed)
														: setAsking(seed)
												}
											>
												{plant}
											</Button>
										)}
									</Card>
								))}
							</ul>
						</section>
					);
				})}
			</div>
			{asking && (
				<PlantDialog
					seed={asking}
					onClose={() => setAsking(undefined)}
					onStart={() => triage(asking)}
				/>
			)}
		</Panel>
	);
}

export function Warehouse({ items, ...props }: PanelProps) {
	const done = items
		.filter((w) => w.state === "done")
		.sort((a, b) => b.number - a.number);
	return (
		<Panel
			icon="🏚"
			title={`Warehouse · ${done.length} done items`}
			close="Close the warehouse"
			className="warehouse"
			{...props}
		>
			<ul className="cards">
				{done.map((w) => (
					<Card
						key={w.number}
						item={w}
						icon="📦"
						note={w.owner === "other" ? " · done · read-only" : " · done"}
					/>
				))}
			</ul>
		</Panel>
	);
}
