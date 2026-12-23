import { Button } from "@base-ui/react/button";
import { useState } from "react";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";

export function CommandButton({
	label,
	send,
	offered = true,
}: {
	label: string;
	send: () => Promise<string | undefined>;
	/** While false only the error of the last send shows, since a send can take its own offer away. */
	offered?: boolean;
}) {
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState<string>();
	async function press() {
		setBusy(true);
		setError(undefined);
		setError(await send());
		setBusy(false);
	}
	return (
		<>
			{offered && (
				<span ref={passFocusOn}>
					<Button
						className="pixel-button tiny"
						disabled={busy}
						focusableWhenDisabled
						onClick={press}
					>
						{label}
					</Button>
				</span>
			)}
			<FormError error={error} />
		</>
	);
}
