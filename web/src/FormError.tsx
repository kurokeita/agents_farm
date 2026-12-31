import { showFocus } from "./focus";

export function FormError({
	error,
	sticks,
}: {
	error: string | undefined;
	sticks?: boolean;
}) {
	return error ? (
		<p
			ref={sticks ? showFocus : undefined}
			className={sticks ? "form-error sticks" : "form-error"}
			role="alert"
		>
			{error}
		</p>
	) : null;
}
