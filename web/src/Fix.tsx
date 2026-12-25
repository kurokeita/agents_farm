import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import {
	type ReactNode,
	type RefObject,
	useEffect,
	useRef,
	useState,
} from "react";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";
import { ItemContent } from "./ItemContent";
import { StartSettings } from "./RunSettingsDialog";
import { Tick } from "./RunSettingsFields";
import {
	type LeftToFix,
	type Project,
	postCommand,
	type ReworkRow,
	type RunSettings,
	request,
	useFarm,
} from "./store";
import { TextField } from "./TextField";

type Pick = { ticked: boolean; instruction: string; details: boolean };

const NOT_PICKED: Pick = { ticked: false, instruction: "", details: false };

const at = (file: string, line: number | null) =>
	line === null ? file : `${file}:${line}`;

const findingRow = ({
	run,
	number,
}: LeftToFix["findings"][number]): ReworkRow => ({ finding: { run, number } });

const threadRow = ({ id }: LeftToFix["threads"][number]): ReworkRow => ({
	thread: { id },
});

function Row({
	name,
	pick,
	onPick,
	children,
}: {
	name: string;
	pick: Pick;
	onPick: (pick: Pick) => void;
	children: ReactNode;
}) {
	const { ticked, instruction, details } = pick;
	const change = (changes: Partial<Pick>) => onPick({ ...pick, ...changes });
	return (
		<li>
			<fieldset className="card fix-row" aria-label={name}>
				<Tick
					label={name}
					checked={ticked}
					onChange={(ticked) => change({ ticked })}
				/>
				{ticked && (
					<>
						<TextField
							label="Instruction for this row"
							rows={2}
							value={instruction}
							onChange={(instruction) => change({ instruction })}
							optional
						/>
						<Tick
							label="Details"
							hint="The agent explains it in the inbox first, and asks you Fix or Skip."
							checked={details}
							onChange={(details) => change({ details })}
						/>
					</>
				)}
				{children}
			</fieldset>
		</li>
	);
}

