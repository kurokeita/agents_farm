// PROTOTYPE, never merge. Three variants of the settings pane in tabs, on the real page.
// The header's gear and the Farmhands button open it. Nothing is saved: every field is a stub.
// Each variant gives its own answer to "which pane is this": one pane for the factory and the
// project (rail, fold), or two panes (twin). Under 750 px the project's settings are gone.
import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import {
	type ReactNode,
	useEffect,
	useState,
	useSyncExternalStore,
} from "react";
import { create } from "zustand";
import { activeProject, useFarm } from "../store";
import "./settings.css";

const VARIANTS = {
	rail: "One pane, side rail",
	twin: "Two panes, top tabs",
	fold: "One pane, folding sections",
} as const;
type Variant = keyof typeof VARIANTS;
type Scope = "factory" | "project";

export const useSettings = create(() => ({
	open: null as Scope | null,
	variant: "rail" as Variant,
	remote: false,
}));

function step(by: number) {
	const keys = Object.keys(VARIANTS) as Variant[];
	const at = keys.indexOf(useSettings.getState().variant);
	useSettings.setState({ variant: keys[(at + by + keys.length) % keys.length] });
}

const narrowQuery = matchMedia("(width < 750px)");
const useNarrow = () =>
	useSyncExternalStore(
		(changed) => {
			narrowQuery.addEventListener("change", changed);
			return () => narrowQuery.removeEventListener("change", changed);
		},
		() => narrowQuery.matches,
	);

// ── the fields, stubs all ──

function F(props: {
	label: string;
	value?: string;
	hint?: string;
	rows?: number;
	deskOnly?: boolean;
}) {
	const remote = useSettings((s) => s.remote);
	if (props.deskOnly && remote) return null;
	return (
		<label className="field">
			<span>
				{props.label}
				{props.deskOnly && <i className="proto-desk"> desk only</i>}
			</span>
			{props.rows ? (
				<textarea
					className="pixel-input"
					rows={props.rows}
					defaultValue={props.value}
				/>
			) : (
				<input className="pixel-input" defaultValue={props.value} />
			)}
			{props.hint && <small>{props.hint}</small>}
		</label>
	);
}

function T({ label, on }: { label: string; on?: boolean }) {
	return (
		<label className="tick">
			<input type="checkbox" className="tick-box" defaultChecked={on} />
			{label}
		</label>
	);
}

function Rows(props: {
	label: string;
	rows: string[];
	action?: string;
	add?: string;
	deskOnly?: boolean;
}) {
	const remote = useSettings((s) => s.remote);
	if (props.deskOnly && remote) return null;
	return (
		<fieldset className="field">
			<legend>
				{props.label}
				{props.deskOnly && <i className="proto-desk"> desk only</i>}
			</legend>
			{props.rows.map((row) => (
				<div key={row} className="path-row">
					<span>{row}</span>
					<button type="button" className="pixel-button tiny">
						{props.action ?? "Remove"}
					</button>
				</div>
			))}
			{props.add && (
				<button type="button" className="pixel-button tiny proto-add">
					{props.add}
				</button>
			)}
		</fieldset>
	);
}

// ── the stage settings: 15 stages, a note each, a skill for four ──

const STAGES: [name: string, skill?: string, note?: string][] = [
	["Triage"],
	["Setup"],
	["Verify"],
	["Implement", "", "Use the house components. Run the gate before you finish."],
	["Browser check"],
	["Simplify", ""],
	["Prove", "verify", "Start the release binary on its own port and data folder."],
	["Review", ""],
	["Judge"],
	["Fix"],
	["Rework"],
	["Final browser check"],
	["Draft PR", undefined, "No work-item reference in the title."],
	["Push"],
	["Summary"],
];
const summaryOf = (skill?: string, note?: string) =>
	[skill && `skill ${skill}`, note && "note"].filter(Boolean).join(" · ") ||
	"farm default";

