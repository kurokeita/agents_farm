import { Button } from "@base-ui/react/button";
import { useState } from "react";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";

/** For every button that sends a command: another one may move under the pointer in a double click. */
export function SendButton({ onClick, ...props }: Button.Props) {
	return (
		<Button
			{...props}
			onClick={(event) => {
				if (event.detail > 1) event.preventDefault();
				else onClick?.(event);
			}}
		/>
	);
}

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
				<SendButton
					className="pixel-button tiny"
					disabled={busy}
					focusableWhenDisabled
					onClick={press}
				>
					{label}
				</SendButton>
			</span>
			<FormError error={error} />
		</>
	);
}
