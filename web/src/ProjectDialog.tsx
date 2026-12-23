import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { Field } from "@base-ui/react/field";
import { Input } from "@base-ui/react/input";
import { Select } from "@base-ui/react/select";
import { type FormEvent, useId, useState } from "react";
import { PathField } from "./FolderPicker";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";
import { navigate, type Project, request, upsertProject } from "./store";

const TRACKERS = [
	{ value: "azure_devops", label: "Azure DevOps" },
	{ value: "github", label: "GitHub" },
] as const;

type Props = {
	open: boolean;
	project?: Project;
	onClose: () => void;
	onWarned: () => void;
};

export function ProjectDialog({ open, project, onClose, onWarned }: Props) {
	// A save on its way keeps the dialog open, whatever closes it: the answer may bring a warning.
	const [saving, setSaving] = useState(false);
	return (
		<Dialog.Root
			open={open || saving}
			onOpenChange={(next) => !next && !saving && onClose()}
		>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop" />
				<Dialog.Popup className="dialog panel">
					<ProjectForm
						project={project}
						saving={saving}
						onSaving={setSaving}
						onClose={onClose}
						onWarned={onWarned}
					/>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}

function TextField(props: {
	label: string;
	value: string;
	onChange: (value: string) => void;
}) {
	return (
		<Field.Root className="field">
			<Field.Label>{props.label}</Field.Label>
			<Field.Control
				className="pixel-input"
				required
				value={props.value}
				onChange={(e) => props.onChange(e.target.value)}
			/>
		</Field.Root>
	);
}

type Variables = Project["environmentVariables"];

function VariableRows(props: {
	variables: Variables;
	onChange: (variables: Variables) => void;
}) {
	const { variables, onChange } = props;
	return (
		<fieldset className="field">
			<legend>Environment variables</legend>
			{variables.map((variable, index) => (
				// biome-ignore lint/suspicious/noArrayIndexKey: the rows hold no state, and the focus stays in place
				<div key={index} ref={passFocusOn} className="path-row">
					{(["name", "value"] as const).map((part) => (
						<Input
							key={part}
							className="pixel-input"
							aria-label={`Variable ${index + 1} ${part}`}
							placeholder={part}
							value={variable[part]}
							onValueChange={(text) =>
								onChange(variables.with(index, { ...variable, [part]: text }))
							}
						/>
					))}
					<Button
						type="button"
						className="pixel-button"
						aria-label={`Remove variable ${index + 1}`}
						onClick={() => onChange(variables.filter((v) => v !== variable))}
					>
						×
					</Button>
				</div>
			))}
			<Button
				type="button"
				className="pixel-button"
				onClick={() => onChange([...variables, { name: "", value: "" }])}
			>
				Add variable
			</Button>
		</fieldset>
	);
}

function ProjectForm({
	project,
	saving,
	onSaving,
	onClose,
	onWarned,
}: Pick<Props, "project" | "onClose" | "onWarned"> & {
	saving: boolean;
	onSaving: (saving: boolean) => void;
}) {
	const [savedId, setSavedId] = useState(project?.id);
	const [name, setName] = useState(project?.name ?? "");
	const [tracker, setTracker] = useState<string>(project?.tracker ?? "github");
	const [trackerUrl, setTrackerUrl] = useState(project?.trackerUrl ?? "");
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
	const [error, setError] = useState<string>();
	const [warning, setWarning] = useState<string>();
	const trackerLabel = useId();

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
			{
				name,
				tracker,
				trackerUrl,
				clonePath,
				qualityGateCommands: gateCommands.split("\n"),
				branchNameTemplate,
				environmentVariables: variables.filter((v) =>
					(v.name + v.value).trim(),
				),
			},
		);
		onSaving(false);
		setError(error);
		if (!body) return;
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

	return (
		<form className="project-form" onSubmit={save}>
			<Dialog.Title>{project ? "Edit project" : "Add project"}</Dialog.Title>
			<TextField label="Name" value={name} onChange={setName} />
			<div className="field">
				<span id={trackerLabel}>Tracker</span>
				<Select.Root
					items={TRACKERS}
					value={tracker}
					onValueChange={(v) => v && setTracker(v)}
				>
					<Select.Trigger
						className="pixel-button"
						aria-labelledby={trackerLabel}
					>
						<Select.Value />
					</Select.Trigger>
					<Select.Portal>
						<Select.Positioner>
							<Select.Popup className="pixel-popup">
								{TRACKERS.map((t) => (
									<Select.Item
										key={t.value}
										value={t.value}
										className="pixel-option"
									>
										<Select.ItemText>{t.label}</Select.ItemText>
									</Select.Item>
								))}
							</Select.Popup>
						</Select.Positioner>
					</Select.Portal>
				</Select.Root>
			</div>
			<TextField
				label="Tracker URL"
				value={trackerUrl}
				onChange={setTrackerUrl}
			/>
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
			<VariableRows variables={variables} onChange={setVariables} />
			<FormError error={error} />
			{warning && (
				<p className="form-warning" role="status" aria-label="Warning">
					Saved, but the auth check failed. {warning}
				</p>
			)}
			<div className="form-actions">
				<Button
					type="button"
					className="pixel-button"
					disabled={saving}
					onClick={onClose}
				>
					Close
				</Button>
				<Button
					type="submit"
					className="pixel-button go"
					disabled={saving || !clonePath}
				>
					Save
				</Button>
			</div>
		</form>
	);
}
