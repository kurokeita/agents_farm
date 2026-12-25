import { Select } from "@base-ui/react/select";
import { useId, useState } from "react";
import { SendButton } from "./CommandButton";
import { FormError } from "./FormError";
import { passFocusOn } from "./focus";
import { SelectField } from "./SelectField";
import {
	type Filter,
	type FilteredPanel,
	request,
	type UnsavedFilter,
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

/** Both by `project/panel`, so a switch to another project neither drops nor reorders a save. */
const pauses = new Map<string, ReturnType<typeof setTimeout>>();
const lastSaves = new Map<string, Promise<void>>();

export function useFilter(
	project: number | undefined,
	panel: FilteredPanel,
	items: WorkItem[],
) {
	const key = `${project}/${panel}`;
	const saved = useFarm((s) => s.filters[`${project}`]?.[panel]);
	const unsaved = useFarm((s) => s.unsavedFilters[key]);
	const filter = unsaved?.filter ?? saved ?? NO_FILTER;

	const setUnsaved = (unsaved: UnsavedFilter | undefined) =>
		useFarm.setState(({ unsavedFilters }) => ({
			unsavedFilters: { ...unsavedFilters, [key]: unsaved },
		}));

	async function save(filter: Filter) {
		const url = `/api/projects/${project}/filters/${panel}`;
		const { error } = await request(url, "PUT", filter);
		if (!error) {
			useFarm.setState(({ filters }) => ({
				filters: {
					...filters,
					[`${project}`]: { ...filters[`${project}`], [panel]: filter },
				},
			}));
		}
		// A later change has a save of its own.
		if (useFarm.getState().unsavedFilters[key]?.filter !== filter) return;
		setUnsaved(
			error
				? { filter, error: `Saving the filter failed. ${error}` }
				: undefined,
		);
	}

	function change(changes: Partial<Filter>, wait = 0) {
		const next = { ...filter, ...changes };
		setUnsaved({ filter: next });
		clearTimeout(pauses.get(key));
		pauses.set(
			key,
			setTimeout(() => {
				// One at a time, so the factory never stores an older change last.
				const last = lastSaves.get(key) ?? Promise.resolve();
				lastSaves.set(
					key,
					last.then(() => save(next)),
				);
			}, wait),
		);
	}

	const shown = items.filter((item) => passes(item, filter));
	return { items, shown, filter, change, error: unsaved?.error };
}

function TagSelect(props: {
	offered: string[];
	chosen: string[];
	onChange: (tags: string[]) => void;
}) {
	const id = useId();
	const { offered, chosen } = props;
	/** Once unticked, a tag that no work item carries keeps its option, which has the focus. */
	const [kept, setKept] = useState<string[]>([]);
	const tags = [...new Set([...offered, ...chosen, ...kept])].sort((a, b) =>
		a.localeCompare(b),
	);
	return (
		<div className="field">
			<span id={id}>Tags</span>
			<Select.Root
				multiple
				value={chosen}
				onValueChange={props.onChange}
				onOpenChange={(open) => open && setKept([...kept, ...chosen])}
			>
				<Select.Trigger
					className="pixel-button"
					aria-labelledby={id}
					disabled={tags.length === 0}
				>
					<Select.Value className="chosen-tags">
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
					<SendButton
						className="pixel-button tiny"
						onClick={() => change(NO_FILTER)}
					>
						Clear filters
					</SendButton>
				</div>
			)}
			<FormError error={error} />
		</>
	);
}
