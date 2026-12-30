// PROTOTYPE, never merge. The usage and resources view on the real page, round 3:
// a signboard beside the warehouse on the desk, a header button that drops the gauges on the phone.
// Fake readings: `?load=calm|high|unknown`. Under 750 px the page is the decided phone layout.
import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import { create } from "zustand";
import { useFarm } from "../store";
import "./meters.css";

const LOADS = {
	calm: "calm",
	high: "high",
	unknown: "usage unknown",
} as const;
type Load = keyof typeof LOADS;
type Disk = "whole" | "worktrees";

const asked = new URLSearchParams(location.search).get("load");
const useMeters = create(() => ({
	load: (asked && asked in LOADS ? asked : "calm") as Load,
	disk: "whole" as Disk,
	dropped: false,
	open: false,
}));

function nextLoad() {
	const keys = Object.keys(LOADS) as Load[];
	const load = keys[(keys.indexOf(useMeters.getState().load) + 1) % keys.length];
	useMeters.setState({ load });
	history.replaceState(null, "", `${location.pathname}?load=${load}`);
}

type Meter = { label: string; percent: number | null; detail: string };
const meter = (label: string, percent: number | null, detail: string): Meter => ({
	label,
	percent,
	detail,
});

function readings(load: Load, disk: Disk) {
	const high = load === "high";
	const usage =
		load === "unknown"
			? [
					meter("5 h", null, "5-hour session: usage unknown"),
					meter("7 d", null, "7-day window: usage unknown"),
				]
			: [
					meter("5 h", high ? 91 : 34, `5-hour session, resets in ${high ? "0 h 40" : "3 h 12"} min`),
					meter("7 d", high ? 84 : 61, "7-day window, resets Sat 09:00"),
				];
	const cpu = meter("CPU", high ? 96 : 22, `8 cores, load ${high ? 11.4 : 1.8}`);
	const ram = meter("RAM", high ? 93 : 58, `${high ? 29.8 : 18.6} of 32 GB`);
	const swap = meter("Swap", high ? 62 : 4, `${high ? 3.1 : 0.2} of 5 GB`);
	const shownDisk =
		disk === "whole"
			? meter("Disk", high ? 95 : 71, `${high ? 475 : 355} of 500 GB, the whole disk`)
			: meter("Disk", high ? 9 : 4, `${high ? 45 : 20} GB of worktrees, of 500 GB`);
	return {
		usage,
		machine: [cpu, ram, swap, shownDisk],
		glance: [...usage, cpu, ram, shownDisk],
	};
}

// The bands of the dev's status line, by what is left: over 60, over 30, over 10, the rest.
const BANDS = ["#4eba65", "#de8e3e", "#ea580c", "#b74426"];
const band = (percent: number) =>
	percent < 40 ? 0 : percent < 70 ? 1 : percent < 90 ? 2 : 3;
const value = (m: Meter) => (m.percent === null ? "?" : `${m.percent}%`);

function Bar({ meter }: { meter: Meter }) {
	if (meter.percent === null) return <span className="proto-bar unknown" />;
	const style = {
		"--v": `${meter.percent}%`,
		"--fill": BANDS[band(meter.percent)],
	} as React.CSSProperties;
	return <span className="proto-bar" style={style} />;
}

function Details() {
	const { load, disk } = useMeters();
	const { usage, machine } = readings(load, disk);
	const busy = useFarm((s) => s.farm.farmhands.busy);
	const row = (m: Meter) => (
		<li key={m.label}>
			<b>{m.label}</b>
			<Bar meter={m} />
			<b>{value(m)}</b>
			<small>{m.detail}</small>
		</li>
	);
	return (
		<Dialog.Root
			open
			onOpenChange={(next) => !next && useMeters.setState({ open: false })}
		>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop" />
				<Dialog.Popup className="dialog panel proto-meters">
					<Dialog.Title>Meters</Dialog.Title>
					<h3>Claude usage</h3>
					<ul>{usage.map(row)}</ul>
					<small>
						Read 3 min ago, every 5 min.{" "}
						<Button className="pixel-button tiny">Read now</Button>
					</small>
					<h3>This machine</h3>
					<ul>{machine.map(row)}</ul>
					<div className="chips">
						{(["whole", "worktrees"] as Disk[]).map((d) => (
							<button
								key={d}
								type="button"
								className="chip"
								aria-pressed={d === disk}
								onClick={() => useMeters.setState({ disk: d })}
							>
								{d === "whole" ? "Whole disk" : "Worktrees"}
							</button>
						))}
					</div>
					<small>Read every 5 s while this is open, every 60 s otherwise.</small>
					<h3>By farmhand</h3>
					<ul>
						{busy.map((b, i) => (
							<li key={b.farmhand}>
								<b>#{b.workItem}</b>
								<small>
									Farmhand {b.farmhand} · CPU{" "}
									{load === "high" ? 44 - i * 9 : 9 - i * 4}% · RAM{" "}
									{(1.4 - i * 0.5).toFixed(1)} GB
								</small>
							</li>
						))}
					</ul>
					<div className="form-actions">
						<Dialog.Close className="pixel-button">Close</Dialog.Close>
					</div>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}

export function Meters({ place }: { place: "header" | "farm" }) {
	const { load, disk, dropped, open } = useMeters();
	const { glance } = readings(load, disk);
	const worst = Math.max(...glance.map((m) => m.percent ?? 0));
	const board = (
		<button
			type="button"
			className={`proto-glance ${place}`}
			aria-label="Meter details"
			onClick={() => useMeters.setState({ open: true })}
		>
			{glance.map((m) => (
				<span key={m.label}>
					<small>{m.label}</small>
					<Bar meter={m} />
					<b>{value(m)}</b>
				</span>
			))}
		</button>
	);
	if (place === "farm") return board;
	return (
		<>
			<Button
				className="pixel-button proto-drop"
				aria-label="Meters"
				aria-expanded={dropped}
				style={{ background: BANDS[band(worst)] }}
				onClick={() => useMeters.setState({ dropped: !dropped })}
			>
				{worst}% {dropped ? "▴" : "▾"}
			</Button>
			{dropped && board}
			{open && <Details />}
		</>
	);
}

export function Switcher() {
	const load = useMeters((s) => s.load);
	return (
		<div className="proto-switcher">
			<button type="button" onClick={nextLoad}>
				⟳ {LOADS[load]}
			</button>
		</div>
	);
}
