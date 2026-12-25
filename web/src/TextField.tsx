import { Field } from "@base-ui/react/field";

export function TextField(props: {
	label: string;
	value: string;
	onChange: (value: string) => void;
	optional?: boolean;
	disabled?: boolean;
	hint?: string;
}) {
	return (
		<Field.Root className="field">
			<Field.Label>{props.label}</Field.Label>
			<Field.Control
				className="pixel-input"
				required={!props.optional}
				disabled={props.disabled}
				value={props.value}
				onChange={(e) => props.onChange(e.target.value)}
			/>
			{props.hint && (
				<Field.Description render={<small />}>{props.hint}</Field.Description>
			)}
		</Field.Root>
	);
}
