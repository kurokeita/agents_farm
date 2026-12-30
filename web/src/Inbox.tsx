import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { Input } from "@base-ui/react/input";
import { type FocusEvent, useRef, useState } from "react";
import { CommandButton, SendButton } from "./CommandButton";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";
import { ItemContent } from "./ItemContent";
import { type OpenEntry, useNotifications } from "./notifications";
import { RunActions } from "./RunActions";
import { Tick } from "./RunSettingsFields";
import {
	answerQuestion,
	type Draft,
	dismissNotice,
	type InboxEntry,
	postReply,
	type QuestionEntry,
	type ReplyEntry,
	saveDraft,
	skipReply,
	useFarm,
} from "./store";
import { TearDown } from "./TearDown";
import { TextField } from "./TextField";
import { TrackerLink } from "./Threads";

const NO_DRAFT: Draft = { chosen: [], text: "" };
const openId = (entry: number | undefined) => `open-entry-${entry}`;

function Question({ entry }: { entry: QuestionEntry }) {
	const draft = useFarm((s) => s.drafts[entry.id]) ?? NO_DRAFT;
	const { chosen, text } = draft;
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState<string>();
	const typed = text.trim() ? [text.trim()] : [];
	const labels = entry.options.map((o) => o.label);
	const answers = [...labels.filter((l) => chosen.includes(l)), ...typed];

	async function send(answers: string[]) {
		if (busy || answers.length === 0) return;
		setBusy(true);
		setError(undefined);
		const failure = await answerQuestion(entry.id, answers);
		if (!failure) return; // The next snapshot takes the entry away.
		setError(failure);
		setBusy(false);
	}

	function pick(label: string) {
		if (!entry.multiSelect) return send([label]);
		const others = chosen.filter((l) => l !== label);
		saveDraft(entry.id, {
			text,
			chosen: chosen.includes(label) ? others : [...others, label],
		});
	}

	return (
		<>
			<form
				aria-label={entry.title}
				onSubmit={(e) => {
					e.preventDefault();
					send(answers);
				}}
			>
				{entry.options.map(({ label, description }) => (
					<SendButton
						key={label}
						className="pixel-button option"
						// With one choice, a click would answer at once and drop the typed text.
						disabled={busy || (!entry.multiSelect && typed.length > 0)}
						focusableWhenDisabled
						aria-pressed={
							entry.multiSelect ? chosen.includes(label) : undefined
						}
						onClick={() => pick(label)}
					>
						{label}
						{description && <small>{description}</small>}
					</SendButton>
				))}
				<div className="path-row">
					<Input
						className="pixel-input"
						aria-label="Your own answer"
						placeholder={
							entry.multiSelect ? "And, or instead…" : "Or type an answer"
						}
						value={text}
						onValueChange={(text) => saveDraft(entry.id, { chosen, text })}
					/>
					<SendButton
						type="submit"
						className="pixel-button go"
						disabled={busy || answers.length === 0}
						focusableWhenDisabled
					>
						Answer
					</SendButton>
				</div>
			</form>
			<FormError error={error} />
		</>
	);
}

function Reply({ entry }: { entry: ReplyEntry }) {
	const { id } = entry;
	const text = useFarm((s) => s.drafts[id])?.text ?? entry.reply;
	return (
		<>
			<TrackerLink url={entry.url} />
			{entry.mayBePosted && (
				<p>
					An earlier Post did not end well, so the reply may be in the thread
					already. Look there before you post it again.
				</p>
			)}
			<TextField
				label="Reply"
				rows={4}
				value={text}
				onChange={(text) => saveDraft(id, { chosen: [], text })}
			/>
			<div className="pane-actions">
				<CommandButton label="Post" send={() => postReply(id, text)} />
				<CommandButton label="Skip" send={() => skipReply(id)} />
			</div>
		</>
	);
}

function Entry({ entry, onOpen }: { entry: InboxEntry; onOpen?: OpenEntry }) {
	const { id, workItem, run } = entry;
	const project = useFarm((s) =>
		s.farm.projects.find((p) => p.id === entry.project),
	);
	const item = useFarm((s) =>
		s.farm.polls[entry.project]?.workItems?.find((w) => w.number === workItem),
	);
	const waits = useFarm((s) =>
		s.farm.polls[entry.project]?.runs[workItem ?? 0]?.some(
			(r) => r.id === run && r.state === "waiting",
		),
	);
	return (
		<li
			ref={passFocusOn}
			className={workItem === null ? "card entry bad" : "card entry"}
		>
			{onOpen && (
				<small>
					{project?.name}
					{workItem !== null && (
						<>
							{" · "}
							<Button
								id={openId(id)}
								className="card-title"
								onClick={() => onOpen(id, entry.project, workItem)}
							>
								Open #{workItem} {item?.title}
							</Button>
						</>
					)}
				</small>
			)}
			<b>{entry.title}</b>
			<ItemContent
				body={entry.body}
				url={item?.url ?? project?.trackerUrl ?? ""}
			/>
			{entry.kind === "question" && <Question entry={entry} />}
			{entry.kind === "reply" && <Reply entry={entry} />}
			{entry.kind === "notice" && run !== null && (
				<RunActions
					run={run}
					actions={entry.actions
						.filter((action) => action !== "dismiss" && action !== "teardown")
						.filter((action) => !waits || action === "stop")}
				/>
			)}
			{entry.kind === "notice" &&
				entry.actions.includes("teardown") &&
				project &&
				workItem !== null && <TearDown project={project} number={workItem} />}
			{entry.kind === "notice" && entry.actions.includes("dismiss") && (
				<CommandButton label="Dismiss" send={() => dismissNotice(id)} />
			)}
		</li>
	);
}

