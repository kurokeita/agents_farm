import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { Tabs } from "@base-ui/react/tabs";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Fragment, type RefObject, useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { FormError } from "./FormError";
import { InboxEntries, passFocusOn } from "./Inbox";
import { ItemContent } from "./ItemContent";
import { RunActions } from "./RunActions";
import {
	type InboxEntry,
	type Poll,
	postCommand,
	type Run,
	type RunCommand,
	useFarm,
	type WorkItem,
} from "./store";
import { type Entry, openTranscript, useTranscript } from "./transcript";

function ago(since: number, now: number) {
	const seconds = Math.max(0, Math.floor((now - since) / 1000));
	const minutes = Math.floor(seconds / 60);
	if (minutes === 0) return `${seconds}s ago`;
	if (minutes < 60) return `${minutes}m ${seconds % 60}s ago`;
	return `${Math.floor(minutes / 60)}h ${minutes % 60}m ago`;
}

function LastEvent({ run }: { run: Run }) {
	const seen = useTranscript((s) => s.lastEvents[run.agent]);
	const lastEventAt = Math.max(run.lastEventAt ?? 0, seen ?? 0);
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
	running: { label: "▶ RUNNING", chip: "go" },
	paused: { label: "❚❚ PAUSED", chip: "warn" },
	stopped: { label: "■ STOPPED", chip: "warn" },
	finished: { label: "✔ FINISHED", chip: "" },
};

function RunSummary({ run }: { run: Run }) {
	const { label, chip } = RUN_STATES[run.state];
	return (
		<>
			<span className="chips">
				<span className={`chip ${chip}`}>{run.stage}</span>
			</span>
			<b>
				{label} at {run.stage}
			</b>
			<LastEvent run={run} />
		</>
	);
}

const RUN_ACTIONS: Record<Run["state"], RunCommand[]> = {
	running: ["pause", "stop"],
	paused: ["retry", "stop"],
	stopped: [],
	finished: [],
};

