import { Button } from "@base-ui/react/button";
import {
	useEffect,
	useEffectEvent,
	useRef,
	useState,
	useSyncExternalStore,
} from "react";
import { SendButton } from "./CommandButton";
import { DetailPane } from "./DetailPane";
import { Farm } from "./Farm";
import { FarmhandsPane } from "./FarmhandsPane";
import { FormError } from "./FormError";
import { InboxPanel } from "./Inbox";
import type { OpenEntry } from "./notifications";
import { isSeed, SeedBag, Warehouse } from "./Panels";
import { ProjectDialog } from "./ProjectDialog";
import { variant } from "./prototype/data";
import { isForMarket, Market } from "./prototype/Market";
import { Meters, Switcher } from "./prototype/Meters";
import {
	PlotList,
	ProjectPicker,
	TabBar,
	useSwipeToClose,
} from "./prototype/Phone";
import { Settings, SettingsSwitcher, useSettings } from "./prototype/Settings";
import { useRemembered } from "./remembered";
import {
	activeProject,
	type MoveAction,
	navigate,
	type Poll,
	postCommand,
	request,
	useFarm,
	type WorkItem,
	workItemInPane,
} from "./store";

type Panel = "seeds" | "warehouse" | "market" | "inbox" | "farmhands";

// A double click on an opener ends on the new backdrop. The window hears it before Base UI does.
window.addEventListener(
	"click",
	(event) => {
		const backdrop = (event.target as Element).role === "presentation";
		if (event.detail > 1 && backdrop) event.stopPropagation();
	},
	true,
);

// The inbox takes 360 px, and a farm under 386 px needs the phone rules, which go by the window.
const NARROW = "(width < 750px)";
function onNarrowChange(changed: () => void) {
	const query = matchMedia(NARROW);
	query.addEventListener("change", changed);
	return () => query.removeEventListener("change", changed);
}

function RefreshProject({ project, poll }: { project: number; poll?: Poll }) {
	const [error, setError] = useState<string>();
	const endedWell = poll?.status === "ok" && !poll.reading;
	const [lastEndedWell, setLastEndedWell] = useState(endedWell);
	if (endedWell !== lastEndedWell) {
		setLastEndedWell(endedWell);
		if (endedWell) setError(undefined);
	}
	async function press() {
		setError(undefined);
		const url = `/api/projects/${project}/poll`;
		setError((await request(url, "POST", {})).error);
	}
	return (
		<>
			<SendButton
				className="pixel-button"
				aria-label="Refresh project"
				disabled={poll?.reading ?? true}
				focusableWhenDisabled
				onClick={press}
			>
				↻
			</SendButton>
			<FormError error={error} />
		</>
	);
}

