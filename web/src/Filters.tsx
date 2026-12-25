import { Button } from "@base-ui/react/button";
import { Select } from "@base-ui/react/select";
import { useId, useRef, useState } from "react";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";
import { SelectField } from "./SelectField";
import {
	type Filter,
	type FilteredPanel,
	request,
	useFarm,
	type WorkItem,
} from "./store";
import { TextField } from "./TextField";

const NO_FILTER: Filter = { tags: [], match: "or", id: "" };
const TYPING_PAUSE_MS = 400;
const TRIAGE_TAGS = [
	"needs-triage",
	"needs-info",
	"ready-for-agent",
	"ready-for-human",
];
const MATCHES = [
	{ value: "or", label: "or (any of them)" },
	{ value: "and", label: "and (all of them)" },
] as const;

function passes({ labels, number }: WorkItem, { tags, match, id }: Filter) {
	const has = (tag: string) => labels.includes(tag);
	const byTag =
		tags.length === 0 || (match === "and" ? tags.every(has) : tags.some(has));
	return byTag && `${number}`.includes(id);
}

export function useFilter(
	project: number | undefined,
	panel: FilteredPanel,
	items: WorkItem[],
) {
	const saved = useFarm((s) => s.filters[`${project}`]?.[panel]);
	/** Shown until it is saved, so a snapshot in between does not undo it. */
	const [unsaved, setUnsaved] = useState<Filter>();
	const [error, setError] = useState<string>();
	const pause = useRef<ReturnType<typeof setTimeout>>(undefined);
	const lastSave = useRef(Promise.resolve());
	const filter = unsaved ?? saved ?? NO_FILTER;

	async function save(filter: Filter) {
		const url = `/api/projects/${project}/filters/${panel}`;
		const { error } = await request(url, "PUT", filter);
		setError(error && `Saving the filter failed. ${error}`);
		if (error) return;
		useFarm.setState(({ filters }) => ({
			filters: {
				...filters,
				[`${project}`]: { ...filters[`${project}`], [panel]: filter },
			},
		}));
		setUnsaved((latest) => (latest === filter ? undefined : latest));
	}

	function change(changes: Partial<Filter>, wait = 0) {
		const next = { ...filter, ...changes };
		setUnsaved(next);
		clearTimeout(pause.current);
		// It outlives the panel, so a quick switch to another project still saves the change.
		pause.current = setTimeout(() => {
			// One at a time, so the factory never stores an older change last.
			lastSave.current = lastSave.current.then(() => save(next));
		}, wait);
	}

	const shown = items.filter((item) => passes(item, filter));
	return { items, shown, filter, change, error };
}

function TagSelect(props: {
	offered: string[];
	chosen: string[];
	onChange: (tags: string[]) => void;
}) {
	const id = useId();
	const { offered, chosen } = props;
	const tags = [...new Set([...offered, ...chosen])].sort((a, b) =>
		a.localeCompare(b),
	);
	return (
		<div className="field">
			<span id={id}>Tags</span>
			<Select.Root multiple value={chosen} onValueChange={props.onChange}>
				<Select.Trigger
					className="pixel-button"
					aria-labelledby={id}
					disabled={tags.length === 0}
				>
					<Select.Value>
						{(tags: string[]) => tags.join(", ") || "No tags chosen"}
					</Select.Value>
				</Select.Trigger>
				<Select.Portal>
					<Select.Positioner alignItemWithTrigger={false}>
						<Select.Popup className="pixel-popup tag-options">
							{tags.map((tag) => (
								<Select.Item key={tag} value={tag} className="pixel-option">
									<Select.ItemIndicator aria-hidden="true">
										✔{" "}
									</Select.ItemIndicator>
									<Select.ItemText render={<span />}>{tag}</Select.ItemText>
								</Select.Item>
							))}
						</Select.Popup>
					</Select.Positioner>
				</Select.Portal>
			</Select.Root>
		</div>
	);
}

export function FilterBar(props: ReturnType<typeof useFilter>) {
	const { items, shown, filter, change, error } = props;
	const offered = items
		.flatMap((item) => item.labels)
		.filter((label) => !TRIAGE_TAGS.includes(label));
	return (
		<>
			<div className="filters">
				<TagSelect
					offered={offered}
					chosen={filter.tags}
					onChange={(tags) => change({ tags })}
				/>
				<SelectField
					label="Match"
					options={MATCHES}
					value={filter.match}
					onChange={(match) => change({ match })}
				/>
				<TextField
					label="Work item id"
					value={filter.id}
					onChange={(id) =>
						change({ id: id.replace(/\D/g, "") }, TYPING_PAUSE_MS)
					}
					optional
				/>
			</div>
			{(filter.tags.length > 0 || filter.id !== "") && (
				<div ref={passFocusOn} className="filtered">
					Filtered: {shown.length} of {items.length} shown
					<Button
						className="pixel-button tiny"
						onClick={() => change(NO_FILTER)}
					>
						Clear filters
					</Button>
				</div>
			)}
			<FormError error={error} />
		</>
	);
}
