import { Button } from "@base-ui/react/button";
import { Dialog } from "@base-ui/react/dialog";
import type { ReactNode } from "react";
import type { WorkItem } from "./store";

const SEED_GROUPS = [
	{ state: "new", label: "New" },
	{ state: "needs-info", label: "Needs-info" },
	{ state: "ready-for-human", label: "Ready-for-human" },
	{ state: "ready-for-agent", label: "Ready-for-agent" },
] as const;

export const isSeed = (item: WorkItem) =>
	SEED_GROUPS.some((group) => group.state === item.state);

type PanelProps = { open: boolean; onClose: () => void; items: WorkItem[] };

function Panel({
	title,
	open,
	onClose,
	children,
}: {
	title: string;
	open: boolean;
	onClose: () => void;
	children: ReactNode;
}) {
	return (
		<Dialog.Root open={open} onOpenChange={(next) => !next && onClose()}>
			<Dialog.Portal>
				<Dialog.Backdrop className="dialog-backdrop" />
				<Dialog.Popup className="dialog panel">
					<Dialog.Title>{title}</Dialog.Title>
					{children}
					<div className="form-actions">
						<Button className="pixel-button" onClick={onClose}>
							Close
						</Button>
					</div>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}

function Rows({ items }: { items: WorkItem[] }) {
	return (
		<ul className="work-items">
			{items.map((w) => (
				<li key={w.number}>
					<a href={w.url} target="_blank" rel="noreferrer">
						#{w.number}
					</a>{" "}
					{w.title}
					{w.owner === "other" && <span className="badge">read-only</span>}
				</li>
			))}
		</ul>
	);
}

export function SeedBag({ items, ...props }: PanelProps) {
	return (
		<Panel title="Seed bag" {...props}>
			{SEED_GROUPS.map(({ state, label }) => (
				<section key={state} aria-label={label}>
					<h3>{label}</h3>
					<Rows items={items.filter((w) => w.state === state)} />
				</section>
			))}
		</Panel>
	);
}

export function Warehouse({ items, ...props }: PanelProps) {
	const done = items
		.filter((w) => w.state === "done")
		.sort((a, b) => b.number - a.number);
	return (
		<Panel title="Warehouse" {...props}>
			<Rows items={done} />
		</Panel>
	);
}