function FixDialog({
	project,
	number,
	url,
	trigger,
	onClose,
}: {
	project: Project;
	number: number;
	url: string;
	trigger: RefObject<HTMLButtonElement | null>;
	onClose: () => void;
}) {
	const list = `/api/projects/${project.id}/work-items/${number}/rework`;
	const hasBrowserSkill = project.browserSkill !== null;
	const [read, setRead] = useState<{ body?: LeftToFix; error?: string }>();
	const [picks, setPicks] = useState<Record<string, Pick>>({});
	const [instructions, setInstructions] = useState("");
	const [settings, setSettings] = useState<RunSettings>(() => {
		const { runDefaults } = useFarm.getState();
		return {
			...runDefaults,
			reviewerCount: 1,
			browserChecks: runDefaults.browserChecks && hasBrowserSkill,
			instructionFiles: [],
		};
	});
	const [starting, setStarting] = useState(false);
	const [error, setError] = useState<string>();
	const popup = useRef<HTMLDivElement>(null);
	useEffect(() => {
		request<LeftToFix>(list).then(setRead);
	}, [list]);

	const { findings = [], threads = [] } = read?.body ?? {};
	const listed: ReworkRow[] = [
		...findings.map(findingRow),
		...threads.map(threadRow),
	];
	const rowProps = (row: ReworkRow) => {
		const key = JSON.stringify(row);
		return {
			key,
			pick: picks[key] ?? NOT_PICKED,
			onPick: (pick: Pick) => setPicks({ ...picks, [key]: pick }),
		};
	};
	const rows = listed.flatMap((row) => {
		const { ticked, ...rest } = rowProps(row).pick;
		return ticked ? [{ ...row, ...rest }] : [];
	});

	async function start() {
		setStarting(true);
		setError(undefined);
		const data = { settings, rows, instructions };
		const failure = await postCommand(project.id, number, "rework", data);
		if (!failure) return onClose();
		// A row that has left the list may be why.
		const again = await request<LeftToFix>(list);
		if (again.body) setRead(again);
		setError(failure);
		setStarting(false);
	}

	return (
		<Dialog.Root open onOpenChange={(next) => !next && !starting && onClose()}>
			{/* By default it would mount in the detail pane's portal, under the pane. */}
			<Dialog.Portal container={document.body}>
				<Dialog.Backdrop className="dialog-backdrop" forceRender />
				<Dialog.Popup
					ref={popup}
					className="dialog panel run-settings fix-dialog"
					// The rows come later, above whatever would have the focus.
					initialFocus={popup}
					// A start takes its button away.
					finalFocus={() =>
						trigger.current ??
						document.querySelector<HTMLElement>(".pane:not(.inbox)")
					}
				>
					<Dialog.Title>Fix #{number}</Dialog.Title>
					<div role="status">
						{!read && "Reading what is left to fix…"}
						{read?.body &&
							listed.length === 0 &&
							"Nothing is left to fix. Instructions alone can start a rework run too."}
					</div>
					<FormError
						error={
							read?.error && `Could not read what is left to fix. ${read.error}`
						}
					/>
					{findings.length > 0 && (
						<section>
							<h3>Parked findings · {findings.length}</h3>
							<ul className="cards">
								{findings.map((finding) => {
									const { key, ...row } = rowProps(findingRow(finding));
									return (
										<Row key={key} name={finding.title} {...row}>
											<small>
												{at(finding.file, finding.line)} · {finding.score}{" "}
												{finding.verdict} · run {finding.run}
											</small>
											<ItemContent body={finding.body} url={url} />
											<small>Why it is parked: {finding.reason}</small>
										</Row>
									);
								})}
							</ul>
						</section>
					)}
					{threads.length > 0 && (
						<section>
							<h3>Review threads · {threads.length}</h3>
							<ul className="cards">
								{threads.map((thread) => {
									const { file, line } = thread;
									const { key, ...row } = rowProps(threadRow(thread));
									const place = file ? at(file, line) : "the pull request";
									return (
										<Row key={key} name={`Thread on ${place}`} {...row}>
											<div className="chips">
												{thread.addressed && (
													<span className="chip passed">addressed</span>
												)}
												<a href={thread.url} target="_blank" rel="noopener">
													Open it in the tracker
												</a>
											</div>
											{thread.comments.map(({ author, body }, place) => (
												// biome-ignore lint/suspicious/noArrayIndexKey: a comment has no id, and the list never reorders
												<div key={place}>
													<b>{author}</b>
													<ItemContent body={body} url={thread.url} />
												</div>
											))}
										</Row>
									);
								})}
							</ul>
						</section>
					)}
					<TextField
						label="Anything else to fix"
						rows={3}
						value={instructions}
						onChange={setInstructions}
						optional
					/>
					<StartSettings
						settings={settings}
						onChange={(changes) => setSettings({ ...settings, ...changes })}
						instructionFiles={project.instructionFiles}
						hasBrowserSkill={hasBrowserSkill}
					/>
					<div className="fix-actions">
						<FormError error={error} />
						<div className="form-actions">
							<Button
								className="pixel-button"
								disabled={starting}
								onClick={onClose}
							>
								Cancel
							</Button>
							<Button
								className="pixel-button go"
								disabled={
									starting || (rows.length === 0 && !instructions.trim())
								}
								focusableWhenDisabled
								onClick={start}
							>
								Fix
							</Button>
						</div>
					</div>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}

export function Fix({
	offered,
	...item
}: {
	project: Project;
	number: number;
	url: string;
	/** Going false leaves an open dialog alone, with what the dev typed in it. */
	offered: boolean;
}) {
	const [open, setOpen] = useState(false);
	const trigger = useRef<HTMLButtonElement>(null);
	return (
		<>
			{offered && (
				<span ref={passFocusOn}>
					<Button
						ref={trigger}
						className="pixel-button tiny"
						onClick={() => setOpen(true)}
					>
						Fix
					</Button>
				</span>
			)}
			{open && (
				<FixDialog {...item} trigger={trigger} onClose={() => setOpen(false)} />
			)}
		</>
	);
}
