import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { type ReactNode, type RefObject, useEffect, useState } from "react";
import { SendButton } from "./CommandButton";
import { FormError } from "./FormError";
import { triggerOrPane } from "./focus";
import { request, type TranscriptSize } from "./store";

type Props = {
	title: string;
	description: string;
	action: string;
	/** Without one, the focus returns to where it was. */
	trigger?: RefObject<HTMLButtonElement | null>;
	onClose: () => void;
	onConfirm: () => void;
};

/** Over whatever opened it, the detail pane and another dialog included. */
export function Confirm({
	title,
	description,
	action,
	checked,
	trigger,
	onClose,
	onConfirm,
	children,
}: Props & {
	/** While false the dev cannot know yet what goes, so there is only Cancel. */
	checked: boolean;
	children: ReactNode;
}) {
	return (
		<Dialog.Root open onOpenChange={(open) => !open && onClose()}>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop above-pane" forceRender />
				<Dialog.Popup
					className="dialog panel above-pane"
					finalFocus={trigger && triggerOrPane(trigger)}
				>
					<Dialog.Title>{title}</Dialog.Title>
					<Dialog.Description>{description}</Dialog.Description>
					{children}
					<div className="form-actions">
						<Button type="button" className="pixel-button" onClick={onClose}>
							Cancel
						</Button>
						<SendButton
							type="button"
							className="pixel-button bad"
							disabled={!checked}
							focusableWhenDisabled
							onClick={onConfirm}
						>
							{action}
						</SendButton>
					</div>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}

function sizeText({ runs, bytes }: TranscriptSize) {
	const megabytes = bytes / 1e6;
	const size =
		bytes > 0 && megabytes < 0.1 ? "less than 0.1" : megabytes.toFixed(1);
	return `${runs} ${runs === 1 ? "run" : "runs"}, ${size} MB of transcripts`;
}

export function TranscriptsConfirm({
	url,
	...confirm
}: Props & { url: string }) {
	const [checked, setChecked] = useState<{
		body?: TranscriptSize;
		error?: string;
	}>();
	useEffect(() => {
		request<TranscriptSize>(url).then(setChecked);
	}, [url]);
	return (
		<Confirm {...confirm} checked={checked !== undefined}>
			<div role="status">
				{!checked && "Checking the size of the transcripts…"}
				{checked?.body && sizeText(checked.body)}
			</div>
			<FormError
				error={
					checked?.error &&
					`Could not check the size of the transcripts. ${checked.error}`
				}
			/>
		</Confirm>
	);
}