function StageFields({ stage }: { stage: (typeof STAGES)[number] }) {
	const [name, skill, note] = stage;
	return (
		<>
			{skill !== undefined && (
				<F
					label={`${name} skill`}
					value={skill}
					hint="Empty: the farm's default."
				/>
			)}
			<F
				label={`${name} note`}
				value={note}
				rows={4}
				hint="Added to the host's prompt for this stage."
			/>
		</>
	);
}

function Stages({ variant }: { variant: Variant }) {
	const [at, setAt] = useState(3);
	if (variant === "rail")
		return (
			<div className="proto-stages">
				<div role="listbox" aria-label="Stages">
					{STAGES.map(([name, skill, note], index) => (
						<button
							key={name}
							type="button"
							role="option"
							aria-selected={index === at}
							onClick={() => setAt(index)}
						>
							{name}
							{(skill || note) && <b> ●</b>}
						</button>
					))}
				</div>
				<div className="proto-fields" key={at}>
					<StageFields stage={STAGES[at]} />
				</div>
			</div>
		);
	if (variant === "twin")
		return (
			<table className="proto-stage-table">
				<thead>
					<tr>
						<th>Stage</th>
						<th>Skill</th>
						<th>Note</th>
					</tr>
				</thead>
				<tbody>
					{STAGES.map(([name, skill, note]) => (
						<tr key={name}>
							<th>{name}</th>
							<td>
								{skill !== undefined && (
									<input
										className="pixel-input"
										aria-label={`${name} skill`}
										placeholder="default"
										defaultValue={skill}
									/>
								)}
							</td>
							<td>
								<textarea
									className="pixel-input"
									aria-label={`${name} note`}
									rows={note ? 2 : 1}
									defaultValue={note}
								/>
							</td>
						</tr>
					))}
				</tbody>
			</table>
		);
	return (
		<div className="proto-fields">
			{STAGES.map((stage) => (
				<details key={stage[0]} className="proto-fold inner">
					<summary>
						{stage[0]} <small>{summaryOf(stage[1], stage[2])}</small>
					</summary>
					<div className="proto-fields">
						<StageFields stage={stage} />
					</div>
				</details>
			))}
		</div>
	);
}

// ── which setting goes where ──

type Section = {
	id: string;
	scope: Scope;
	title: string;
	summary: string;
	body: ReactNode;
};

