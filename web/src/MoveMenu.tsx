import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { Menu } from "@base-ui/react/menu";
import { useRef, useState } from "react";
import { SendButton } from "./CommandButton";
import { passFocusOn, triggerOrPane } from "./focus";
import { type MoveAction, useFarm, type WorkItem } from "./store";

const LABELS: Record<MoveAction, string> = {
	"ready-for-agent": "Ready-for-agent",
	"ready-for-human": "Ready-for-human",
	new: "New",
	publish: "Publish",
	unpublish: "Un-publish",
	"send-back": "Send back to the bag",
};

/** The host checks the same again against fresh tracker facts. */
function movesOf(item: WorkItem): MoveAction[] {
	if (item.owner === "other" || item.agentActive || item.pending) return [];
	switch (item.state) {
		case "new":
			return ["ready-for-agent", "ready-for-human"];
		case "needs-info":
			return item.inProgress
				? ["ready-for-agent", "ready-for-human", "send-back"]
				: ["ready-for-agent", "ready-for-human"];
		case "ready-for-agent":
			return ["ready-for-human", "new"];
		case "ready-for-human":
			return ["ready-for-agent", "new"];
		case "working":
			return ["send-back"];
		case "drafted":
			return ["publish"];
		case "ready-for-merge":
			return ["unpublish"];
		default:
			return [];
	}
}

/** Undefined for a move that needs no confirm. */
function confirmOf(
	action: MoveAction,
	{ number, assignees }: WorkItem,
	onAzure: boolean,
) {
	switch (action) {
		case "publish":
			return {
				title: `Publish #${number}?`,
				text: "Every draft pull request of this work item is published, except those that belong to another project of this factory. Reviewers are notified, and that cannot be taken back.",
			};
		case "unpublish":
			return {
				title: `Un-publish #${number}?`,
				text: "Every open pull request of this work item goes back to a draft, except those that belong to another project of this factory.",
			};
		case "send-back":
			if (onAzure) {
				return {
					title: `Send #${number} back to the bag?`,
					text: "The work item goes back to its first state on Azure DevOps. Its assignee stays.",
				};
			}
			return {
				title: `Send #${number} back to the bag?`,
				text:
					assignees.length > 1
						? "You are unassigned, but its other assignees keep it. It stays with them and is no longer yours to act on."
						: "You are unassigned, and the work item is free to be taken again.",
			};
	}
}

export function MoveMenu({
	onAzure,
	item,
	onMove,
}: {
	onAzure: boolean;
	item: WorkItem;
	onMove: (action: MoveAction) => void;
}) {
	const trackerWrites = useFarm((s) => s.trackerWrites);
	const trigger = useRef<HTMLButtonElement>(null);
	const [asking, setAsking] = useState<MoveAction>();
	const moves = movesOf(item);
	if (asking && !moves.includes(asking)) setAsking(undefined);
	const confirm = asking && confirmOf(asking, item, onAzure);

	if (moves.length === 0) return null;
	return (
		<span ref={passFocusOn}>
			<Menu.Root>
				<Menu.Trigger
					ref={trigger}
					className="pixel-button tiny"
					aria-label={`Move to… #${item.number}`}
					// The second press of a double click would close it again.
					onMouseDown={(event) => {
						if (event.detail > 1) event.preventBaseUIHandler();
					}}
				>
					Move to…
				</Menu.Trigger>
				<Menu.Portal>
					<Menu.Positioner className="above-pane" align="start" sideOffset={4}>
						<Menu.Popup className="pixel-popup">
							{!trackerWrites && (
								<p className="menu-note">Tracker writes are off.</p>
							)}
							{moves.map((action) => (
								<span key={action} ref={passFocusOn}>
									<Menu.Item
										className="pixel-option"
										disabled={!trackerWrites}
										onClick={() =>
											confirmOf(action, item, onAzure)
												? setAsking(action)
												: onMove(action)
										}
									>
										{LABELS[action]}
									</Menu.Item>
								</span>
							))}
						</Menu.Popup>
					</Menu.Positioner>
				</Menu.Portal>
			</Menu.Root>
			{asking && confirm && (
				<Dialog.Root
					open
					onOpenChange={(open) => !open && setAsking(undefined)}
				>
					<Dialog.Portal>
						<Dialog.Backdrop
							className="dialog-backdrop above-pane"
							forceRender
						/>
						<Dialog.Popup
							className="dialog above-pane"
							finalFocus={triggerOrPane(trigger)}
						>
							<Dialog.Title>{confirm.title}</Dialog.Title>
							<Dialog.Description>{confirm.text}</Dialog.Description>
							<div className="form-actions">
								<Button
									className="pixel-button"
									onClick={() => setAsking(undefined)}
								>
									Cancel
								</Button>
								<SendButton
									className="pixel-button go"
									onClick={() => {
										setAsking(undefined);
										onMove(asking);
									}}
								>
									{LABELS[asking]}
								</SendButton>
							</div>
						</Dialog.Popup>
					</Dialog.Portal>
				</Dialog.Root>
			)}
		</span>
	);
}
