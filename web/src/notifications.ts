import { useEffect, useEffectEvent, useState } from "react";
import { useRemembered } from "./remembered";
import { type InboxEntry, useFarm } from "./store";

/** Opens the entry's work item, or the inbox for an entry without one. */
export type OpenEntry = (
	id: number,
	project: number,
	workItem: number | null,
) => void;

const KIND: Record<InboxEntry["kind"], string> = {
	question: "Question",
	notice: "Notice",
};

export function useNotifications(onOpen: OpenEntry) {
	const [wanted, setWanted] = useRemembered("desktopNotifications", {
		everyTab: true,
	});
	const [asked, setAsked] = useState(false);
	const supported = "Notification" in window;
	const [permission, setPermission] = useState(
		supported ? Notification.permission : undefined,
	);
	const on = wanted && permission === "granted";
	const open = useEffectEvent(onOpen);

	useEffect(() => {
		if (!supported) return;
		navigator.permissions
			?.query({ name: "notifications" })
			.then((status) =>
				status.addEventListener("change", () =>
					setPermission(Notification.permission),
				),
			);
	}, [supported]);

	useEffect(() => {
		if (!on) return;
		return useFarm.subscribe(({ inbox, farm }, before) => {
			// The first snapshot of a stream arrives before the stream counts as live.
			if (!before.live || document.hasFocus()) return;
			for (const { id, kind, project, workItem } of inbox) {
				if (before.inbox.some((e) => e.id === id)) continue;
				const name = farm.projects.find((p) => p.id === project)?.name;
				const item = farm.polls[project]?.workItems?.find(
					(w) => w.number === workItem,
				);
				const notification = new Notification(`${KIND[kind]} · ${name}`, {
					body: workItem ? `#${workItem} ${item?.title ?? ""}`.trim() : "",
					// Several tabs notify for the same entry, and the browser keeps one per tag.
					tag: `${id}`,
				});
				notification.onclick = () => {
					window.focus();
					open(id, project, workItem);
				};
			}
		});
	}, [on]);

	async function turn(on: boolean) {
		setAsked(on);
		if (on) {
			const answer = await Notification.requestPermission();
			setPermission(answer);
			if (answer !== "granted") return;
		}
		setWanted(on);
	}

	let offBecause = "";
	if (permission === "denied") {
		offBecause =
			"The browser blocks notifications from this page. Allow them in its site settings.";
	} else if (permission === "default" && (wanted || asked)) {
		offBecause =
			"Not allowed by the browser yet. Answer its question, or turn this on to be asked again.";
	}

	return { supported, on, offBecause, turn };
}
