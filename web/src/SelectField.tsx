import { Select } from "@base-ui/react/select";
import { useId } from "react";

type Choice<T> = {
	options: readonly { value: T; label: string }[];
	value: T;
	onChange: (value: T) => void;
};

export function PixelSelect<T extends string>({
	options,
	value,
	onChange,
	...label
}: Choice<T> & { "aria-label"?: string; "aria-labelledby"?: string }) {
	return (
		<Select.Root
			items={options}
			value={value}
			onValueChange={(value) => value && onChange(value)}
		>
			<Select.Trigger className="pixel-button" {...label}>
				<Select.Value />
			</Select.Trigger>
			<Select.Portal>
				<Select.Positioner>
					<Select.Popup className="pixel-popup">
						{options.map((option) => (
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
	);
}

export function SelectField<T extends string>({
	label,
	...choice
}: Choice<T> & { label: string }) {
	const id = useId();
	return (
		<div className="field">
			<span id={id}>{label}</span>
			<PixelSelect aria-labelledby={id} {...choice} />
		</div>
	);
}