function sections(variant: Variant, project: string, remote: boolean): Section[] {
	return [
		{
			id: "farmhands",
			scope: "factory",
			title: "Farmhands",
			summary: "limit 12 · others' items shown",
			body: (
				<>
					<F label="Farmhand limit" value="12" hint="From 1 to 24." />
					<T label="Hide others' items" />
					<F label="Tab title prefix" value="Agents Farm" />
				</>
			),
		},
		{
			id: "runs",
			scope: "factory",
			title: "Run defaults",
			summary: "2 reviewers · opus high / sonnet",
			body: (
				<>
					<F label="Default reviewer count" value="2" />
					<T label="Default browser checks" on />
					<F label="Judging group: model, effort" value="opus · high" />
					<F label="Doing group: model, effort" value="sonnet · unset" />
				</>
			),
		},
		{
			id: "remote",
			scope: "factory",
			title: "Remote access",
			summary: "1 remote name · 2 trusted devices",
			body: (
				<>
					<Rows
						label="Remote names"
						rows={["farm.example.ts.net"]}
						add="Add a name"
						deskOnly
					/>
					<F label="Password" value="••••••••" deskOnly hint="Set at the desk." />
					<Rows
						label="Trusted devices"
						rows={["iPhone · Safari · 2 h ago", "iPad · Safari · 9 days ago"]}
					/>
					{remote && (
						<button type="button" className="pixel-button">
							Log out this device
						</button>
					)}
				</>
			),
		},
		{
			id: "notify",
			scope: "factory",
			title: "Notifications",
			summary: "on · 1 subscribed device",
			body: (
				<>
					<T label="Desktop notifications in this browser" on />
					<button type="button" className="pixel-button">
						Subscribe this device to push
					</button>
					<Rows label="Subscribed devices" rows={["iPhone · installed app"]} />
				</>
			),
		},
		{
			id: "tracker",
			scope: "project",
			title: "Tracker",
			summary: `${project} · Azure DevOps`,
			body: (
				<>
					<F label="Name" value={project} />
					<F label="Tracker" value="Azure DevOps" />
					<F label="Tracker URL" value="https://dev.azure.com/example/Widgets" />
					<F label="Area path" value="Widgets\\Greenhouse" />
					<F label="Iteration" value="The team's current iteration" />
					<F label="Team" value="Widgets Team" />
					{!remote && (
						<button type="button" className="pixel-button bad">
							Remove project
						</button>
					)}
				</>
			),
		},
		{
			id: "repo",
			scope: "project",
			title: "Repository",
			summary: "{kind}/{id}-{slug} · own git identity",
			body: (
				<>
					<F label="Clone path" value="~/dev/widgets" deskOnly />
					<F label="Branch name template" value="{kind}/{id}-{slug}" />
					<div className="path-row">
						<F label="Git name" value="Farm Dev" />
						<F label="Git email" value="dev@example.com" />
					</div>
					<small>Both empty: git's own config.</small>
					<Rows
						label="Working directories"
						rows={[". (default)", "apps/web"]}
						add="Add a folder"
						deskOnly
					/>
					<F label="Worktree setup: script" value="scripts/setup.sh" deskOnly />
					<F label="Worktree teardown: skill" value="teardown" />
				</>
			),
		},
		{
			id: "agents",
			scope: "project",
			title: "Agents",
			summary: "1 gate command · 2 instruction files",
			body: (
				<>
					<F label="Quality gate commands" value="./gate.sh" rows={2} />
					<Rows
						label="Instruction files"
						rows={["docs/frontend.md", "docs/backend.md"]}
						add="Add a file"
						deskOnly
					/>
					<F label="Browser skill" value="verify" />
					<Rows
						label="Environment variables"
						rows={["SKIP_COMMIT_HOOK=1"]}
						add="Add a variable"
					/>
				</>
			),
		},
		{
			id: "stages",
			scope: "project",
			title: "Stages",
			summary: "3 notes · 1 skill",
			body: <Stages variant={variant} />,
		},
	];
}

// ── the three panes ──

function Rail({ list, phone, start }: { list: Section[]; phone: boolean; start: Scope }) {
	const first = list.find((s) => s.scope === start) ?? list[0];
	const [at, setAt] = useState<string | null>(phone ? null : first.id);
	const shown = list.find((s) => s.id === at);
	const group = (scope: Scope, label: string) => {
		const own = list.filter((s) => s.scope === scope);
		if (own.length === 0) return null;
		return (
			<>
				<h3>{label}</h3>
				{own.map((s) => (
					<button
						key={s.id}
						type="button"
						role="tab"
						aria-selected={s.id === at}
						onClick={() => setAt(s.id)}
					>
						{s.title}
						{phone && <small>{s.summary} ›</small>}
					</button>
				))}
			</>
		);
	};
	const rail = (
		<nav className="proto-rail" role="tablist" aria-orientation="vertical">
			{group("factory", "Factory")}
			{group("project", "This project")}
		</nav>
	);
	// The phone drills in: the list is one screen, a section the next.
	if (phone)
		return shown ? (
			<div className="proto-fields" key={at}>
				<button type="button" className="pixel-button tiny" onClick={() => setAt(null)}>
					‹ Settings
				</button>
				<h3>{shown.title}</h3>
				{shown.body}
			</div>
		) : (
			rail
		);
	return (
		<div className="proto-railed">
			{rail}
			<div className="proto-fields" role="tabpanel" key={at}>
				<h3>{shown?.title}</h3>
				{shown?.body}
			</div>
		</div>
	);
}

