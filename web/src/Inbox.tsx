import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { Input } from "@base-ui/react/input";
import { type RefObject, useRef, useState } from "react";
import { ItemContent } from "./ItemContent";
import {
	answerQuestion,
	type Draft,
	type InboxEntry,
	saveDraft,
	useFarm,
} from "./store";

type OpenItem = (entry: InboxEntry) => void;

const NO_DRAFT: Draft = { chosen: [], text: "" };
const openId = (entry: number | undefined) => `open-entry-${entry}`;

/** An answered entry goes away with the focused button, so its panel takes the focus. */
const passFocusOn = (entry: HTMLLIElement) => () => {
	if (entry.contains(document.activeElement))
		entry.closest<HTMLElement>("[tabindex]")?.focus();
};

function Question({ entry, onOpen }: { entry: InboxEntry; onOpen?: OpenItem }) {
	const project = useFarm((s) =>
		s.farm.projects.find((p) => p.id === entry.project),
	);
	const item = useFarm((s) =>
		s.farm.polls[entry.project]?.workItems?.find(
			(w) => w.number === entry.workItem,
		),
	);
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
		<li ref={passFocusOn} className="card entry">
			{onOpen && (
				<small>
					{project?.name} ·{" "}
					<Button
						id={openId(entry.id)}
						className="card-title"
						onClick={() => onOpen(entry)}
					>
						Open #{entry.workItem} {item?.title}
					</Button>
				</small>
			)}
			<b>{entry.title}</b>
			<ItemContent
				body={entry.body}
				url={item?.url ?? project?.trackerUrl ?? ""}
			/>
			<form
				aria-label={entry.title}
				onSubmit={(e) => {
					e.preventDefault();
					send(answers);
				}}
			>
				{entry.options.map(({ label, description }) => (
					<Button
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
					</Button>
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
					<Button
						type="submit"
						className="pixel-button go"
						disabled={busy || answers.length === 0}
						focusableWhenDisabled
					>
						Answer
					</Button>
				</div>
			</form>
			{error && (
				<p className="form-error" role="alert">
					{error}
				</p>
			)}
		</li>
	);
}

export function InboxEntries({
	entries,
	onOpen,
}: {
	entries: InboxEntry[];
	onOpen?: OpenItem;
}) {
	if (entries.length === 0) return <p>Nothing waits on you.</p>;
	return (
		<ul className="cards">
			{entries.map((entry) => (
				<Question key={entry.id} entry={entry} onOpen={onOpen} />
			))}
		</ul>
	);
}

export function InboxPanel({
	open,
	entries,
	container,
	onClose,
	onOpen,
}: {
	open: boolean;
	entries: InboxEntry[];
	container: RefObject<HTMLElement | null>;
	onClose: () => void;
	onOpen: OpenItem;
}) {
	const lastOpened = useRef<number>(undefined);
	const close = () => {
		lastOpened.current = undefined;
		onClose();
	};
	return (
		<Dialog.Root open={open} onOpenChange={(next) => !next && close()}>
			<Dialog.Portal container={container}>
				<Dialog.Backdrop className="pane-backdrop" />
				<Dialog.Popup
					className="pane inbox"
					initialFocus={() =>
						document.getElementById(openId(lastOpened.current)) ?? true
					}
				>
					<Dialog.Title>Inbox</Dialog.Title>
					<InboxEntries
						entries={entries}
						onOpen={(entry) => {
							lastOpened.current = entry.id;
							onOpen(entry);
						}}
					/>
					<Button className="pixel-button" onClick={close}>
						Close the inbox
					</Button>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}
