// PROTOTYPE, never merge. The parts that only a phone variant has, and the variant switcher.
import { Button } from "@base-ui/react/button";
import { useEffect } from "react";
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
