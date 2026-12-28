import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { Field } from "@base-ui/react/field";
import { Input } from "@base-ui/react/input";
import {
	type FormEvent,
	type ReactNode,
	useEffect,
	useEffectEvent,
	useId,
	useRef,
	useState,
} from "react";
import { SendButton } from "./CommandButton";
import { Confirm, TranscriptsConfirm } from "./Confirm";
import { PathField, PathPicker } from "./FolderPicker";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";
import { PixelSelect, SelectField } from "./SelectField";
import {
	navigate,
	type Project,
	request,
	upsertProject,
	useFarm,
	type WorktreeEntry,
} from "./store";
import { TextField } from "./TextField";

const TRACKERS = [
	{ value: "azure_devops", label: "Azure DevOps" },
	{ value: "github", label: "GitHub" },
] as const;

const ITERATIONS = [
	{ value: "current", label: "The team's current iteration" },
	{ value: "under", label: "A fixed iteration path" },
	{ value: "any", label: "Any iteration" },
] as const;

const ENTRY_KINDS = [
	{ value: "script", label: "Script" },
	{ value: "skill", label: "Skill" },
] as const;

type Props = {
	open: boolean;
	project?: Project;
	/** A notification was clicked: the dialog closes, but asks first when that loses something. */
	leaving: boolean;
	onStay: () => void;
	onClose: () => void;
	onWarned: () => void;
};

