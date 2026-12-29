import { Field } from "@base-ui/react/field";
import { type FormEvent, useId, useState } from "react";
import { SendButton } from "./CommandButton";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";
import { type Run, saveFeedbackDraft, sendFeedback, useFarm } from "./store";

const UNREAD: Record<Exclude<Run["state"], "waiting">, string> = {
	running: "Not read yet: the agent reads it after its current step",
	paused: "Not read yet: it goes into the next prompt",
	stopped: "No agent read this",
	finished: "No agent read this",
};

export function FeedbackBox({ run }: { run: Run }) {
	const draft = useFarm((s) => s.feedbackDrafts[run.id]) ?? "";
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState<string>();
	const unreadLabel = useId();
	const blocked = busy || !draft.trim();
	/** These read no feedback, so it waits as on a paused run. After a teardown nothing reads it. */
	const readsNone = ["setup", "review", "judge"].includes(run.stage);
	const state =
		run.stage === "teardown"
			? "finished"
			: run.state === "waiting" || (run.state === "running" && readsNone)
				? "paused"
				: run.state;

	async function send(now: boolean) {
		if (blocked) return;
		setBusy(true);
		const failure = await sendFeedback(run.id, draft, now);
		setError(failure);
		setBusy(false);
		if (!failure && useFarm.getState().feedbackDrafts[run.id] === draft)
			saveFeedbackDraft(run.id, "");
	}

	function submit(event: FormEvent) {
		event.preventDefault();
		send(false);
	}

	return (
		<div className="feedback">
			{run.feedback.length > 0 && (
				<>
					<small id={unreadLabel}>{UNREAD[state]}</small>
					<ul aria-labelledby={unreadLabel}>
						{run.feedback.map((text, index) => (
							// biome-ignore lint/suspicious/noArrayIndexKey: two messages can hold the same text
							<li key={index}>{text}</li>
						))}
					</ul>
				</>
			)}
			{state === "running" || state === "paused" ? (
				<form ref={passFocusOn} onSubmit={submit}>
					<Field.Root className="field">
						<Field.Label>Feedback</Field.Label>
						<Field.Control
							className="pixel-input"
							value={draft}
							onValueChange={(text) => saveFeedbackDraft(run.id, text)}
						/>
					</Field.Root>
					<div className="pane-actions">
						<SendButton
							type="submit"
							className="pixel-button tiny"
							disabled={blocked}
							focusableWhenDisabled
						>
							Send
						</SendButton>
						{state === "running" && (
							<span ref={passFocusOn}>
								<SendButton
									className="pixel-button tiny"
									disabled={blocked}
									focusableWhenDisabled
									onClick={() => send(true)}
								>
									Interrupt now
								</SendButton>
							</span>
						)}
					</div>
				</form>
			) : (
				<small>This run has ended and takes no feedback.</small>
			)}
			<FormError error={error} />
		</div>
	);
}
