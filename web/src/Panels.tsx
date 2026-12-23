import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { type ReactNode, useState } from "react";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";
import { MoveMenu } from "./MoveMenu";
import { type MoveAction, postCommand, type WorkItem } from "./store";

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

type StartCommand = "triage" | "work";

export const isSeed = (item: WorkItem) =>
	SEED_GROUPS.some((group) => group.state === item.state);

type OpenItem = (number: number) => void;
type PanelProps = {
	open: boolean;
	onClose: () => void;
	items: WorkItem[];
	onOpenItem: OpenItem;
	/** The card that gets the focus when the panel returns from the detail pane. */
	focusItem: number | undefined;
};

const cardId = (number: number | undefined) => `card-${number}`;

function Panel({
	icon,
	title,
	close,
	className,
	open,
	onClose,
	focusItem,
	children,
}: Pick<PanelProps, "open" | "onClose" | "focusItem"> & {
	icon: string;
	title: string;
	close: string;
	className: string;
	children: ReactNode;
}) {
	return (
		<Dialog.Root open={open} onOpenChange={(next) => !next && onClose()}>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop" />
				<Dialog.Popup
					className={`dialog panel ${className}`}
					initialFocus={() =>
						document.getElementById(cardId(focusItem)) ?? true
					}
				>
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
	onOpenItem,
	children,
}: {
	item: WorkItem;
	onOpenItem: OpenItem;
	icon?: string;
	note?: string;
	children?: ReactNode;
}) {
	return (
		<li ref={passFocusOn} className="card">
			<small>
				{icon && <span aria-hidden="true">{icon} </span>}
				<a href={item.url} target="_blank" rel="noreferrer">
					#{item.number}
				</a>
				{note}
			</small>{" "}
			<Button
				id={cardId(item.number)}
				className="card-title"
				onClick={() => onOpenItem(item.number)}
			>
				{item.title}
			</Button>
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
	onStart: (command: StartCommand) => void;
}) {
	const [command, setCommand] = useState<StartCommand>("triage");
	const choice = (of: StartCommand) => ({
		className: `pixel-button ${command === of ? "go" : ""}`,
		"aria-pressed": command === of,
		onClick: () => setCommand(of),
	});
	return (
		<Dialog.Root open onOpenChange={(next) => !next && onClose()}>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop" forceRender />
				<Dialog.Popup className="dialog plant-dialog">
					<Dialog.Title>Plant #{seed.number}: triage or work?</Dialog.Title>
					<div className="plant-choice">
						<Button {...choice("triage")}>
							<span aria-hidden="true">🌱 </span>Run triage
						</Button>
						<Button {...choice("work")}>
							<span aria-hidden="true">🌿 </span>Start work
						</Button>
					</div>
					<div className="form-actions">
						<Button className="pixel-button" onClick={onClose}>
							Cancel
						</Button>
						<Button
							className="pixel-button go"
							onClick={() => onStart(command)}
						>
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
	onOpenItem,
	error,
	onError,
	...props
}: PanelProps & {
	projectId: number | undefined;
	/** Of the last command. The caller holds it, since one can fail after the bag is closed. */
	error: string | undefined;
	onError: (error: string | undefined) => void;
}) {
	const [asking, setAsking] = useState<WorkItem>();

	async function start(seed: WorkItem, command: StartCommand) {
		setAsking(undefined);
		onError(undefined);
		const failure = await postCommand(projectId, seed.number, command);
		if (failure) onError(`Plant failed. #${seed.number}: ${failure}`);
	}

	async function move(seed: WorkItem, action: MoveAction) {
		onError(undefined);
		const failure = await postCommand(projectId, seed.number, "move", {
			action,
		});
		if (failure) onError(`Move failed. #${seed.number}: ${failure}`);
	}

	function plantSeed(seed: WorkItem) {
		if (seed.state === "needs-info") start(seed, "triage");
		else if (seed.state === "ready-for-agent") start(seed, "work");
		else setAsking(seed);
	}

	return (
		<Panel
			icon="🌰"
			title={`Seed bag · ${items.filter(isSeed).length} items not planted yet`}
			close="Close the bag"
			className="seed-bag"
			{...props}
		>
			<FormError error={error} />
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
									<Card key={seed.number} item={seed} onOpenItem={onOpenItem}>
										{seed.owner === "other" && (
											<small>Not yours to plant</small>
										)}
										{seed.pending && <small>Writing to tracker…</small>}
										{seed.owner !== "other" && !seed.pending && (
											<span ref={passFocusOn} className="card-actions">
												<Button
													className="pixel-button go tiny"
													aria-label={`${plant} #${seed.number}`}
													onClick={() => plantSeed(seed)}
												>
													{plant}
												</Button>
												<MoveMenu
													item={seed}
													onMove={(action) => move(seed, action)}
												/>
											</span>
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
					onStart={(command) => start(asking, command)}
				/>
			)}
		</Panel>
	);
}

export function Warehouse({ items, onOpenItem, ...props }: PanelProps) {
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
						onOpenItem={onOpenItem}
						icon="📦"
						note={w.owner === "other" ? " · done · read-only" : " · done"}
					/>
				))}
			</ul>
		</Panel>
	);
}