export function ProjectDialog({ open, onClose, ...form }: Props) {
	// A save on its way keeps the dialog open, whatever closes it: the answer may bring a warning.
	const [saving, setSaving] = useState(false);
	const [removals, setRemovals] = useState(0);
	return (
		<Dialog.Root
			open={open || saving}
			onOpenChange={(next) => !next && !saving && onClose()}
		>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop" />
				<Dialog.Popup className="dialog panel">
					<ProjectForm
						key={removals}
						{...form}
						saving={saving}
						onSaving={setSaving}
						onClose={onClose}
						onRemoved={() => {
							// With no project left the dialog stays open, so the form has to start again.
							setRemovals((n) => n + 1);
							onClose();
						}}
					/>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}

const noEntry = (kind: WorktreeEntry["kind"]): WorktreeEntry => ({
	kind,
	name: "",
	arguments: "",
});

function WorktreeEntryRow({
	noun,
	entry,
	clonePath,
	onChange,
	children,
}: {
	noun: "Setup" | "Teardown";
	entry: WorktreeEntry;
	clonePath: string;
	onChange: (entry: WorktreeEntry) => void;
	/** What the script or skill must do. */
	children: ReactNode;
}) {
	const contract = useId();
	const isScript = entry.kind === "script";
	const usedFor = noun.toLowerCase();
	return (
		<fieldset className="field" aria-describedby={contract}>
			<legend>Worktree {usedFor} (optional)</legend>
			<div className="path-row">
				<PixelSelect
					aria-label={`${noun} type`}
					options={ENTRY_KINDS}
					value={entry.kind}
					onChange={(kind) => kind !== entry.kind && onChange(noEntry(kind))}
				/>
				{isScript ? (
					<PathPicker
						label={`${noun} script`}
						title={`Choose ${usedFor} script`}
						value={entry.name}
						root={clonePath}
						onChange={(name) => onChange({ ...entry, name })}
					/>
				) : (
					<Input
						className="pixel-input"
						aria-label={`${noun} skill`}
						placeholder="skill name"
						value={entry.name}
						onValueChange={(name) => onChange({ ...entry, name })}
					/>
				)}
				{isScript && entry.name && (
					<span ref={passFocusOn}>
						<Button
							type="button"
							className="pixel-button"
							aria-label={`Remove ${usedFor} script`}
							onClick={() => onChange(noEntry("script"))}
						>
							×
						</Button>
					</span>
				)}
			</div>
			{isScript && (
				<TextField
					label={`${noun} arguments (optional)`}
					value={entry.arguments}
					onChange={(text) => onChange({ ...entry, arguments: text })}
					optional
					disabled={!entry.name}
				/>
			)}
			<small id={contract}>
				{isScript &&
					"The script must be executable and on the default branch, because a new worktree holds only what git tracks. Its arguments can use $WORKTREE_PORT. "}
				{children}
			</small>
		</fieldset>
	);
}

function Rows<T>(props: {
	legend: string;
	noun: string;
	rows: T[];
	blank: T;
	hint?: string;
	onChange: (rows: T[]) => void;
	children: (row: T, place: number, onRow: (row: T) => void) => ReactNode;
}) {
	const { noun, rows, onChange } = props;
	const hint = useId();
	return (
		<fieldset className="field" aria-describedby={props.hint && hint}>
			<legend>{props.legend}</legend>
			{rows.map((row, index) => (
				// biome-ignore lint/suspicious/noArrayIndexKey: the rows hold no state, and the focus stays in place
				<div key={index} ref={passFocusOn} className="path-row">
					{props.children(row, index + 1, (changed) =>
						onChange(rows.with(index, changed)),
					)}
					<Button
						type="button"
						className="pixel-button"
						aria-label={`Remove ${noun} ${index + 1}`}
						onClick={() => onChange(rows.toSpliced(index, 1))}
					>
						×
					</Button>
				</div>
			))}
			<Button
				type="button"
				className="pixel-button"
				onClick={() => onChange([...rows, props.blank])}
			>
				Add {noun}
			</Button>
			{props.hint && <small id={hint}>{props.hint}</small>}
		</fieldset>
	);
}

function RemoveProject({
	project,
	disabled,
	onConfirm,
}: {
	project: Project;
	disabled: boolean;
	onConfirm: () => void;
}) {
	const blockers =
		useFarm((s) => s.farm.polls[project.id]?.removalBlockers) ?? [];
	const unsent = useFarm(
		(s) =>
			s.inbox.filter((e) => e.kind === "reply" && e.project === project.id)
				.length,
	);
	const replies =
		unsent === 1
			? " 1 unsent Proposed reply goes too."
			: ` ${unsent} unsent Proposed replies go too.`;
	const blocked = blockers.length > 0;
	const reason = useId();
	const trigger = useRef<HTMLButtonElement>(null);
	const [asking, setAsking] = useState(false);
	if (asking && blocked) setAsking(false);
	return (
		<div className="remove-project">
			<Button
				ref={trigger}
				type="button"
				className="pixel-button bad"
				disabled={disabled || blocked}
				focusableWhenDisabled
				aria-describedby={blocked ? reason : undefined}
				onClick={() => setAsking(true)}
			>
				Remove project
			</Button>
			{blocked && (
				<small id={reason}>Not possible yet: {blockers.join("; ")}.</small>
			)}
			{asking && (
				<TranscriptsConfirm
					title={`Remove ${project.name}?`}
					description={`The factory forgets the project, with its settings, plots, inbox entries, runs and transcripts. The clone, its branches and the tracker stay as they are.${unsent ? replies : ""}`}
					action="Remove"
					url={`/api/projects/${project.id}/transcripts`}
					trigger={trigger}
					onClose={() => setAsking(false)}
					onConfirm={() => {
						setAsking(false);
						onConfirm();
					}}
				/>
			)}
		</div>
	);
}

function ProjectForm({
	project,
	saving,
	leaving,
	onSaving,
	onStay,
	onClose,
	onWarned,
	onRemoved,
}: Omit<Props, "open"> & {
	saving: boolean;
	onSaving: (saving: boolean) => void;
	onRemoved: () => void;
}) {
	const [savedId, setSavedId] = useState(project?.id);
	const removed = useFarm(
		(s) =>
			savedId !== undefined && !s.farm.projects.some((p) => p.id === savedId),
	);
	const afterRemoval = useEffectEvent(onRemoved);
	useEffect(() => {
		if (removed) afterRemoval();
	}, [removed]);
	const [name, setName] = useState(project?.name ?? "");
	const [tracker, setTracker] = useState(project?.tracker ?? "github");
	const [trackerUrl, setTrackerUrl] = useState(project?.trackerUrl ?? "");
	const [areaPath, setAreaPath] = useState(project?.areaPath ?? "");
	const saved = project?.iteration ?? "current";
	const [iteration, setIteration] = useState(
		typeof saved === "object" ? "under" : saved,
	);
	const [iterationPath, setIterationPath] = useState(
		typeof saved === "object" ? saved.under : "",
	);
	const [team, setTeam] = useState(project?.team ?? "");
	const [clonePath, setClonePath] = useState(project?.clonePath ?? "");
	const [gateCommands, setGateCommands] = useState(
		project?.qualityGateCommands.join("\n") ?? "",
	);
	const [branchNameTemplate, setBranchNameTemplate] = useState(
		project?.branchNameTemplate ?? "{kind}/{id}-{slug}",
	);
	const [variables, setVariables] = useState(
		project?.environmentVariables ?? [],
	);
	const [instructionFiles, setInstructionFiles] = useState(
		project?.instructionFiles ?? [],
	);
	const [workingDirectories, setWorkingDirectories] = useState(
		project?.workingDirectories ?? [],
	);
	const [defaultDirectory, setDefaultDirectory] = useState(
		project?.defaultWorkingDirectory ?? null,
	);
	const [browserSkill, setBrowserSkill] = useState(project?.browserSkill ?? "");
	const [worktreeSetup, setWorktreeSetup] = useState(
		project?.worktreeSetup ?? noEntry("script"),
	);
	const [worktreeTeardown, setWorktreeTeardown] = useState(
		project?.worktreeTeardown ?? noEntry("script"),
	);
	const [error, setError] = useState<string>();
	const [warning, setWarning] = useState<string>();
	const settings = {
		name,
		tracker,
		trackerUrl,
		...(tracker === "azure_devops" && {
			areaPath,
			iteration: iteration === "under" ? { under: iterationPath } : iteration,
			team,
		}),
		clonePath,
		qualityGateCommands: gateCommands.split("\n"),
		branchNameTemplate,
		environmentVariables: variables.filter((v) => (v.name + v.value).trim()),
		instructionFiles,
		workingDirectories: workingDirectories.filter(Boolean),
		defaultWorkingDirectory: defaultDirectory,
		browserSkill,
		worktreeSetup,
		worktreeTeardown,
	};
	const typed = JSON.stringify(settings);
	const [stored, setStored] = useState(typed);
	const asking = leaving && (saving || error !== undefined || typed !== stored);
	// No button opens the warning. Left empty, the focus returns to where it was in the dialog.
	const noTrigger = useRef<HTMLButtonElement>(null);
	useEffect(() => {
		if (leaving && !asking) onClose();
	}, [leaving, asking, onClose]);

	async function save(event: FormEvent) {
		event.preventDefault();
		onSaving(true);
		setError(undefined);
		setWarning(undefined);
		const { body, error } = await request<{
			project: Project;
			warning: string | null;
		}>(
			savedId === undefined ? "/api/projects" : `/api/projects/${savedId}`,
			savedId === undefined ? "POST" : "PUT",
			settings,
		);
		onSaving(false);
		setError(error);
		if (!body) return;
		setStored(typed);
		setSavedId(body.project.id);
		upsertProject(body.project);
		navigate(`/projects/${body.project.id}`);
		if (body.warning) {
			setWarning(body.warning);
			onWarned();
		} else {
			onClose();
		}
	}

	async function remove() {
		onSaving(true);
		setError(undefined);
		const url = `/api/projects/${project?.id}/remove`;
		const { error } = await request(url, "POST", {});
		onSaving(false);
		setError(error);
		if (!error) onClose();
	}

	return (
		<form className="project-form" onSubmit={save}>
			<Dialog.Title>{project ? "Edit project" : "Add project"}</Dialog.Title>
			<TextField label="Name" value={name} onChange={setName} />
			<SelectField
				label="Tracker"
				options={TRACKERS}
				value={tracker}
				onChange={setTracker}
			/>
			<TextField
				label="Tracker URL"
				value={trackerUrl}
				onChange={setTrackerUrl}
			/>
			{tracker === "azure_devops" && (
				<>
					<TextField
						label="Area path"
						value={areaPath}
						onChange={setAreaPath}
					/>
					<SelectField
						label="Iteration"
						options={ITERATIONS}
						value={iteration}
						onChange={setIteration}
					/>
					{iteration === "current" && (
						<TextField
							label="Team (empty for the default team)"
							value={team}
							onChange={setTeam}
							optional
						/>
					)}
					{iteration === "under" && (
						<TextField
							label="Iteration path"
							value={iterationPath}
							onChange={setIterationPath}
						/>
					)}
				</>
			)}
			<PathField label="Clone path" value={clonePath} onChange={setClonePath} />
			<Field.Root className="field">
				<Field.Label>Quality gate commands (one per line)</Field.Label>
				<Field.Control
					className="pixel-input"
					render={<textarea rows={2} />}
					value={gateCommands}
					onValueChange={setGateCommands}
				/>
			</Field.Root>
			<TextField
				label="Branch name template"
				value={branchNameTemplate}
				onChange={setBranchNameTemplate}
			/>
			<Rows
				legend="Environment variables"
				noun="variable"
				rows={variables}
				blank={{ name: "", value: "" }}
				onChange={setVariables}
			>
				{(variable, place, onRow) =>
					(["name", "value"] as const).map((part) => (
						<Input
							key={part}
							className="pixel-input"
							aria-label={`Variable ${place} ${part}`}
							placeholder={part}
							value={variable[part]}
							onValueChange={(text) => onRow({ ...variable, [part]: text })}
						/>
					))
				}
			</Rows>
			<Rows
				legend="Instruction files (paths relative to the clone)"
				noun="instruction file"
				rows={instructionFiles}
				blank=""
				onChange={setInstructionFiles}
			>
				{(file, place, onRow) => (
					<PathPicker
						label={`Instruction file ${place}`}
						title="Choose instruction file"
						value={file}
						root={clonePath}
						onChange={onRow}
					/>
				)}
			</Rows>
			<Rows
				legend="Working directories (paths relative to the clone)"
				noun="working directory"
				rows={workingDirectories}
				blank=""
				hint={
					'Agents that start below the root do not load the root\'s .claude/settings.json (hooks, permission rules, plugins). To keep those, start in "." and add the other directories.'
				}
				onChange={(rows) => {
					setWorkingDirectories(rows);
					if (!defaultDirectory || !rows.includes(defaultDirectory))
						setDefaultDirectory(rows.find(Boolean) ?? null);
				}}
			>
				{(folder, place, onRow) => (
					<>
						<PathPicker
							label={`Working directory ${place}`}
							title="Choose working directory"
							value={folder}
							root={clonePath}
							folder
							onChange={(path) => {
								onRow(path);
								const others = workingDirectories.toSpliced(place - 1, 1);
								if (
									folder &&
									folder === defaultDirectory &&
									!others.includes(folder)
								)
									setDefaultDirectory(path);
							}}
						/>
						<label className="tick">
							<input
								type="radio"
								className="tick-box"
								name="default-working-directory"
								aria-label={`Working directory ${place} is the default`}
								disabled={!folder}
								checked={
									folder !== "" &&
									folder === defaultDirectory &&
									workingDirectories.indexOf(folder) === place - 1
								}
								onChange={() => setDefaultDirectory(folder)}
							/>
							Default
						</label>
					</>
				)}
			</Rows>
			<TextField
				label="Browser skill (optional)"
				value={browserSkill}
				onChange={setBrowserSkill}
				optional
				hint="Opens the app on the port in WORKTREE_PORT and signs in. A run needs it for browser checks."
			/>
			<WorktreeEntryRow
				noun="Setup"
				entry={worktreeSetup}
				clonePath={clonePath}
				onChange={setWorktreeSetup}
			>
				Runs in each new worktree before Verify. It must start the app on the
				port in WORKTREE_PORT, in the background and with its output sent to a
				file. The app must pick up code changes without a restart. The setup
				must be safe to run twice.
			</WorktreeEntryRow>
			<WorktreeEntryRow
				noun="Teardown"
				entry={worktreeTeardown}
				clonePath={clonePath}
				onChange={setWorktreeTeardown}
			>
				Runs in the worktree once every pull request is merged, or when you tear
				it down. It must stop the app and remove the worktree, because it
				replaces the factory's own cleanup. The teardown must be safe to run
				twice. Without one, the factory removes the worktree, and its branch
				when no commit is lost.
			</WorktreeEntryRow>
			<FormError error={error} />
			{warning && (
				<p className="form-warning" role="status" aria-label="Warning">
					Saved, but the auth check failed. {warning}
				</p>
			)}
			<div className="form-actions">
				{project && (
					<RemoveProject
						project={project}
						disabled={saving}
						onConfirm={remove}
					/>
				)}
				<Button
					type="button"
					className="pixel-button"
					disabled={saving}
					onClick={onClose}
				>
					Close
				</Button>
				<SendButton
					type="submit"
					className="pixel-button go"
					disabled={saving || !clonePath}
				>
					Save
				</SendButton>
			</div>
			{asking && (
				<Confirm
					title="Leave without saving?"
					description="The unsaved changes in the project dialog will be lost."
					action="Leave"
					checked={!saving}
					trigger={noTrigger}
					onClose={onStay}
					onConfirm={onClose}
				>
					{saving && <p role="status">Saving…</p>}
				</Confirm>
			)}
		</form>
	);
}
