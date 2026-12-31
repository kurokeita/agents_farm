import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { type ReactNode, useRef, useState } from "react";
import { CommandButton } from "./CommandButton";
import { FilterBar, useFilter } from "./Filters";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";
import { MoveMenu } from "./MoveMenu";
import { RunSettingsDialog } from "./RunSettingsDialog";
import {
	commandRun,
	isWaitingPlant,
	type MoveAction,
	type Poll,
	type Project,
	postCommand,
	type RunSettings,
	type StartCommand,
	type WorkItem,
} from "./store";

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

const ONLY_COMMAND: Partial<Record<WorkItem["state"], StartCommand>> = {
	"needs-info": "triage",
	"ready-for-agent": "work",
};

export const isSeed = (item: WorkItem) =>
	SEED_GROUPS.some((group) => group.state === item.state);

type OpenItem = (number: number) => void;
type PanelProps = {
	project: Project | undefined;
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
			{item.owner === "other" && (
				<small>Read-only · assigned to {item.assignees.join(", ")}</small>
			)}
			{children}
		</li>
	);
}

export function SeedBag({
	project,
	items,
	runs,
	onOpenItem,
	error,
	onError,
	onMove,
	...props
}: PanelProps & {
	runs: Poll["runs"] | undefined;
	/** Of the last command. The caller holds it, since one can fail after the bag is closed. */
	error: string | undefined;
	onError: (error: string | undefined, startOf?: number) => void;
	onMove: (number: number, action: MoveAction) => void;
}) {
	const filtering = useFilter(project?.id, "seed-bag", items);
	const [asking, setAsking] = useState<WorkItem>();
	const trigger = useRef<HTMLButtonElement>(null);
	if (asking && !props.open) setAsking(undefined);

	async function start(
		number: number,
		command: StartCommand,
		settings: RunSettings,
	) {
		setAsking(undefined);
		onError(undefined);
		const failure = await postCommand(project?.id, number, command, settings);
		if (failure) onError(`Plant failed. #${number}: ${failure}`, number);
	}

	return (
		<Panel
			icon="🌰"
			title={`Seed bag · ${filtering.items.length} items not planted yet`}
			close="Close the bag"
			className="seed-bag"
			{...props}
		>
			<FormError error={error} sticks />
			<FilterBar {...filtering} />
			<div className="seed-groups">
				{SEED_GROUPS.map(({ state, label, plant }) => {
					const seeds = filtering.shown.filter((w) => w.state === state);
					return (
						<section key={state} aria-label={label} className="seed-group">
							<h3>
								{label} · {seeds.length}
							</h3>
							<ul className="cards">
								{seeds.map((seed) => {
									const waiting = runs?.[seed.number]?.find(isWaitingPlant);
									const canPlant =
										seed.owner !== "other" && !seed.pending && !waiting;
									return (
										<Card key={seed.number} item={seed} onOpenItem={onOpenItem}>
											{seed.pending && <small>Writing to tracker…</small>}
											{waiting && (
												<>
													<small>
														<span aria-hidden="true">⏳ </span>
														<span>Waiting for a farmhand</span>
													</small>
													<CommandButton
														label={`Un-plant #${seed.number}`}
														send={() => commandRun(waiting.id, "stop", {})}
													/>
												</>
											)}
											{canPlant && (
												<span ref={passFocusOn} className="card-actions">
													<Button
														className="pixel-button go tiny"
														aria-label={`${plant} #${seed.number}`}
														onClick={(event) => {
															trigger.current = event.currentTarget;
															setAsking(seed);
														}}
													>
														{plant}
													</Button>
													<MoveMenu
														onAzure={project?.tracker === "azure_devops"}
														item={seed}
														onMove={(action) => onMove(seed.number, action)}
													/>
												</span>
											)}
										</Card>
									);
								})}
							</ul>
						</section>
					);
				})}
			</div>
			{asking && project && (
				<RunSettingsDialog
					number={asking.number}
					command={ONLY_COMMAND[asking.state]}
					project={project}
					trigger={trigger}
					onClose={() => setAsking(undefined)}
					onStart={(command, settings) =>
						start(asking.number, command, settings)
					}
				/>
			)}
		</Panel>
	);
}

export function Warehouse({
	project,
	items,
	onOpenItem,
	...props
}: PanelProps) {
	const newestFirst = items.toSorted((a, b) => b.number - a.number);
	const filtering = useFilter(project?.id, "warehouse", newestFirst);
	return (
		<Panel
			icon="🏚"
			title={`Warehouse · ${items.length} done items`}
			close="Close the warehouse"
			className="warehouse"
			{...props}
		>
			<FilterBar {...filtering} />
			<ul className="cards">
				{filtering.shown.map((w) => (
					<Card
						key={w.number}
						item={w}
						onOpenItem={onOpenItem}
						icon="📦"
						note=" · done"
					/>
				))}
			</ul>
		</Panel>
	);
}
