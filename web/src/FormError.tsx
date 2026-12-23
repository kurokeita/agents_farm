export function FormError({ error }: { error: string | undefined }) {
	return error ? (
		<p className="form-error" role="alert">
			{error}
		</p>
	) : null;
}