export function InboxEntries({
	entries,
	onOpen,
}: {
	entries: InboxEntry[];
	onOpen?: OpenEntry;
}) {
	if (entries.length === 0) return <p>Nothing waits on you.</p>;
	return (
		<ul className="cards">
			{entries.map((entry) => (
				<Entry key={entry.id} entry={entry} onOpen={onOpen} />
			))}
		</ul>
	);
}

/** A narrow window takes the pinned inbox away: its focus goes to the open pane, or to the Inbox button. */
const passFocusBack = (inbox: HTMLElement | null) => () => {
	const pane = document.querySelector<HTMLElement>(".pane:not(.inbox)");
	const button = document.querySelector<HTMLElement>(
		".toolbar [aria-expanded]",
	);
	const pass = () => (pane ?? button)?.focus();
	if (inbox?.contains(document.activeElement)) pass();
	// A confirm that an entry opened goes with the inbox, but only after this.
	else if (document.activeElement?.closest(".dialog"))
		queueMicrotask(() => {
			if (document.activeElement === document.body) pass();
		});
};

/** Base UI takes the Tab stops of a closed dialog out when the focus leaves it. This puts them back. */
const keepTabStops = ({ currentTarget }: FocusEvent<HTMLElement>) => {
	for (const stop of currentTarget.querySelectorAll<HTMLElement>(
		"[data-tabindex]",
	)) {
		const { tabindex } = stop.dataset;
		if (tabindex) stop.setAttribute("tabindex", tabindex);
		else stop.removeAttribute("tabindex");
		delete stop.dataset.tabindex;
	}
};

/** To Base UI the inbox beside the farm is a closed dialog, so the farm stays usable. */
const BESIDE = {
	className: "pane inbox pinned",
	role: "complementary",
	hidden: false,
	onBlur: keepTabStops,
} as const;

export function InboxPanel({
	open,
	beside,
	pinned,
	onPin,
	entries,
	focusEntry,
	onClose,
	onOpen,
}: {
	open: boolean;
	/** Beside the farm, which stays usable, instead of over it. */
	beside: boolean;
	/** The dev's choice, which a narrow window does not follow. */
	pinned: boolean;
	onPin: (pinned: boolean) => void;
	entries: InboxEntry[];
	/** The entry that gets the focus when the panel returns from the detail pane. */
	focusEntry: number | undefined;
	onClose: () => void;
	onOpen: OpenEntry;
}) {
	const notifications = useNotifications(onOpen);
	/** Ahead of the farm, also for the Tab key and a screen reader. */
	const place = useRef<HTMLDivElement>(null);
	const contents = (
		<>
			<div className="pane-actions">
				<Dialog.Title>Inbox</Dialog.Title>
				<Button
					className={pinned ? "pixel-button tiny go" : "pixel-button tiny"}
					onClick={() => onPin(!pinned)}
				>
					{pinned ? "Unpin" : "Pin"}
				</Button>
				<Button
					className="pixel-button tiny close"
					aria-label="Close the inbox"
					onClick={onClose}
				>
					×
				</Button>
				<Tick
					label="Desktop notifications"
					checked={notifications.checked}
					onChange={notifications.turn}
					hint={`${notifications.missing || "Your system settings must allow them too."} Nothing arrives when the tab is closed.`}
					disabledBecause={
						notifications.supported
							? undefined
							: "This browser has no desktop notifications."
					}
				/>
			</div>
			<InboxEntries entries={entries} onOpen={onOpen} />
		</>
	);
	return (
		<>
			{/* Announces nothing, but Base UI hides no aria-live element behind an open dialog. */}
			<div ref={place} aria-live={open ? undefined : "off"} />
			<Dialog.Root open={open} onOpenChange={(next) => !next && onClose()}>
				<Dialog.Portal
					ref={beside ? passFocusBack : undefined}
					container={place}
					keepMounted={beside}
				>
					{!beside && <Dialog.Backdrop className="pane-backdrop" />}
					{/* One popup for both, so what is in it outlives a move with its focus. */}
					<Dialog.Popup
						className="pane inbox"
						initialFocus={() =>
							document.getElementById(openId(focusEntry)) ?? true
						}
						finalFocus={!beside}
						{...(beside && BESIDE)}
					>
						{contents}
					</Dialog.Popup>
				</Dialog.Portal>
			</Dialog.Root>
		</>
	);
}
