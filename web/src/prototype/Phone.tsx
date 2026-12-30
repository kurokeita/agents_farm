// PROTOTYPE, never merge. The parts that only a phone variant has, and the variant switcher.
import { Button } from "@base-ui/react/button";
import { useEffect, useState } from "react";
import { Panel } from "../Panels";
import { plotViews } from "../scene";
import { type Poll, useFarm } from "../store";
import { VARIANTS, type Variant, variant } from "./data";
import "./phone.css";

const keys = Object.keys(VARIANTS) as Variant[];

function show(step: number) {
	const next = keys[(keys.indexOf(variant) + step + keys.length) % keys.length];
	location.search = `?variant=${next}`;
}

export function Switcher() {
	useEffect(() => {
		const onKey = (event: KeyboardEvent) => {
			const typing = (event.target as Element).closest(
				"input, textarea, select, [contenteditable]",
			);
			if (typing) return;
			if (event.key === "ArrowLeft") show(-1);
			if (event.key === "ArrowRight") show(1);
		};
		addEventListener("keydown", onKey);
		return () => removeEventListener("keydown", onKey);
	}, []);
	return (
		<div className="proto-switcher">
			<button type="button" aria-label="Previous variant" onClick={() => show(-1)}>
				‹
			</button>
			<span>
				{variant} · {VARIANTS[variant]}
			</span>
			<button type="button" aria-label="Next variant" onClick={() => show(1)}>
				›
			</button>
		</div>
	);
}

export function PlotList({
	project,
	poll,
	warehouseLabel,
	onOpenItem,
	onOpenWarehouse,
}: {
	project: number;
	poll: Poll | undefined;
	warehouseLabel: string;
	onOpenItem: (number: number) => void;
	onOpenWarehouse: () => void;
}) {
	const inbox = useFarm((s) => s.inbox);
	const { limit, busy } = useFarm((s) => s.farm.farmhands);
	const waiting = inbox.filter((e) => e.project === project).map((e) => e.workItem);
	const views = plotViews(poll, waiting);
	return (
		<section className="proto-plots" aria-label="Plots">
			<h2>
				Plots · {views.filter(Boolean).length}
				<small>
					{" "}
					· {limit - busy.length} of {limit} farmhands rest
				</small>
			</h2>
			<ul className="cards">
				{views.map((view, i) => {
					const number = poll?.plots[i];
					if (!view || !number) return null;
					const hand = busy.find(
						(b) => b.project === project && b.workItem === number,
					);
					return (
						<li key={number} className={view.waitingOnDev ? "card entry" : "card"}>
							<Button className="card-title" onClick={() => onOpenItem(number)}>
								{view.title}
							</Button>
							<small>
								{hand && <span aria-hidden="true">🧑‍🌾 </span>}
								{view.state}
							</small>
						</li>
					);
				})}
			</ul>
			<Button className="pixel-button" onClick={onOpenWarehouse}>
				<span aria-hidden="true">🏚 </span>
				{warehouseLabel}
			</Button>
		</section>
	);
}

export type Tab = "farm" | "seeds" | "inbox" | "farmhands";

export function ProjectPicker({
	projects,
	active,
	label,
	onPick,
}: {
	projects: { id: number; name: string }[];
	active: number | undefined;
	label: (project: number) => string;
	onPick: (project: number) => void;
}) {
	const [open, setOpen] = useState(false);
	return (
		<>
			<Button
				className="pixel-button proto-project"
				aria-label="Project"
				aria-haspopup="dialog"
				onClick={() => setOpen(true)}
			>
				{active === undefined ? "No project" : label(active)} ▾
			</Button>
			<Panel
				icon="🏡"
				title="Projects"
				close="Close"
				className="proto-projects"
				open={open}
				onClose={() => setOpen(false)}
				focusItem={undefined}
			>
				{projects.map((p) => (
					<Button
						key={p.id}
						className="pixel-button"
						aria-current={p.id === active ? "true" : undefined}
						onClick={() => {
							setOpen(false);
							onPick(p.id);
						}}
					>
						{label(p.id)}
					</Button>
				))}
			</Panel>
		</>
	);
}

/** A swipe down from a sheet's top edge closes it. A confirm (`.above-pane`) closes only by its buttons. */
export function useSwipeToClose(on: boolean) {
	useEffect(() => {
		if (!on) return;
		let sheet: HTMLElement | null = null;
		let from = 0;
		const pulled = (event: TouchEvent) =>
			event.changedTouches[0].clientY - from;
		const onStart = (event: TouchEvent) => {
			const hit = (event.target as Element).closest<HTMLElement>(
				".dialog, .pane",
			);
			const y = event.touches[0].clientY;
			if (!hit || hit.matches(".above-pane") || hit.scrollTop > 0) return;
			if (y - hit.getBoundingClientRect().top > 44) return;
			sheet = hit;
			from = y;
		};
		const onMove = (event: TouchEvent) => {
			if (!sheet) return;
			// Else the browser takes the pull as its own: a scroll or a refresh.
			event.preventDefault();
			sheet.style.translate = `0 ${Math.max(0, pulled(event))}px`;
		};
		const onEnd = (event: TouchEvent) => {
			if (!sheet) return;
			sheet.style.translate = "";
			if (pulled(event) > 80)
				sheet.dispatchEvent(
					new KeyboardEvent("keydown", { key: "Escape", bubbles: true }),
				);
			sheet = null;
		};
		addEventListener("touchstart", onStart);
		addEventListener("touchmove", onMove, { passive: false });
		addEventListener("touchend", onEnd);
		return () => {
			removeEventListener("touchstart", onStart);
			removeEventListener("touchmove", onMove);
			removeEventListener("touchend", onEnd);
		};
	}, [on]);
}

export function TabBar({
	current,
	seeds,
	inbox,
	onShow,
}: {
	current: Tab;
	seeds: number;
	inbox: number;
	onShow: (tab: Tab) => void;
}) {
	const tabs: [Tab, string, string][] = [
		["farm", "🌻", "Farm"],
		["seeds", "🌰", `Seeds ${seeds}`],
		["inbox", "✉", `Inbox ${inbox}`],
		["farmhands", "🧑‍🌾", "Hands"],
	];
	return (
		<nav className="proto-tabbar" aria-label="Sections">
			{tabs.map(([tab, icon, label]) => (
				<button
					key={tab}
					type="button"
					aria-current={tab === current ? "page" : undefined}
					onClick={() => onShow(tab)}
				>
					<span aria-hidden="true">{icon}</span>
					{label}
				</button>
			))}
		</nav>
	);
}
