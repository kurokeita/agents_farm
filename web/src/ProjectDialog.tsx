import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { Field } from "@base-ui/react/field";
import { Select } from "@base-ui/react/select";
import { type FormEvent, useId, useState } from "react";
import { PathField } from "./FolderPicker";
import { navigate, type Project, upsertProject } from "./store";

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
	return (
		<Dialog.Root open={open} onOpenChange={(next) => !next && onClose()}>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop" />
				<Dialog.Popup className="dialog">
					<ProjectForm
						project={project}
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

function ProjectForm({
	project,
	onClose,
	onWarned,
}: Pick<Props, "project" | "onClose" | "onWarned">) {
	const [savedId, setSavedId] = useState(project?.id);
	const [name, setName] = useState(project?.name ?? "");
	const [tracker, setTracker] = useState<string>(project?.tracker ?? "github");
	const [trackerUrl, setTrackerUrl] = useState(project?.trackerUrl ?? "");
	const [clonePath, setClonePath] = useState(project?.clonePath ?? "");
	const [error, setError] = useState<string>();
	const [warning, setWarning] = useState<string>();
	const [saving, setSaving] = useState(false);
	const trackerLabel = useId();

	async function save(event: FormEvent) {
		event.preventDefault();
		setSaving(true);
		setError(undefined);
		setWarning(undefined);
		try {
			const res = await fetch(
				savedId === undefined ? "/api/projects" : `/api/projects/${savedId}`,
				{
					method: savedId === undefined ? "POST" : "PUT",
					headers: { "content-type": "application/json" },
					body: JSON.stringify({ name, tracker, trackerUrl, clonePath }),
				},
			);
			const body = await res.json();
			if (!res.ok) {
				setError(body.error);
				return;
			}
			setSavedId(body.project.id);
			upsertProject(body.project);
			navigate(`/projects/${body.project.id}`);
			if (body.warning) {
				setWarning(body.warning);
				onWarned();
			} else {
				onClose();
			}
		} catch {
			setError("Could not reach the factory.");
		} finally {
			setSaving(false);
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
			{error && (
				<p className="form-error" role="alert">
					{error}
				</p>
			)}
			{warning && (
				<p className="form-warning" role="status" aria-label="Warning">
					Saved, but the auth check failed. {warning}
				</p>
			)}
			<div className="form-actions">
				<Button type="button" className="pixel-button" onClick={onClose}>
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
