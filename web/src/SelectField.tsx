import { Select } from "@base-ui/react/select";
import { useId } from "react";

export function SelectField<T extends string>(props: {
	label: string;
	options: readonly { value: T; label: string }[];
	value: T;
	onChange: (value: T) => void;
}) {
	const label = useId();
	return (
		<div className="field">
			<span id={label}>{props.label}</span>
			<Select.Root
				items={props.options}
				value={props.value}
				onValueChange={(value) => value && props.onChange(value)}
			>
				<Select.Trigger className="pixel-button" aria-labelledby={label}>
					<Select.Value />
				</Select.Trigger>
				<Select.Portal>
					<Select.Positioner>
						<Select.Popup className="pixel-popup">
							{props.options.map((option) => (
								<Select.Item
									key={option.value}
									value={option.value}
									className="pixel-option"
								>
									<Select.ItemText>{option.label}</Select.ItemText>
								</Select.Item>
							))}
						</Select.Popup>
					</Select.Positioner>
				</Select.Portal>
			</Select.Root>
		</div>
	);
}
