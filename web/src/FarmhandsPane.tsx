import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { useState } from "react";
import { FormError } from "./FormError";
import { RunSettingsFields, Tick } from "./RunSettingsFields";
import { request, useFarm } from "./store";
import { TextField } from "./TextField";

export function FarmhandsPane({ onClose }: { onClose: () => void }) {
	const [runDefaults, setRunDefaults] = useState(
		useFarm.getState().runDefaults,
	);
	const [tabTitlePrefix, setTabTitlePrefix] = useState(
		useFarm.getState().tabTitlePrefix,
	);
	const [hideOthers, setHideOthers] = useState(useFarm.getState().hideOthers);
	const [saving, setSaving] = useState(false);
	const [error, setError] = useState<string>();
	async function save() {
		setSaving(true);
		setError(undefined);
		const [defaults, title, hiding] = await Promise.all([
			request("/api/run-defaults", "PUT", runDefaults),
			request<{ tabTitlePrefix: string }>("/api/tab-title-prefix", "PUT", {
				tabTitlePrefix,
			}),
			request("/api/hide-others", "PUT", { hideOthers }),
		]);
		const error = defaults.error ?? title.error ?? hiding.error;
		setSaving(false);
		setError(error);
		if (error) return;
		useFarm.setState({ runDefaults, hideOthers, ...title.body });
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
					<Tick
						label="Hide others' items"
						checked={hideOthers}
						onChange={setHideOthers}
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
