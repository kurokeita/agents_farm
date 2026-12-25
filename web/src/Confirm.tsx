import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import type { ReactNode, RefObject } from "react";

type Props = {
	title: string;
	description: string;
	action: string;
	trigger: RefObject<HTMLButtonElement | null>;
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
				<Dialog.Popup className="dialog panel above-pane" finalFocus={trigger}>
					<Dialog.Title>{title}</Dialog.Title>
					<Dialog.Description>{description}</Dialog.Description>
					{children}
					<div className="form-actions">
						<Button type="button" className="pixel-button" onClick={onClose}>
							Cancel
						</Button>
						<Button
							type="button"
							className="pixel-button bad"
							disabled={!checked}
							focusableWhenDisabled
							onClick={onConfirm}
						>
							{action}
						</Button>
					</div>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}
