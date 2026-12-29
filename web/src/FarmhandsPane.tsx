import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { Field } from "@base-ui/react/field";
import { useState } from "react";
import { SendButton } from "./CommandButton";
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
	const [limit, setLimit] = useState(
		`${useFarm.getState().farm.farmhands.limit}`,
	);
	const max = useFarm((s) => s.maxFarmhands);
	const [saving, setSaving] = useState(false);
	const [error, setError] = useState<string>();
	async function save() {
		setSaving(true);
		setError(undefined);
		const [defaults, title, hiding, limiting] = await Promise.all([
			request("/api/run-defaults", "PUT", runDefaults),
			request<{ tabTitlePrefix: string }>("/api/tab-title-prefix", "PUT", {
				tabTitlePrefix,
			}),
			request("/api/hide-others", "PUT", { hideOthers }),
			request("/api/farmhand-limit", "PUT", { farmhandLimit: Number(limit) }),
		]);
		const error =
			defaults.error ?? title.error ?? hiding.error ?? limiting.error;
		setSaving(false);
		setError(error);
		if (error) return;
		useFarm.setState({ runDefaults, hideOthers, ...title.body });
		onClose();
	}
	return (
		<Dialog.Root
			open
			onOpenChange={(next) => !next && !saving && onClose()}
			modal={document.documentElement.dataset.variant !== "tabs"}
		>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop" />
				<Dialog.Popup className="dialog panel run-settings farmhands">
					<Dialog.Title>Farmhands</Dialog.Title>
					<Dialog.Description>
						These settings are for the whole factory. Every new run starts from
						the run settings here, in every project.
					</Dialog.Description>
					<Field.Root className="field">
						<Field.Label>Farmhand limit</Field.Label>
						<Field.Control
							className="pixel-input"
							type="number"
							min={1}
							max={max}
							value={limit}
							onValueChange={setLimit}
						/>
						<Field.Description render={<small />}>
							From 1 to {max}. A lower limit interrupts nobody.
						</Field.Description>
					</Field.Root>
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
						<SendButton
							className="pixel-button go"
							disabled={saving}
							focusableWhenDisabled
							onClick={save}
						>
							Save
						</SendButton>
					</div>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}
