import { Checkbox } from "@base-ui/react/checkbox";
import { Field } from "@base-ui/react/field";
import { SelectField } from "./SelectField";
import type { Group, RunDefaults } from "./store";

const options = <T extends string>(...values: T[]) =>
	values.map((value) => ({ value, label: value }));

const REVIEWERS = options("0", "1", "2", "3", "4", "5");
const MODELS = options("fable", "opus", "sonnet", "haiku");
const EFFORTS = options("unset", "low", "medium", "high", "xhigh", "max");

export function Tick(props: {
	label: string;
	checked: boolean;
	onChange: (checked: boolean) => void;
	hint?: string;
	disabledBecause?: string;
}) {
	const { disabledBecause } = props;
	const description = disabledBecause ?? props.hint;
	return (
		<Field.Root disabled={disabledBecause !== undefined}>
			<Field.Label className="tick">
				<Checkbox.Root
					className="tick-box"
					checked={props.checked}
					onCheckedChange={props.onChange}
				>
					<Checkbox.Indicator aria-hidden="true">✔</Checkbox.Indicator>
				</Checkbox.Root>
				{props.label}
			</Field.Label>
			{description && (
				<Field.Description render={<small />}>{description}</Field.Description>
			)}
		</Field.Root>
	);
}

function GroupRow(props: {
	name: string;
	group: Group;
	onChange: (group: Group) => void;
}) {
	const { name, group, onChange } = props;
	return (
		<div className="path-row">
			<SelectField
				label={`${name} model`}
				options={MODELS}
				value={group.model}
				onChange={(model) => onChange({ ...group, model })}
			/>
			<SelectField
				label={`${name} effort`}
				options={EFFORTS}
				value={group.effort ?? "unset"}
				onChange={(effort) =>
					onChange({ ...group, effort: effort === "unset" ? null : effort })
				}
			/>
		</div>
	);
}

export function RunSettingsFields(props: {
	settings: RunDefaults;
	onChange: (changes: Partial<RunDefaults>) => void;
	triageOnly?: boolean;
	reviewOnly?: boolean;
	prove?: boolean;
	onProve?: (prove: boolean) => void;
	noBrowserChecksBecause?: string;
}) {
	const { settings, onChange, reviewOnly, prove, onProve } = props;
	const noBrowser =
		props.noBrowserChecksBecause ??
		(reviewOnly && !prove ? "Only Prove uses the browser." : undefined);
	const triageOnly = props.triageOnly || reviewOnly;
	return (
		<>
			{(!triageOnly || reviewOnly) && (
				<SelectField
					label="Reviewers"
					options={reviewOnly ? REVIEWERS.slice(1) : REVIEWERS}
					value={`${settings.reviewerCount}`}
					onChange={(count) => onChange({ reviewerCount: Number(count) })}
				/>
			)}
			{reviewOnly && onProve && (
				<Tick
					label="Prove"
					checked={prove ?? false}
					onChange={onProve}
					hint="Runs the worktree setup, then runs the change and tries to break it."
				/>
			)}
			{(!triageOnly || reviewOnly) && (
				<Tick
					label="Browser checks"
					checked={settings.browserChecks && !noBrowser}
					onChange={(browserChecks) => onChange({ browserChecks })}
					disabledBecause={noBrowser}
				/>
			)}
			<GroupRow
				name="Judging"
				group={settings.judging}
				onChange={(judging) => onChange({ judging })}
			/>
			{!triageOnly && (
				<GroupRow
					name="Doing"
					group={settings.doing}
					onChange={(doing) => onChange({ doing })}
				/>
			)}
		</>
	);
}
