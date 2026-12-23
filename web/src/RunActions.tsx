import { Button } from "@base-ui/react/button";
import { Field } from "@base-ui/react/field";
import { useState } from "react";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";
import { commandRun, type RunCommand, useFarm } from "./store";

const LABELS: Record<RunCommand, string> = {
	pause: "Pause",
	retry: "Retry stage",
	stop: "Stop",
};

export function RunActions({
	run,
	actions,
	note,
	onNote,
}: {
	run: number;
	actions: RunCommand[];
	note?: string;
	/** With this, Resume and Retry stage take a note. */
	onNote?: (note: string) => void;
}) {
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState<string>();
	// Only the dev's own Pause leaves no Notice, and the host then resumes the session.
	const failed = useFarm((s) =>
		s.inbox.some((e) => e.kind === "notice" && e.run === run),
	);
	const labels = failed ? LABELS : { ...LABELS, retry: "Resume" };

	async function send(command: RunCommand) {
		setBusy(true);
		setError(undefined);
		const sent = command === "retry" && note?.trim() ? { note } : {};
		const failure = await commandRun(run, command, sent);
		setError(failure);
		setBusy(false);
		if (command === "retry" && !failure) onNote?.("");
	}

	if (actions.length === 0) return null;
	return (
		<>
			<div key={actions.join()} ref={passFocusOn} className="pane-actions">
				{actions.map((command) => (
					<Button
						key={command}
						className={`pixel-button tiny ${command === "stop" ? "bad" : ""}`}
						disabled={busy}
						focusableWhenDisabled
						onClick={() => send(command)}
					>
						{labels[command]}
					</Button>
				))}
			</div>
			{onNote && actions.includes("retry") && (
				<Field.Root ref={passFocusOn} className="field">
					<Field.Label>Note for the agent (optional)</Field.Label>
					<Field.Control
						className="pixel-input"
						value={note}
						onValueChange={onNote}
					/>
				</Field.Root>
			)}
			<FormError error={error} />
		</>
	);
}