function Twin({ list, scope }: { list: Section[]; scope: Scope }) {
	const own = list.filter((s) => s.scope === scope);
	const [at, setAt] = useState(own[0]?.id);
	return (
		<>
			<div className="proto-strip" role="tablist">
				{own.map((s) => (
					<button
						key={s.id}
						type="button"
						role="tab"
						aria-selected={s.id === at}
						onClick={() => setAt(s.id)}
					>
						{s.title}
					</button>
				))}
			</div>
			<div className="proto-fields" role="tabpanel" key={at}>
				{own.find((s) => s.id === at)?.body}
			</div>
		</>
	);
}

function Fold({ list, phone, start }: { list: Section[]; phone: boolean; start: Scope }) {
	const [scope, setScope] = useState<Scope>(phone ? "factory" : start);
	const tab = (to: Scope, label: string) => (
		<button
			type="button"
			role="tab"
			aria-selected={scope === to}
			onClick={() => setScope(to)}
		>
			{label}
		</button>
	);
	return (
		<>
			{!phone && (
				<div className="proto-strip" role="tablist">
					{tab("factory", "Factory")}
					{tab("project", "This project")}
				</div>
			)}
			<div className="proto-fields">
				{list
					.filter((s) => s.scope === scope)
					.map((s) => (
						<details key={s.id} className="proto-fold" name="proto-fold">
							<summary>
								{s.title} <small>{s.summary}</small>
							</summary>
							<div className="proto-fields">{s.body}</div>
						</details>
					))}
			</div>
		</>
	);
}

export function Settings() {
	const { open, variant, remote } = useSettings();
	const phone = useNarrow();
	const project = useFarm(activeProject)?.name ?? "project";
	if (open === null) return null;
	// Project setup is hidden on the phone, with nothing in its place.
	const list = sections(variant, project, remote).filter(
		(s) => !phone || s.scope === "factory",
	);
	const scope = phone ? "factory" : open;
	const title =
		variant !== "twin"
			? "Settings"
			: scope === "project"
				? `Project: ${project}`
				: "Settings";
	const close = () => useSettings.setState({ open: null });
	return (
		<Dialog.Root open onOpenChange={(next) => !next && close()}>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop" />
				<Dialog.Popup className={`dialog proto-settings as-${variant}`}>
					<Dialog.Title>{title}</Dialog.Title>
					<div className="proto-body" key={`${variant}${phone}`}>
						{variant === "rail" && <Rail list={list} phone={phone} start={scope} />}
						{variant === "twin" && <Twin list={list} scope={scope} />}
						{variant === "fold" && <Fold list={list} phone={phone} start={scope} />}
					</div>
					<div className="form-actions">
						<Bar />
						<Button className="pixel-button" onClick={close}>
							Close
						</Button>
						<Button className="pixel-button go" onClick={close}>
							Save
						</Button>
					</div>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}

// A modal dialog makes the page behind it inert, so the open pane carries the bar itself.
export function SettingsSwitcher() {
	return useSettings((s) => s.open) ? null : <Bar />;
}

function Bar() {
	const { variant, remote } = useSettings();
	useEffect(() => {
		const onKey = (event: KeyboardEvent) => {
			const typing = (event.target as Element).closest(
				"input, textarea, select, [contenteditable]",
			);
			if (typing) return;
			if (event.key === "ArrowLeft") step(-1);
			if (event.key === "ArrowRight") step(1);
		};
		addEventListener("keydown", onKey);
		return () => removeEventListener("keydown", onKey);
	}, []);
	return (
		<div className="proto-switcher proto-settings-switcher">
			<button type="button" aria-label="Previous variant" onClick={() => step(-1)}>
				‹
			</button>
			<span>
				{variant} · {VARIANTS[variant]}
			</span>
			<button type="button" aria-label="Next variant" onClick={() => step(1)}>
				›
			</button>
			<button
				type="button"
				onClick={() => useSettings.setState({ remote: !remote })}
			>
				{remote ? "remote caller" : "at the desk"}
			</button>
		</div>
	);
}
