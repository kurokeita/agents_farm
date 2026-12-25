import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { useState } from "react";
import { SendButton } from "./CommandButton";
import { freeFarmhands } from "./farmhands";
import { RunSettingsFields, Tick } from "./RunSettingsFields";
import { type RunSettings, type StartCommand, useFarm } from "./store";

export function StartSettings({
	settings,
	onChange,
	triageOnly,
	instructionFiles,
	hasBrowserSkill,
}: {
	settings: RunSettings;
	onChange: (changes: Partial<RunSettings>) => void;
	triageOnly?: boolean;
	instructionFiles: string[];
	hasBrowserSkill: boolean;
}) {
	const allBusy = useFarm((s) => freeFarmhands(s.farm.farmhands).length === 0);
	const ticked = settings.instructionFiles;
	return (
		<>
			<RunSettingsFields
				settings={settings}
				onChange={onChange}
				triageOnly={triageOnly}
				noBrowserChecksBecause={
					hasBrowserSkill ? undefined : "This project has no browser skill."
				}
			/>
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
	instructionFiles,
	hasBrowserSkill,
	onClose,
	onStart,
}: {
	number: number;
	/** Without one, the dev chooses between triage and work. */
	command?: StartCommand;
	instructionFiles: string[];
	hasBrowserSkill: boolean;
	onClose: () => void;
	onStart: (command: StartCommand, settings: RunSettings) => void;
}) {
	const [command, setCommand] = useState(only ?? "triage");
	const [chosen, setChosen] = useState<RunSettings>({
		...useFarm.getState().runDefaults,
		instructionFiles: [],
	});
	const settings = {
		...chosen,
		browserChecks:
			chosen.browserChecks && hasBrowserSkill && command === "work",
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
				<Dialog.Popup className="dialog panel run-settings">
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
						instructionFiles={instructionFiles}
						hasBrowserSkill={hasBrowserSkill}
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