export function App({ reconnect }: { reconnect: () => void }) {
	const live = useFarm((s) => s.live);
	const projects = useFarm((s) => s.farm.projects);
	const active = useFarm(activeProject);
	const poll = useFarm((s) => (active ? s.farm.polls[active.id] : undefined));
	const farmhands = useFarm((s) => s.farm.farmhands);
	const hideOthers = useFarm((s) => s.hideOthers);
	const items = (poll?.workItems ?? []).filter(
		(w) => !hideOthers || w.owner !== "other",
	);
	const inPane = useFarm(workItemInPane);
	const main = useRef<HTMLElement>(null);
	const [panel, setPanel] = useState<Panel | null>(null);
	const shownPanel = inPane === undefined ? panel : null;
	const [commandErrors, setCommandErrors] = useState<
		Record<number, { text?: string; startOf?: number; lastRun: number }>
	>({});
	const projectId = active?.id ?? 0;
	const failed = commandErrors[projectId];
	const commandError = failed?.text;
	const lastRunOf = (number = 0) => poll?.runs[number]?.[0]?.id ?? 0;
	// A command keeps the one it was sent with, so a late error reaches its own project.
	const setCommandError = (text: string | undefined, startOf?: number) => {
		const error = { text, startOf, lastRun: lastRunOf(startOf) };
		setCommandErrors((errors) => ({ ...errors, [projectId]: error }));
	};
	// The factory can take up a start whose answer never came, as after a restart.
	if (failed && lastRunOf(failed.startOf) > failed.lastRun)
		setCommandError(undefined);
	// The seed bag and the detail pane show the error themselves, and one banner fits on the farm.
	const commandFailed =
		live &&
		commandError !== undefined &&
		shownPanel !== "seeds" &&
		inPane === undefined;
	const move = async (number: number, action: MoveAction) => {
		setCommandError(undefined);
		const failure = await postCommand(active?.id, number, "move", { action });
		if (failure) setCommandError(`Move failed. #${number}: ${failure}`);
	};
	/** The number of the card, or the id of the inbox entry, that opened the detail pane. */
	const [lastOpened, setLastOpened] = useState<number>();
	const openItem = (number: number) => {
		setLastOpened(number);
		navigate(`/projects/${active?.id}/work-items/${number}`);
	};
	const openPanel = (next: Panel) => {
		setLastOpened(undefined);
		setPanel(next);
	};
	const [pinRemembered, pinInbox] = useRemembered("inboxPinned");
	const narrow = useSyncExternalStore(
		onNarrowChange,
		() => matchMedia(NARROW).matches,
	);
	const inboxPinned = pinRemembered && !narrow;
	const phone = narrow ? variant : "now";
	useSwipeToClose(phone === "sheets");
	const [pinnedClosed, setPinnedClosed] = useState(false);
	// Pinned just now, or in a window that has become wide enough, it moves beside the farm.
	if (inboxPinned && panel === "inbox") {
		setPanel(null);
		setPinnedClosed(false);
	}
	const inbox = useFarm((s) => s.inbox);
	const trackerWrites = useFarm((s) => s.trackerWrites);
	const tabTitlePrefix = useFarm((s) => s.tabTitlePrefix);
	useEffect(() => {
		const count = inbox.length > 0 ? `(${inbox.length}) ` : "";
		const project = active ? ` ● ${active.name}` : "";
		document.title = `${count}${tabTitlePrefix}${project}`;
	}, [inbox.length, tabTitlePrefix, active]);
	const openEntry: OpenEntry = (id, project, workItem, tab) => {
		setPanel(inboxPinned ? null : "inbox");
		setLastOpened(id);
		if (workItem !== null) {
			navigate(`/projects/${project}/work-items/${workItem}`, tab);
		} else if (inboxPinned) setPinnedClosed(false);
		else navigate(`/projects/${active?.id}`);
	};
	/** The id of the project that is edited, so its removal closes the dialog. */
	const [dialog, setDialog] = useState<"add" | number | null>(null);
	const edited = projects.find((p) => p.id === dialog);
	if (typeof dialog === "number" && !edited) setDialog(null);
	/** The entry of a clicked notification, which opens once the project dialog is closed. */
	const [leavingFor, setLeavingFor] = useState<Parameters<OpenEntry>>();
	const dialogClosed = useEffectEvent(() => {
		if (leavingFor) openEntry(...leavingFor);
		setLeavingFor(undefined);
	});
	useEffect(() => {
		if (dialog === null) dialogClosed();
	}, [dialog]);
	// Live once is enough: a stream that drops must not close the dialog under the dev's typing.
	const [wasLive, setWasLive] = useState(live);
	if (live && !wasLive) setWasLive(true);
	const pinnedInboxOpen = inboxPinned && wasLive && !pinnedClosed;
	const open = dialog !== null || (wasLive && projects.length === 0);
	const seeds = items.filter(
		(w) => isSeed(w) && !poll?.plots.includes(w.number),
	);
	const done = items.filter((w) => w.state === "done");
	const counted = (label: string, belong: WorkItem[]) =>
		poll?.workItems ? `${label} · ${belong.length}` : label;
	const seedsLabel = counted("Seed bag", seeds);
	const warehouseLabel = counted("Warehouse", done);
	const underReview = items.filter(
		(w) => isForMarket(w) && poll?.plots.includes(w.number),
	);
	const market = items.filter(
		(w) => isForMarket(w) && !poll?.plots.includes(w.number),
	);
	const marketLabel = counted("Market", market);
	const workingIn = (project: number) => {
		const count = farmhands.busy.filter((b) => b.project === project).length;
		return count > 0 ? ` (${count})` : "";
	};

	return (
		<>
			<header className="top-bar">
				<h1>
					<span aria-hidden="true">🌻 </span>agents_farm
				</h1>
				<div className="tabs" role="tablist" aria-label="Projects">
					{projects.map((p) => (
						<Button
							key={p.id}
							role="tab"
							aria-selected={p.id === active?.id}
							className="pixel-button tab"
							onClick={() => navigate(`/projects/${p.id}`)}
						>
							{inbox.some((e) => e.project === p.id && e.workItem === null) && (
								<span role="img" aria-label="Tracker problem">
									!{" "}
								</span>
							)}
							{p.name}
							{workingIn(p.id)}
						</Button>
					))}
				</div>
				{phone !== "now" && (
					<ProjectPicker
						projects={projects}
						active={active?.id}
						label={(id) =>
							(inbox.some((e) => e.project === id && e.workItem === null)
								? "! "
								: "") +
							projects.find((p) => p.id === id)?.name +
							workingIn(id)
						}
						onPick={(id) => navigate(`/projects/${id}`)}
					/>
				)}
				{active && (
					<Button
						className="pixel-button"
						aria-label="Edit project"
						onClick={() => useSettings.setState({ open: "project" })}
					>
						⚙
					</Button>
				)}
				{active && (
					<RefreshProject key={active.id} project={active.id} poll={poll} />
				)}
				<Button
					className="pixel-button"
					aria-label="Add project"
					onClick={() => setDialog("add")}
				>
					+
				</Button>
				<Meters place="header" />
				{!trackerWrites && (
					<span className="chip warn" role="status">
						Tracker writes off
					</span>
				)}
			</header>
			<main ref={main} className="farm">
				<InboxPanel
					open={shownPanel === "inbox"}
					beside={pinnedInboxOpen}
					pinned={pinRemembered}
					onPin={(pinned) => {
						pinInbox(pinned);
						// Unpinned, it stays open over the farm.
						setPanel("inbox");
					}}
					entries={inbox}
					container={main}
					focusEntry={lastOpened}
					onClose={() => {
						// Pinned, it leaves `panel` alone: another one may wait behind the detail pane.
						if (inboxPinned) setPinnedClosed(true);
						else setPanel(null);
					}}
					onOpen={(...entry) => {
						if (dialog !== null) setLeavingFor(entry);
						// With no project the entry is gone too, and the add-project dialog stays.
						else if (active) openEntry(...entry);
					}}
				/>
				{!live && (
					<div className="banner" role="status">
						Reconnecting to the factory…
						<Button className="pixel-button" onClick={reconnect}>
							Retry now
						</Button>
					</div>
				)}
				{commandFailed && (
					<div className="banner" role="alert">
						{commandError}
						<Button
							className="pixel-button"
							onClick={() => setCommandError(undefined)}
						>
							Dismiss
						</Button>
					</div>
				)}
				{live && !commandFailed && poll && poll.status !== "ok" && (
					<div className="banner" role="status">
						{poll.status === "failed"
							? "Tracker data is stale: the last poll failed."
							: "Waiting for the first poll…"}
					</div>
				)}
				{active && (
					<div className="scene">
						<Farm
							key={active.id}
							project={active.id}
							name={active.name}
							poll={poll}
							farmhands={farmhands}
							seedsLabel={seedsLabel}
							warehouseLabel={warehouseLabel}
							marketLabel={marketLabel}
							onOpen={openPanel}
							onOpenItem={openItem}
						/>
						{phone === "tabs" && (
							<PlotList
								project={active.id}
								poll={poll}
								warehouseLabel={warehouseLabel}
								onOpenItem={openItem}
								onOpenWarehouse={() => openPanel("warehouse")}
							/>
						)}
					</div>
				)}
				{phone === "tabs" && (
					<TabBar
						current={
							shownPanel === null ||
							shownPanel === "warehouse" ||
							shownPanel === "market"
								? "farm"
								: shownPanel
						}
						seeds={seeds.length}
						inbox={inbox.length}
						onShow={(tab) => (tab === "farm" ? setPanel(null) : openPanel(tab))}
					/>
				)}
				<Switcher />
				<SettingsSwitcher />
				<Settings />
				<footer className="toolbar">
					<Button
						className="pixel-button"
						// A pinned inbox shows from the first snapshot on.
						disabled={inboxPinned && !wasLive}
						aria-expanded={pinnedInboxOpen}
						onClick={() =>
							inboxPinned ? setPinnedClosed(!pinnedClosed) : openPanel("inbox")
						}
					>
						<span aria-hidden="true">✉ </span>
						{`Inbox (${inbox.length})`}
					</Button>
					<Button
						className="pixel-button go"
						onClick={() => openPanel("seeds")}
					>
						<span aria-hidden="true">🌰 </span>
						{seedsLabel}
					</Button>
					<Button
						className="pixel-button"
						onClick={() => openPanel("warehouse")}
					>
						<span aria-hidden="true">🏚 </span>
						{warehouseLabel}
					</Button>
					<Button className="pixel-button" onClick={() => openPanel("market")}>
						<span aria-hidden="true">🧺 </span>
						{marketLabel}
					</Button>
					<Button
						className="pixel-button"
						disabled={!wasLive}
						onClick={() => useSettings.setState({ open: "factory" })}
					>
						<span aria-hidden="true">🧑‍🌾 </span>
						Farmhands
					</Button>
					<a
						className="source"
						href="https://github.com/kurokeita/agents_farm"
						target="_blank"
						rel="noreferrer"
					>
						Source
					</a>
				</footer>
			</main>
			<SeedBag
				key={`seed-bag-${active?.id}`}
				project={active}
				error={commandError}
				onError={setCommandError}
				onMove={move}
				focusItem={lastOpened}
				open={shownPanel === "seeds"}
				onClose={() => setPanel(null)}
				items={seeds}
				runs={poll?.runs}
				onOpenItem={openItem}
			/>
			<Warehouse
				key={`warehouse-${active?.id}`}
				project={active}
				focusItem={lastOpened}
				open={shownPanel === "warehouse"}
				onClose={() => setPanel(null)}
				items={done}
				onOpenItem={openItem}
			/>
			<Market
				key={`market-${active?.id}`}
				project={active}
				focusItem={lastOpened}
				open={shownPanel === "market"}
				onClose={() => setPanel(null)}
				items={market}
				planted={underReview}
				onOpenItem={openItem}
			/>
			{shownPanel === "farmhands" && (
				<FarmhandsPane onClose={() => setPanel(null)} />
			)}
			{active && inPane !== undefined && (
				<DetailPane
					key={`${active.id}/${inPane}`}
					project={active}
					number={inPane}
					poll={poll}
					container={main}
					error={commandError}
					onError={setCommandError}
					onMove={move}
					onClose={() => navigate(`/projects/${active.id}`)}
				/>
			)}
			<ProjectDialog
				key={edited?.id ?? "add"}
				open={open}
				project={edited}
				leaving={leavingFor !== undefined}
				onStay={() => setLeavingFor(undefined)}
				onClose={() => setDialog(null)}
				onWarned={() => setDialog(edited?.id ?? "add")}
			/>
		</>
	);
}
