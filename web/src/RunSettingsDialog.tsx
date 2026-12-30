import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { type RefObject, useState } from "react";
import { SendButton } from "./CommandButton";
import { freeFarmhands } from "./farmhands";
import { triggerOrPane } from "./focus";
import { RunSettingsFields, Tick } from "./RunSettingsFields";
import { SelectField } from "./SelectField";
import {
	type Project,
	type RunSettings,
	type StartCommand,
	useFarm,
} from "./store";

export function StartSettings({
	settings,
	onChange,
	triageOnly,
	reviewOnly,
	prove,
	onProve,
	project,
}: {
	prove?: boolean;
	onProve?: (prove: boolean) => void;
	settings: RunSettings;
	onChange: (changes: Partial<RunSettings>) => void;
	triageOnly?: boolean;
	reviewOnly?: boolean;
	project: Project;
}) {
	const allBusy = useFarm((s) => freeFarmhands(s.farm.farmhands).length === 0);
	const { instructionFiles, workingDirectories } = project;
	const ticked = settings.instructionFiles;
	const { startDirectory, addedDirectories } = settings;
	return (
		<>
			<RunSettingsFields
				settings={settings}
				onChange={onChange}
				triageOnly={triageOnly}
				reviewOnly={reviewOnly}
				prove={prove}
				onProve={onProve}
				noBrowserChecksBecause={
					project.browserSkill === null
						? "This project has no browser skill."
						: undefined
				}
			/>
			{workingDirectories.length > 0 && (
				<fieldset className="field">
					<legend>Working directories</legend>
					<SelectField
						label="Start in"
						options={workingDirectories.map((folder) => ({
							value: folder,
							label: folder,
						}))}
						value={startDirectory ?? ""}
						onChange={(start) =>
							onChange({
								startDirectory: start,
								addedDirectories: addedDirectories.filter((f) => f !== start),
							})
						}
					/>
					{workingDirectories
						.filter((folder) => folder !== startDirectory)
						.map((folder) => (
							<Tick
								key={folder}
								label={`Add ${folder}`}
								checked={addedDirectories.includes(folder)}
								onChange={(tick) =>
									onChange({
										addedDirectories: workingDirectories.filter((f) =>
											f === folder ? tick : addedDirectories.includes(f),
										),
									})
								}
							/>
						))}
				</fieldset>
			)}
			{instructionFiles.length > 0 && (
				<fieldset className="field">
					<legend>Instruction files</legend>
					{instructionFiles.map((file) => (
						<Tick
							key={file}
							label={file}
							checked={ticked.includes(file)}
							onChange={(tick) =>
								onChange({
									instructionFiles: instructionFiles.filter((f) =>
										f === file ? tick : ticked.includes(f),
									),
								})
							}
						/>
					))}
				</fieldset>
			)}
			{allBusy && (
				<p role="status">No farmhand is free, so the run will wait for one.</p>
			)}
		</>
	);
}

export function RunSettingsDialog({
	number,
	command: only,
	project,
	trigger,
	onClose,
	onStart,
}: {
	number: number;
	/** Without one, the dev chooses between triage and work. */
	command?: StartCommand;
	project: Project;
	trigger?: RefObject<HTMLButtonElement | null>;
	onClose: () => void;
	onStart: (command: StartCommand, settings: RunSettings) => void;
}) {
	const [command, setCommand] = useState(only ?? "triage");
	const [chosen, setChosen] = useState<RunSettings>({
		...useFarm.getState().runDefaults,
		instructionFiles: [],
		startDirectory: project.defaultWorkingDirectory,
		addedDirectories: [],
	});
	const settings = {
		...chosen,
		browserChecks:
			chosen.browserChecks &&
			project.browserSkill !== null &&
			command === "work",
	};
	const choice = (of: StartCommand) => ({
		className: `pixel-button ${command === of ? "go" : ""}`,
		"aria-pressed": command === of,
		onClick: () => setCommand(of),
	});
	const titles = {
		triage: `Triage #${number}`,
		work: `Start work on #${number}`,
	};
	return (
		<Dialog.Root open onOpenChange={(next) => !next && onClose()}>
			{/* By default it would mount in the detail pane's portal, under the pane. */}
			<Dialog.Portal container={document.body}>
				<Dialog.Backdrop className="dialog-backdrop" forceRender />
				<Dialog.Popup
					className="dialog panel run-settings"
					finalFocus={trigger && triggerOrPane(trigger)}
				>
					<Dialog.Title>
						{only ? titles[only] : `Plant #${number}: triage or work?`}
					</Dialog.Title>
					{!only && (
						<div className="plant-choice">
							<Button {...choice("triage")}>
								<span aria-hidden="true">🌱 </span>Run triage
							</Button>
							<Button {...choice("work")}>
								<span aria-hidden="true">🌿 </span>Start work
							</Button>
						</div>
					)}
					<StartSettings
						settings={settings}
						onChange={(changes) => setChosen({ ...chosen, ...changes })}
						triageOnly={command === "triage"}
						project={project}
					/>
					<div className="form-actions">
						<Button className="pixel-button" onClick={onClose}>
							Cancel
						</Button>
						<SendButton
							className="pixel-button go"
							onClick={() => onStart(command, settings)}
						>
							Start run
						</SendButton>
					</div>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}