function RunBar({
	run,
	noAgent,
	note,
	onNote,
}: {
	run?: Run;
	noAgent: boolean;
	note: string;
	onNote: (note: string) => void;
}) {
	if (!run) {
		return (
			<p className="run-bar">
				{noAgent
					? "In progress in the tracker, but no agent is running here."
					: "No run yet."}
			</p>
		);
	}
	return (
		// biome-ignore lint/a11y/useSemanticElements: a fieldset is for form fields
		<div className="run-bar" role="group" aria-label="Run">
			<RunSummary run={run} />
			<div key={`${run.agent} ${run.state}`} ref={passFocusOn}>
				<RunActions
					run={run.id}
					actions={RUN_ACTIONS[run.state]}
					note={note}
					onNote={onNote}
				/>
			</div>
		</div>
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
			return <p className="boundary">── {stage} started ──</p>;
		case "stage-end":
			return (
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

function TranscriptList({ stage }: { stage: string }) {
	const entries = useTranscript((s) => s.entries);
	const box = useRef<HTMLDivElement>(null);
	const list = useVirtualizer({
		count: entries.length,
		getScrollElement: () => box.current,
		estimateSize: () => 60,
		overscan: 6,
		anchorTo: "end",
		followOnAppend: true,
	});
	useEffect(() => list.scrollToEnd(), [list]);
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

function RunTranscript({ run }: { run: Run }) {
	const status = useTranscript((s) =>
		s.agent === run.agent ? s.status : "loading",
	);
	if (status === "ready")
		return <TranscriptList key={run.agent} stage={run.stage} />;
	return (
		<p>
			{status === "loading" && "Loading the transcript…"}
			{status === "deleted" && "transcript deleted"}
			{status === "failed" && "Could not load the transcript."}
		</p>
	);
}

function Refresh({ projectId, number }: { projectId: number; number: number }) {
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState<string>();
	async function refresh() {
		setBusy(true);
		setError(undefined);
		setError(await postCommand(projectId, number, "refresh"));
		setBusy(false);
	}
	return (
		<>
			<Button
				className="pixel-button tiny"
				disabled={busy}
				focusableWhenDisabled
				onClick={refresh}
			>
				Refresh
			</Button>
			<FormError error={error} />
		</>
	);
}

function PaneTabs({
	item,
	runs,
	openRun,
	onOpenRun,
	inbox,
	missing,
}: {
	item?: WorkItem;
	runs: Run[];
	openRun?: Run;
	onOpenRun: (id: number | null) => void;
	inbox: InboxEntry[];
	missing: string;
}) {
	// Here, so it outlives a look at another tab.
	const [note, setNote] = useState("");
	const runBar = (
		<RunBar
			run={runs[0]}
			noAgent={item?.state === "working"}
			note={note}
			onNote={setNote}
		/>
	);
	return (
		<Tabs.Root defaultValue="overview" className="pane-tabs">
			<Tabs.List className="pane-tab-list">
				<Tabs.Tab value="overview">Overview</Tabs.Tab>
				<Tabs.Tab value="transcript">Transcript</Tabs.Tab>
				<Tabs.Tab value="inbox">{`Inbox (${inbox.length})`}</Tabs.Tab>
			</Tabs.List>
			<Tabs.Panel value="overview">
				{item?.body.trim() ? (
					<ItemContent body={item.body} url={item.url} />
				) : (
					<p>{item ? "The tracker holds no description." : missing}</p>
				)}
				{runBar}
			</Tabs.Panel>
			<Tabs.Panel value="transcript" className="transcript">
				{runs.length === 0 && (
					<>
						{runBar}
						<p>No agent has worked on this item yet.</p>
					</>
				)}
				{runs.map((run) => {
					const open = run.id === openRun?.id;
					return (
						<Fragment key={run.id}>
							<Button
								className="run-bar"
								aria-expanded={open}
								onClick={() => onOpenRun(open ? null : run.id)}
							>
								<span aria-hidden="true">{open ? "▾" : "▸"}</span>
								<span>
									<RunSummary run={run} />
								</span>
							</Button>
							{open && <RunTranscript run={run} />}
						</Fragment>
					);
				})}
			</Tabs.Panel>
			<Tabs.Panel value="inbox">
				<InboxEntries entries={inbox} />
			</Tabs.Panel>
		</Tabs.Root>
	);
}

export function DetailPane({
	project,
	number,
	poll,
	container,
	onClose,
}: {
	project: { id: number; name: string };
	number: number;
	poll: Poll | undefined;
	container: RefObject<HTMLElement | null>;
	onClose: () => void;
}) {
	const item = poll?.workItems?.find((w) => w.number === number);
	const runs = poll?.runs[number] ?? [];
	const inbox = useFarm((s) => s.inbox).filter(
		(entry) => entry.project === project.id && entry.workItem === number,
	);
	/** Undefined follows the latest run, and null is none. */
	const [chosen, setChosen] = useState<number | null>();
	const openRun =
		chosen === undefined ? runs[0] : runs.find((r) => r.id === chosen);
	const agent = openRun?.agent;
	useEffect(() => {
		openTranscript(agent);
		return () => openTranscript(undefined);
	}, [agent]);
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
						{item && ` · owner ${item.assignees.join(", ") || "nobody"}`}
					</small>
					<Dialog.Title>{item?.title ?? `#${number}`}</Dialog.Title>
					<div className="pane-actions">
						{item && <span className="chip go">{item.state}</span>}
						<Refresh projectId={project.id} number={number} />
						<Button className="pixel-button tiny" onClick={onClose}>
							Close
						</Button>
					</div>
					<PaneTabs
						item={item}
						runs={runs}
						openRun={openRun}
						onOpenRun={setChosen}
						inbox={inbox}
						missing={
							poll?.workItems
								? "It is not among this project's work items."
								: "Waiting for the tracker…"
						}
					/>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}
