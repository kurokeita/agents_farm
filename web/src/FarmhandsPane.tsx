import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { useState } from "react";
import { FormError } from "./FormError";
import { RunSettingsFields } from "./RunSettingsFields";
import { request, useFarm } from "./store";

export function FarmhandsPane({ onClose }: { onClose: () => void }) {
	const [runDefaults, setRunDefaults] = useState(
		useFarm.getState().runDefaults,
	);
	const [saving, setSaving] = useState(false);
	const [error, setError] = useState<string>();
	async function save() {
		setSaving(true);
		setError(undefined);
		const { error } = await request("/api/run-defaults", "PUT", runDefaults);
		setSaving(false);
		setError(error);
		if (error) return;
		useFarm.setState({ runDefaults });
		onClose();
	}
	return (
		<Dialog.Root open onOpenChange={(next) => !next && !saving && onClose()}>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop" />
				<Dialog.Popup className="dialog panel run-settings">
					<Dialog.Title>Farmhands</Dialog.Title>
					<Dialog.Description>
						Every new run starts from these settings, in every project.
					</Dialog.Description>
					<RunSettingsFields
						settings={runDefaults}
						onChange={(changes) =>
							setRunDefaults({ ...runDefaults, ...changes })
						}
					/>
					<FormError error={error} />
					<div className="form-actions">
						<Button
							className="pixel-button"
							disabled={saving}
							onClick={onClose}
						>
							Close
						</Button>
						<Button
							className="pixel-button go"
							disabled={saving}
							focusableWhenDisabled
							onClick={save}
						>
							Save
						</Button>
					</div>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}
