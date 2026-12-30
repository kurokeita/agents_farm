// PROTOTYPE, never merge. The Market panel, and a fake review that plants a row on a plot.
import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { useState } from "react";
import { create } from "zustand";
import { freeFarmhands } from "../farmhands";
import { Card, Panel, type PanelProps } from "../Panels";
import { StartSettings } from "../RunSettingsDialog";
import {
	type Project,
	type RunSettings,
	useFarm,
	type WorkItem,
} from "../store";
import { run } from "./data";

type Mark = "not reviewed" | "reviewing" | "reviewed" | "changed since review";
type Pull = { number: number; mark: Mark; asksYou: boolean };

const useMarket = create(() => ({
	pulls: {
		41: [{ number: 51, mark: "not reviewed", asksYou: true }],
		42: [
			{ number: 52, mark: "changed since review", asksYou: false },
			{ number: 53, mark: "not reviewed", asksYou: false },
		],
		43: [{ number: 54, mark: "reviewed", asksYou: false }],
	} as Record<number, Pull[]>,
}));

export const isForMarket = (item: WorkItem) =>
	item.state === "ready-for-merge" && item.owner !== "mine";

function mark(item: number, pull: number, to: Mark) {
	useMarket.setState(({ pulls }) => ({
		pulls: {
			...pulls,
			[item]: pulls[item].map((p) =>
				p.number === pull ? { ...p, mark: to } : p,
			),
		},
	}));
}

function changePoll(
	project: number,
	item: number,
	reviewerCount: number,
	change: (plots: (number | null)[]) => void,
) {
	const agentActive = reviewerCount > 0;
	useFarm.setState(({ farm }) => {
		const poll = farm.polls[project];
		const plots = [...poll.plots];
		change(plots);
		const reviewers = freeFarmhands(farm.farmhands)
			.slice(0, reviewerCount)
			.map((farmhand, i) => ({
				farmhand,
				project,
				workItem: item,
				waitingOnDev: false,
				planted: i === 0,
			}));
		return {
			farm: {
				...farm,
				farmhands: {
					...farm.farmhands,
					busy: [
						...farm.farmhands.busy.filter(
							(b) => b.project !== project || b.workItem !== item,
						),
						...reviewers,
					],
				},
				polls: {
					...farm.polls,
					[project]: {
						...poll,
						plots,
						workItems: (poll.workItems ?? []).map((w) =>
							w.number === item ? { ...w, agentActive } : w,
						),
						runs: {
							...poll.runs,
							[item]: [
								run(90 + item, agentActive ? "running" : "finished", [
									{ stage: "review", agents: [91, 92] },
								]),
							],
						},
					},
				},
			},
		};
	});
}

function startReview(
	project: number,
	item: number,
	pull: number,
	reviewers: number,
) {
	mark(item, pull, "reviewing");
	changePoll(project, item, reviewers, (plots) => {
		const free = plots.indexOf(null);
		if (free < 0) plots.push(item);
		else plots[free] = item;
	});
}

function endReview(project: number, item: number, to: Mark) {
	const pull = useMarket
		.getState()
		.pulls[item].find((p) => p.mark === "reviewing");
	if (pull) mark(item, pull.number, to);
	changePoll(project, item, 0, (plots) => {
		plots[plots.indexOf(item)] = null;
		while (plots.length > 1 && plots.at(-1) === null) plots.pop();
	});
}

function ReviewDialog({
	item,
	pull,
	project,
	onClose,
	onStart,
}: {
	item: number;
	pull: number;
	project: Project;
	onClose: () => void;
	onStart: (reviewers: number) => void;
}) {
	const defaults = useFarm.getState().runDefaults;
	const [settings, setSettings] = useState<RunSettings>({
		...defaults,
		reviewerCount: Math.max(1, defaults.reviewerCount),
		browserChecks: false,
		instructionFiles: [],
		startDirectory: project.defaultWorkingDirectory,
		addedDirectories: [],
	});
	const [prove, setProve] = useState(false);
	return (
		<Dialog.Root open onOpenChange={(next) => !next && onClose()}>
			<Dialog.Portal container={document.body}>
				<Dialog.Backdrop className="dialog-backdrop" forceRender />
				<Dialog.Popup className="dialog panel run-settings">
					<Dialog.Title>
						Review pull request #{pull} of #{item}
					</Dialog.Title>
					<StartSettings
						settings={settings}
						onChange={(changes) => setSettings({ ...settings, ...changes })}
						reviewOnly
						prove={prove}
						onProve={setProve}
						project={project}
					/>
					<p className="form-warning" role="status">
						This adds you as a reviewer on the pull request. The author may be
						notified, and that cannot be taken back.
					</p>
					<div className="form-actions">
						<Button className="pixel-button" onClick={onClose}>
							Cancel
						</Button>
						<Button
							className="pixel-button go"
							onClick={() => onStart(settings.reviewerCount)}
						>
							Start review
						</Button>
					</div>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}

export function Market({
	project,
	items,
	planted,
	onOpenItem,
	...props
}: PanelProps & { planted: WorkItem[] }) {
	const pulls = useMarket((s) => s.pulls);
	const [asking, setAsking] = useState<{ item: number; pull: number }>();
	if (asking && !props.open) setAsking(undefined);
	if (!project) return null;
	return (
		<Panel
			icon="🧺"
			title={`Market · ${items.length} items wait for a review`}
			close="Leave the market"
			className="warehouse"
			{...props}
		>
			<ul className="cards">
				{items.map((item) => (
					<Card key={item.number} item={item} onOpenItem={onOpenItem} icon="🧺">
						{item.owner === "unassigned" && <small>Unassigned</small>}
						{(pulls[item.number] ?? []).map((pull) => (
							<span key={pull.number} className="card-actions">
								<small>
									PR #{pull.number} · {pull.mark}
									{pull.asksYou && <b> · asks you</b>}
								</small>
								<Button
									className="pixel-button go tiny"
									aria-label={`Review pull request #${pull.number}`}
									onClick={() =>
										setAsking({ item: item.number, pull: pull.number })
									}
								>
									Review…
								</Button>
							</span>
						))}
					</Card>
				))}
			</ul>
			{asking && (
				<ReviewDialog
					{...asking}
					project={project}
					onClose={() => setAsking(undefined)}
					onStart={(reviewers) => {
						startReview(project.id, asking.item, asking.pull, reviewers);
						props.onClose();
					}}
				/>
			)}
			{planted.length > 0 && (
				<section aria-label="Prototype only">
					<h3>Prototype only · on a plot · {planted.length}</h3>
					<ul className="cards">
						{planted.map((item) => (
							<Card key={item.number} item={item} onOpenItem={onOpenItem}>
								<span className="card-actions">
									<Button
										className="pixel-button go tiny"
										onClick={() =>
											endReview(project.id, item.number, "reviewed")
										}
									>
										Post review
									</Button>
									<Button
										className="pixel-button tiny"
										onClick={() =>
											endReview(project.id, item.number, "not reviewed")
										}
									>
										Discard
									</Button>
								</span>
							</Card>
						))}
					</ul>
				</section>
			)}
		</Panel>
	);
}
