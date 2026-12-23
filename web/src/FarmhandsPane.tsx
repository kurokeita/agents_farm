import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { useState } from "react";
import { FormError } from "./FormError";
import { TextField } from "./ProjectDialog";
import { RunSettingsFields } from "./RunSettingsFields";
import { request, useFarm } from "./store";

export function FarmhandsPane({ onClose }: { onClose: () => void }) {
	const [runDefaults, setRunDefaults] = useState(
		useFarm.getState().runDefaults,
	);
	const [tabTitlePrefix, setTabTitlePrefix] = useState(
		useFarm.getState().tabTitlePrefix,
	);
	const [saving, setSaving] = useState(false);
	const [error, setError] = useState<string>();
	async function save() {
		setSaving(true);
		setError(undefined);
		const [defaults, title] = await Promise.all([
			request("/api/run-defaults", "PUT", runDefaults),
			request<{ tabTitlePrefix: string }>("/api/tab-title-prefix", "PUT", {
				tabTitlePrefix,
			}),
		]);
		const error = defaults.error ?? title.error;
		setSaving(false);
		setError(error);
		if (error) return;
		useFarm.setState({ runDefaults, ...title.body });
		onClose();
	}
	return (
		<Dialog.Root open onOpenChange={(next) => !next && !saving && onClose()}>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop" />
				<Dialog.Popup className="dialog panel run-settings">
					<Dialog.Title>Farmhands</Dialog.Title>
					<Dialog.Description>
						These settings are for the whole factory. Every new run starts from
						the run settings here, in every project.
					</Dialog.Description>
					<RunSettingsFields
						settings={runDefaults}
						onChange={(changes) =>
							setRunDefaults({ ...runDefaults, ...changes })
						}
					/>
					<TextField
						label="Tab title prefix"
						value={tabTitlePrefix}
						onChange={setTabTitlePrefix}
						optional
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
