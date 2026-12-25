import { Button } from "@base-ui/react/button";
import { useRef, useState } from "react";
import { TranscriptsConfirm } from "./Confirm";
import { FormError } from "./FormError";
import { isOver, postCommand, type Run } from "./store";
import { loadTranscript } from "./transcript";

export function DeleteTranscripts({
	project,
	number,
	runs,
}: {
	project: number;
	number: number;
	runs: Run[];
}) {
	const trigger = useRef<HTMLButtonElement>(null);
	const [asking, setAsking] = useState(false);
	const [error, setError] = useState<string>();
	const blocked = !runs.every(isOver);
	if (asking && blocked) setAsking(false);
	return (
		<div className="delete-transcripts">
			<Button
				ref={trigger}
				className="pixel-button tiny bad"
				disabled={blocked}
				focusableWhenDisabled
				onClick={() => setAsking(true)}
			>
				Delete transcripts
			</Button>
			<FormError error={error} />
			{asking && (
				<TranscriptsConfirm
					title={`Delete the transcripts of #${number}?`}
					description="The stream logs and clips of all its runs are deleted. The runs stay listed with their stages and results."
					action="Delete"
					url={`/api/projects/${project}/work-items/${number}/transcripts`}
					trigger={trigger}
					onClose={() => setAsking(false)}
					onConfirm={async () => {
						setAsking(false);
						setError(undefined);
						setError(await postCommand(project, number, "delete-transcripts"));
						// Also after an error: some of the logs may be gone.
						loadTranscript();
					}}
				/>
			)}
		</div>
	);
}
