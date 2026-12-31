import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { Tabs } from "@base-ui/react/tabs";
import { observeElementRect, useVirtualizer } from "@tanstack/react-virtual";
import { Fragment, type RefObject, useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { CommandButton } from "./CommandButton";
import { DeleteTranscripts } from "./DeleteTranscripts";
import { FeedbackBox } from "./FeedbackBox";
import { Fix } from "./Fix";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";
import { InboxEntries } from "./Inbox";
import { ItemContent } from "./ItemContent";
import { MoveMenu } from "./MoveMenu";
import { Related } from "./Related";
import { RunActions } from "./RunActions";
import { RunSettingsDialog } from "./RunSettingsDialog";
import {
	commandRun,
	type InboxEntry,
	isOver,
	isWaitingPlant,
	type MoveAction,
	type Poll,
	type Project,
	postCommand,
	type Run,
	type RunCommand,
	type RunSettings,
	type Stage,
	type StartCommand,
	useFarm,
	type WorkItem,
} from "./store";
import { TearDown } from "./TearDown";
import { Threads } from "./Threads";
import { type Entry, openTranscript, useTranscript } from "./transcript";

function ago(since: number, now: number) {
	const seconds = Math.max(0, Math.floor((now - since) / 1000));
	const minutes = Math.floor(seconds / 60);
	if (minutes === 0) return `${seconds}s ago`;
	if (minutes < 60) return `${minutes}m ${seconds % 60}s ago`;
	return `${Math.floor(minutes / 60)}h ${minutes % 60}m ago`;
}

function LastEvent({ run }: { run: Run }) {
	const atStage = run.stages.find(({ stage }) => stage === run.stage);
	// The factory alone knows whether the logs of a run that is over are still there.
	const agents = isOver(run) ? [] : (atStage?.agents ?? []);
	const lastEventAt = useTranscript((s) =>
		Math.max(
			run.lastEventAt ?? 0,
			...agents.map((agent) => s.lastEvents[agent] ?? 0),
		),
	);
	const [, tick] = useState(0);
	useEffect(() => {
		const timer = setInterval(() => tick((n) => n + 1), 1000);
		return () => clearInterval(timer);
	}, []);
	return lastEventAt === 0
		? null
		: ` · last event ${ago(lastEventAt, Date.now())}`;
}

const RUN_STATES = {
	waiting: { label: "◷ WAITING FOR A FARMHAND", chip: "warn" },
	running: { label: "▶ RUNNING", chip: "go" },
	paused: { label: "❚❚ PAUSED", chip: "warn" },
	stopped: { label: "■ STOPPED", chip: "warn" },
	finished: { label: "✔ FINISHED", chip: "passed" },
};

function workingStages(run: Run): Stage[] {
	const { stages, reviewers, browserChecks, rework } = run;
	const reached = (chore: Stage) =>
		stages.some(({ stage }) => stage === chore) ? [chore] : [];
	const build: Stage[] = [
		"verify",
		"implement",
		...(browserChecks ? (["browser-check"] as const) : []),
		"simplify",
	];
	return [
		...reached("setup"),
		...(rework ? (["rework"] as const) : build),
		...(reviewers > 0 ? (["review", "judge", "fix"] as const) : []),
		...(browserChecks ? (["final-browser-check"] as const) : []),
		rework ? "push" : "draft-pr",
		"summary",
		...reached("teardown"),
	];
}

function StageChips({
	run,
	shownStage,
	onShow,
}: {
	run: Run;
	shownStage: Stage | undefined;
	onShow: (stage: Stage) => void;
}) {
	const stages: Stage[] =
		run.stage === "triage" ? ["triage"] : workingStages(run);
	return (
		<div className="chips">
			{stages.map((stage) => {
				const current = stage === run.stage;
				return run.stages.some((reached) => reached.stage === stage) ? (
					<Button
						key={stage}
						className={`chip ${current ? RUN_STATES[run.state].chip : "passed"}`}
						aria-current={current ? "step" : undefined}
						aria-pressed={stage === shownStage}
						onClick={() => onShow(stage)}
					>
						{stage}
					</Button>
				) : (
					<span key={stage} className="chip">
						{stage}
					</span>
				);
			})}
		</div>
	);
}

function Reviewers({
	agents,
	shown,
	onShow,
}: {
	agents: number[];
	shown: number;
	onShow: (place: number) => void;
}) {
	return (
		// biome-ignore lint/a11y/useSemanticElements: a fieldset is for form fields
		<div className="chips" role="group" aria-label="Reviewers">
			{agents.map((agent, place) => (
				<Button
					key={agent}
					className="chip"
					aria-pressed={place === shown}
					onClick={() => onShow(place)}
				>
					Reviewer {place + 1}
				</Button>
			))}
		</div>
	);
}

const RUN_ACTIONS: Record<Run["state"], RunCommand[]> = {
	waiting: ["pause", "stop"],
	running: ["pause", "stop"],
	paused: ["retry", "stop"],
	stopped: [],
	finished: [],
};

function runActions(run: Run, runs: Run[], inbox: InboxEntry[]): RunCommand[] {
	const continues = inbox.some(
		(entry) =>
			entry.kind === "notice" &&
			entry.run === run.id &&
			entry.actions.includes("continue"),
	);
	const actions: RunCommand[] =
		run.state === "paused" && continues
			? ["continue", "stop"]
			: RUN_ACTIONS[run.state];
	return canSetUpAgain(run, runs) ? [...actions, "setup"] : actions;
}

/** A run that is paused at its setup has Retry stage for it. */
function canSetUpAgain(run: Run, runs: Run[]) {
	const newestWithApp = runs.find((r) => r.port !== null);
	const idle = isOver(run) || (run.state === "paused" && run.stage !== "setup");
	return (
		run === newestWithApp && idle && runs.every((r) => r === run || isOver(r))
	);
}

function resultText(content: unknown): string {
	if (typeof content === "string") return content;
	if (!Array.isArray(content)) return JSON.stringify(content);
	return content.map((part) => part.text ?? `[${part.type}]`).join("\n");
}

type Fold = { open: boolean; onToggle: (row: HTMLElement) => void };

function FoldedRow({
	label,
	line,
	text,
	kind,
	open,
	onToggle,
}: Fold & {
	label: string;
	line: string;
	text: string;
	kind: "factory" | "thinking" | "tool-call" | "tool-result" | "error";
}) {
	return (
		<div className={kind}>
			<Button
				className="fold"
				aria-expanded={open}
				onClick={(e) => onToggle(e.currentTarget)}
			>
				<span aria-hidden="true">{open ? "▾" : "▸"} </span>
				<b>{label}</b> {line}
			</Button>
			{open && <p>{text}</p>}
		</div>
	);
}

const firstLine = (text: string) => text.trim().split("\n", 1)[0];

function callLine(input: unknown): string {
	const { description } = (input ?? {}) as { description?: unknown };
	return typeof description === "string" ? description : JSON.stringify(input);
}

function EntryRow({
	entry,
	stage,
	...fold
}: Fold & { entry: Entry; stage: string }) {
	switch (entry.type) {
		case "stage-start":
			return (
				<p className="boundary">
					── {stage} {entry.how} ──
				</p>
			);
		case "stage-end":
			return entry.outcome.status === "interrupted" ? (
				<p className="boundary">── {stage} interrupted ──</p>
			) : (
				<p className="boundary">
					── {stage} ended: {entry.outcome.status} ──{"\n"}
					{entry.outcome.summary}
				</p>
			);
		case "text":
			return (
				<p>
					<b>Agent</b> {entry.text}▌
				</p>
			);
		case "thinking":
			return (
				<FoldedRow
					{...fold}
					label="Thinking"
					line={fold.open ? "" : firstLine(entry.text)}
					text={entry.text.trim()}
					kind="thinking"
				/>
			);
		case "message":
			if (entry.role === "dev")
				return (
					<p className="dev">
						<b>You</b> {entry.text}
					</p>
				);
			return entry.role === "assistant" ? (
				<p>
					<b>Agent</b> {entry.text}
				</p>
			) : (
				<FoldedRow
					{...fold}
					label="Factory"
					line={firstLine(entry.text)}
					text={entry.text}
					kind="factory"
				/>
			);
		case "tool-call":
			return (
				<FoldedRow
					{...fold}
					label={entry.name}
					line={callLine(entry.input)}
					text={JSON.stringify(entry.input, null, 1)}
					kind="tool-call"
				/>
			);
		case "tool-result": {
			const text = resultText(entry.content);
			return (
				<FoldedRow
					{...fold}
					label={entry.error ? "Error" : "Result"}
					line={firstLine(text)}
					text={text}
					kind={entry.error ? "error" : "tool-result"}
				/>
			);
		}
	}
}

// A list that shrinks at its end leaves the end, and then no longer follows it.
const observeRect: typeof observeElementRect = (list, onRect) => {
	// By what the list last knew: the page may already show a smaller box and more text at once.
	list.isAtEnd = (threshold = 1) =>
		list.getTotalSize() -
			(list.scrollRect?.height ?? 0) -
			(list.scrollOffset ?? 0) <=
		threshold;
	// A box that grows at the end moves the scroll position, and the browser can report that before the
	// new size. This listener runs before the list's own, so the list never pairs it with the old size.
	const box = list.scrollElement;
	const onScroll = () => {
		if (box && box.clientHeight > (list.scrollRect?.height ?? 0))
			list.scrollRect = { width: box.clientWidth, height: box.clientHeight };
	};
	box?.addEventListener("scroll", onScroll);
	const stop = observeElementRect(list, (rect) => {
		const shrunk = rect.height < (list.scrollRect?.height ?? 0);
		const follow = shrunk && list.isAtEnd();
		onRect(rect);
		if (follow) list.scrollToEnd();
	});
	return () => {
		box?.removeEventListener("scroll", onScroll);
		stop?.();
	};
};

function TranscriptList({ stage }: { stage: string }) {
	const entries = useTranscript((s) => s.entries);
	const box = useRef<HTMLDivElement>(null);
	const list = useVirtualizer({
		count: entries.length,
		getScrollElement: () => box.current,
		estimateSize: () => 60,
		overscan: 6,
		// Here and not in the CSS, where the list would not count it and would take 16 px for the end.
		paddingStart: 8,
		paddingEnd: 8,
		anchorTo: "end",
		followOnAppend: true,
		observeElementRect: observeRect,
	});
	useEffect(() => list.scrollToEnd(), [list]);
	// A glide of an earlier key that is under way goes on from where the jump lands, so the jump is
	// made again when that glide ends.
	const jump = useRef<{ at: number; go: () => void }>(undefined);
	const [open, setOpen] = useState<ReadonlySet<number>>(new Set());
	function toggle(index: number, row: HTMLElement) {
		const before = row.getBoundingClientRect().top;
		const next = new Set(open);
		if (!next.delete(index)) next.add(index);
		flushSync(() => setOpen(next));
		// At its end the list scrolls by what a row grew, which would hide the row just opened.
		const measured = row.closest<HTMLElement>(".transcript-row");
		flushSync(() => list.resizeItem(index, measured?.offsetHeight ?? 0));
		const moved = row.getBoundingClientRect().top - before;
		// Through the list, so it also drops a scroll to the end that is still under way.
		list.scrollToOffset((box.current?.scrollTop ?? 0) + moved);
	}
	return (
		<div
			ref={box}
			className="transcript-list"
			role="log"
			aria-label="Transcript"
			// biome-ignore lint/a11y/noNoninteractiveTabindex: the keyboard scrolls it
			tabIndex={0}
			onKeyDown={(e) => {
				jump.current = undefined;
				if (e.shiftKey || e.altKey) return;
				const toStart = e.key === "Home" || (e.metaKey && e.key === "ArrowUp");
				const toEnd = e.key === "End" || (e.metaKey && e.key === "ArrowDown");
				if (!toStart && !toEnd) return;
				// The browser would glide. The list's corrections for the rows it measures on the way end
				// that glide and growing text outruns it. At the start already, the browser would scroll
				// the pane instead.
				e.preventDefault();
				const go = toStart
					? () => list.scrollToOffset(0)
					: () => list.scrollToEnd();
				go();
				jump.current = { at: e.timeStamp, go };
			}}
			onScrollEnd={(e) => {
				if (jump.current && e.timeStamp - jump.current.at < 500)
					jump.current.go();
			}}
		>
			<div className="transcript-rows" style={{ height: list.getTotalSize() }}>
				{list.getVirtualItems().map(({ index, key, start }) => (
					<div
						key={key}
						ref={list.measureElement}
						data-index={index}
						className="transcript-row"
						style={{ transform: `translateY(${start}px)` }}
					>
						<EntryRow
							entry={entries[index]}
							stage={stage}
							open={open.has(index)}
							onToggle={(row) => toggle(index, row)}
						/>
					</div>
				))}
			</div>
		</div>
	);
}

function StageTranscript({ stage, agent }: { stage: Stage; agent: number }) {
	const status = useTranscript((s) =>
		s.agent === agent ? s.status : "loading",
	);
	const hasClip = useTranscript((s) => {
		const last = s.entries.at(-1);
		const outcome = last?.type === "stage-end" ? last.outcome : undefined;
		return outcome?.status === "done" && outcome.clip !== undefined;
	});
	if (status === "ready")
		return (
			<>
				{stage === "final-browser-check" && hasClip && (
					<video
						className="clip"
						aria-label="Clip of the final browser check"
						src={`/api/agents/${agent}/clip`}
						controls
						muted
						preload="metadata"
					/>
				)}
				<TranscriptList key={agent} stage={stage} />
			</>
		);
	return (
		<p>
			{status === "loading" && "Loading the transcript…"}
			{status === "deleted" && "transcript deleted"}
			{status === "failed" && "Could not load the transcript."}
		</p>
	);
}

/**
 * Undefined follows the latest run, a null run is none open, and no stage follows the run. `place`
 * is the agent's among those of the stage, since a Resume gives the place a new agent.
 */
type Choice = { run: number | null; stage?: Stage; place?: number } | undefined;

type Shown = Run["stages"][number] & { place: number };

function PaneTabs({
	project,
	number,
	item,
	runs,
	openRun,
	shown,
	onChoose,
	inbox,
	missing,
	refreshes,
}: {
	project: number;
	number: number;
	item?: WorkItem;
	runs: Run[];
	openRun?: Run;
	shown?: Shown;
	onChoose: (choice: Choice) => void;
	inbox: InboxEntry[];
	missing: string;
	refreshes: number;
}) {
	// Here, so it outlives a look at another tab.
	const [note, setNote] = useState("");
	const paneTab = useFarm((s) => s.paneTab);
	const readOnly = item?.owner === "other";
	return (
		<Tabs.Root
			value={paneTab}
			onValueChange={(paneTab) => useFarm.setState({ paneTab })}
			className="pane-tabs"
		>
			<Tabs.List className="pane-tab-list">
				<Tabs.Tab value="overview">Overview</Tabs.Tab>
				<Tabs.Tab value="transcript">Transcript</Tabs.Tab>
				<Tabs.Tab value="inbox">{`Inbox (${inbox.length})`}</Tabs.Tab>
				<Tabs.Tab value="threads">Threads</Tabs.Tab>
			</Tabs.List>
			<Tabs.Panel value="overview">
				{item && <Related key={refreshes} project={project} number={number} />}
				{item?.body.trim() ? (
					<ItemContent
						body={item.body}
						format={item.bodyFormat}
						url={item.url}
					/>
				) : (
					<p>{item ? "The tracker holds no description." : missing}</p>
				)}
			</Tabs.Panel>
			<Tabs.Panel value="transcript" className="transcript">
				{runs.length === 0 && <p>No agent has worked on this item yet.</p>}
				{runs.length > 0 && !readOnly && (
					<DeleteTranscripts project={project} number={number} runs={runs} />
				)}
				{runs.map((run, index) => {
					const open = run.id === openRun?.id;
					const latest = index === 0;
					const following = latest ? undefined : { run: run.id };
					return (
						<Fragment key={run.id}>
							{/* biome-ignore lint/a11y/useSemanticElements: a fieldset is for form fields */}
							<div className="run-bar" role="group" aria-label="Run">
								<StageChips
									run={run}
									shownStage={open ? shown?.stage : undefined}
									onShow={(stage) =>
										onChoose(
											stage === run.stage ? following : { run: run.id, stage },
										)
									}
								/>
								<Button
									className="run-toggle"
									aria-expanded={open}
									onClick={() => onChoose({ run: open ? null : run.id })}
								>
									<span aria-hidden="true">{open ? "▾" : "▸"}</span>
									<span>
										<b>
											{RUN_STATES[run.state].label} at {run.stage}
										</b>
										<LastEvent run={run} />
									</span>
								</Button>
								{isWaitingPlant(run) ? (
									<CommandButton
										label={run.rework ? "Stop" : "Un-plant"}
										send={() => commandRun(run.id, "stop", {})}
									/>
								) : (
									<RunActions
										run={run.id}
										actions={runActions(run, runs, inbox).filter(
											(action) =>
												!readOnly || action === "pause" || action === "stop",
										)}
										interrupted={run.interrupted}
										note={latest ? note : undefined}
										onNote={latest ? setNote : undefined}
									/>
								)}
							</div>
							{open && shown && shown.agents.length > 1 && (
								<Reviewers
									agents={shown.agents}
									shown={shown.place}
									onShow={(place) =>
										onChoose({ run: run.id, stage: shown.stage, place })
									}
								/>
							)}
							{open && shown && (
								<StageTranscript
									stage={shown.stage}
									agent={shown.agents[shown.place]}
								/>
							)}
							{latest && <FeedbackBox run={run} />}
						</Fragment>
					);
				})}
			</Tabs.Panel>
			<Tabs.Panel value="inbox">
				<InboxEntries entries={inbox} />
			</Tabs.Panel>
			<Tabs.Panel value="threads">
				{item ? (
					<Threads
						key={`${project}/${number}/${refreshes}`}
						project={project}
						number={number}
						url={item.url}
					/>
				) : (
					<p>{missing}</p>
				)}
			</Tabs.Panel>
		</Tabs.Root>
	);
}

function StartWork({
	project,
	number,
	offered,
	onError,
}: {
	project: Project;
	number: number;
	/** Going false leaves an open dialog alone, with what the dev chose in it. */
	offered: boolean;
	onError: (error: string | undefined, startOf?: number) => void;
}) {
	const [asking, setAsking] = useState(false);
	const trigger = useRef<HTMLButtonElement>(null);
	async function start(command: StartCommand, settings: RunSettings) {
		setAsking(false);
		onError(undefined);
		const failure = await postCommand(project.id, number, command, settings);
		if (failure) onError(`Start work failed. #${number}: ${failure}`, number);
	}
	return (
		<>
			{offered && (
				<span ref={passFocusOn}>
					<Button
						ref={trigger}
						className="pixel-button tiny"
						onClick={() => setAsking(true)}
					>
						Start work
					</Button>
				</span>
			)}
			{asking && (
				<RunSettingsDialog
					number={number}
					command="work"
					project={project}
					trigger={trigger}
					onClose={() => setAsking(false)}
					onStart={start}
				/>
			)}
		</>
	);
}

export function DetailPane({
	project,
	number,
	poll,
	container,
	error,
	onError,
	onMove,
	onClose,
}: {
	project: Project;
	number: number;
	poll: Poll | undefined;
	container: RefObject<HTMLElement | null>;
	/** Of the last move or start. The caller holds it, since one can fail after the pane is closed. */
	error: string | undefined;
	onError: (error: string | undefined, startOf?: number) => void;
	onMove: (number: number, action: MoveAction) => void;
	onClose: () => void;
}) {
	const item = poll?.workItems?.find((w) => w.number === number);
	const canStart =
		item && !item.agentActive && !item.pending && item.owner !== "other";
	const runs = poll?.runs[number] ?? [];
	const inbox = useFarm((s) => s.inbox).filter(
		(entry) => entry.project === project.id && entry.workItem === number,
	);
	const [choice, setChoice] = useState<Choice>();
	const [refreshes, setRefreshes] = useState(0);
	const openRun = choice ? runs.find((r) => r.id === choice.run) : runs[0];
	const stage = choice?.stage ?? openRun?.stage;
	const reached = openRun?.stages.find((s) => s.stage === stage);
	const shown = reached && { ...reached, place: choice?.place ?? 0 };
	const agent = shown?.agents[shown.place];
	const port = runs.find((r) => r.port !== null)?.port;
	const waitsFor = poll?.worktrees[number]?.waitsFor;
	useEffect(() => {
		openTranscript(agent);
		return () => openTranscript(undefined);
	}, [agent]);
	// The dialog gives the focus back to what opened it, but that inbox entry may be gone.
	// So may the whole pinned inbox, in a window that has become narrow.
	useEffect(() => {
		const find = (selector: string) =>
			document.querySelector<HTMLElement>(selector);
		const wasPinned = find(".pane.pinned") !== null;
		return () => {
			if (document.activeElement !== document.body) return;
			const button = wasPinned ? find(".toolbar [aria-expanded]") : null;
			(find(".pane.pinned") ?? button)?.focus();
		};
	}, []);
	return (
		<Dialog.Root open onOpenChange={(next) => !next && onClose()}>
			<Dialog.Portal container={container}>
				<Dialog.Backdrop className="pane-backdrop" />
				<Dialog.Popup className="pane">
					<small>
						{project.name} ·{" "}
						{item ? (
							<a href={item.url} target="_blank" rel="noopener">
								#{number}
							</a>
						) : (
							`#${number}`
						)}
						{item &&
							` · ${item.kind} · owner ${item.assignees.join(", ") || "nobody"}`}
						{port && (
							<>
								{" · "}
								<a
									href={`http://localhost:${port}`}
									target="_blank"
									rel="noopener"
								>
									app on port {port}
								</a>
							</>
						)}
					</small>
					<Dialog.Title>{item?.title ?? `#${number}`}</Dialog.Title>
					<div className="pane-actions">
						{item && (
							<span className="chip go">
								{item.state}
								{item.pending && " · writing to tracker…"}
							</span>
						)}
						{!!item?.unresolvedThreads && (
							<span className="chip">
								{item.unresolvedThreads === 1
									? "1 unresolved thread"
									: `${item.unresolvedThreads} unresolved threads`}
							</span>
						)}
						{waitsFor && (
							<span className="chip" role="status">
								Teardown waits for the first good poll of {waitsFor.join(", ")}
							</span>
						)}
						<StartWork
							project={project}
							number={number}
							offered={!!canStart && item.state === "working"}
							onError={onError}
						/>
						<Fix
							project={project}
							number={number}
							url={item?.url ?? project.trackerUrl}
							offered={
								!!canStart &&
								(item.state === "drafted" ||
									item.state === "ready-for-merge") &&
								item.unresolvedThreads !== null
							}
						/>
						{item && (
							<MoveMenu
								onAzure={project.tracker === "azure_devops"}
								item={item}
								onMove={(action) => onMove(number, action)}
							/>
						)}
						<FormError error={error} />
						<TearDown project={project} number={number} />
						<CommandButton
							label="Refresh"
							send={async () => {
								const failure = await postCommand(
									project.id,
									number,
									"refresh",
								);
								setRefreshes((count) => count + 1);
								return failure;
							}}
						/>
						<Button className="pixel-button tiny" onClick={onClose}>
							Close
						</Button>
					</div>
					<PaneTabs
						project={project.id}
						number={number}
						item={item}
						runs={runs}
						openRun={openRun}
						shown={shown}
						onChoose={setChoice}
						inbox={inbox}
						missing={
							poll?.workItems
								? "It is not among this project's work items."
								: "Waiting for the tracker…"
						}
						refreshes={refreshes}
					/>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}
