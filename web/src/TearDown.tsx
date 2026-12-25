import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { type RefObject, useEffect, useRef, useState } from "react";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";
import {
	isOver,
	type Project,
	postCommand,
	request,
	type Unsaved,
	useFarm,
} from "./store";

function Lines({ title, lines }: { title: string; lines: string[] }) {
	if (lines.length === 0) return null;
	return (
		<>
			<b>{title}</b>
			<ul>
				{lines.map((line) => (
					<li key={line}>
						<code>{line}</code>
					</li>
				))}
			</ul>
		</>
	);
}

function whatGoes(own: Project["worktreeTeardown"], unsaved?: Unsaved) {
	if (own)
		return `The project's teardown ${own.kind} ${own.name} runs, and decides what goes.`;
	if (unsaved?.commits.length === 0)
		return "The worktree and its local branch are deleted.";
	return "The worktree is deleted. Its local branch stays when it has a commit that is nowhere else.";
}

function Confirm({
	project,
	number,
	trigger,
	onClose,
	onConfirm,
}: {
	project: Project;
	number: number;
	trigger: RefObject<HTMLButtonElement | null>;
	onClose: () => void;
	onConfirm: () => void;
}) {
	const [checked, setChecked] = useState<{ body?: Unsaved; error?: string }>();
	useEffect(() => {
		const url = `/api/projects/${project.id}/work-items/${number}/unsaved`;
		request<Unsaved>(url).then(setChecked);
	}, [project.id, number]);
	const unsaved = checked?.body;
	const nothing =
		unsaved && Object.values(unsaved).every((lines) => lines.length === 0);
	return (
		<Dialog.Root open onOpenChange={(open) => !open && onClose()}>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop above-pane" forceRender />
				<Dialog.Popup className="dialog panel above-pane" finalFocus={trigger}>
					<Dialog.Title>Tear down the worktree of #{number}?</Dialog.Title>
					<Dialog.Description>
						{whatGoes(project.worktreeTeardown, unsaved)}
					</Dialog.Description>
					<div role="status" className="unsaved">
						{!checked && "Checking for unsaved work…"}
						{nothing && "Nothing in it is uncommitted or unpushed."}
						{unsaved && (
							<>
								<Lines
									title="Uncommitted, and lost with the worktree"
									lines={unsaved.uncommitted}
								/>
								<Lines
									title="Committed on no branch or in a submodule, and lost with the worktree"
									lines={unsaved.lost}
								/>
								<Lines title="Not pushed" lines={unsaved.commits} />
							</>
						)}
					</div>
					<FormError
						error={
							checked?.error &&
							`Could not check for unsaved work, so some may be lost. ${checked.error}`
						}
					/>
					<div className="form-actions">
						<Button className="pixel-button" onClick={onClose}>
							Cancel
						</Button>
						<Button
							className="pixel-button bad"
							disabled={!checked}
							focusableWhenDisabled
							onClick={onConfirm}
						>
							Tear down
						</Button>
					</div>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}

/** Nothing for a work item with no worktree of the factory. */
export function TearDown({
	project,
	number,
}: {
	project: Project;
	number: number;
}) {
	const poll = useFarm((s) => s.farm.polls[project.id]);
	const trigger = useRef<HTMLButtonElement>(null);
	const [asking, setAsking] = useState(false);
	const [error, setError] = useState<string>();
	const worktree = poll?.worktrees[number];
	const blocked =
		worktree?.tearingDown || poll?.runs[number]?.some((run) => !isOver(run));
	if (asking && (!worktree || blocked)) setAsking(false);
	if (error && worktree?.tearingDown) setError(undefined);

	if (!worktree) return null;
	return (
		<>
			<span ref={passFocusOn}>
				<Button
					ref={trigger}
					className="pixel-button tiny bad"
					disabled={blocked}
					focusableWhenDisabled
					onClick={() => setAsking(true)}
				>
					{worktree.tearingDown ? "Tearing down…" : "Tear down"}
				</Button>
			</span>
			<FormError error={error} />
			{asking && (
				<Confirm
					project={project}
					number={number}
					trigger={trigger}
					onClose={() => setAsking(false)}
					onConfirm={async () => {
						setAsking(false);
						setError(undefined);
						setError(await postCommand(project.id, number, "teardown"));
					}}
				/>
			)}
		</>
	);
}
