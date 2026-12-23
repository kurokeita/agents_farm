import { Button } from "@base-ui/react/button";
import { useState } from "react";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";

export function CommandButton({
	label,
	send,
}: {
	label: string;
	send: () => Promise<string | undefined>;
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
			<FormError error={error} />
		</>
	);
}
