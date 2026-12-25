import { useEffect, useEffectEvent, useRef, useState } from "react";
import { useRemembered } from "./remembered";
import { type InboxEntry, type PaneTab, useFarm } from "./store";

/** Opens the entry's work item, or the inbox for an entry without one. */
export type OpenEntry = (
	id: number,
	project: number,
	workItem: number | null,
	tab?: PaneTab,
) => void;

const KIND: Record<InboxEntry["kind"], string> = {
	question: "Question",
	notice: "Notice",
	reply: "Proposed reply",
};

export function useNotifications(onOpen: OpenEntry) {
	const [turnedOff, setTurnedOff] = useRemembered("desktopNotificationsOff", {
		everyTab: true,
	});
	const [unanswered, setUnanswered] = useState(false);
	const supported = "Notification" in window;
	const [permission, setPermission] = useState(
		supported ? Notification.permission : undefined,
	);
	const on = !turnedOff && permission === "granted";
	const waiting = !turnedOff && permission === "default" && !unanswered;
	const open = useEffectEvent(onOpen);

	const asking = useRef(false);
	async function ask() {
		if (asking.current) return;
		asking.current = true;
		const answer = await Notification.requestPermission();
		asking.current = false;
		setPermission(answer);
		setUnanswered(answer === "default");
	}
	const askOnce = useEffectEvent(ask);

	useEffect(() => {
		if (!waiting) return;
		// Firefox shows its question only after a click or a key press on the page.
		const onGesture = () => {
			if (navigator.userActivation.isActive) askOnce();
		};
		window.addEventListener("click", onGesture);
		window.addEventListener("keydown", onGesture);
		return () => {
			window.removeEventListener("click", onGesture);
			window.removeEventListener("keydown", onGesture);
		};
	}, [waiting]);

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
					open(id, project, workItem, "inbox");
				};
			}
		});
	}, [on]);

	function turn(on: boolean) {
		setTurnedOff(!on);
		if (on) ask();
	}

	let missing = "";
	if (permission === "denied") {
		missing =
			"The browser blocks notifications from this page. Allow them in its site settings.";
	} else if (waiting) {
		missing = "Not allowed by the browser yet. Answer its question.";
	} else if (unanswered && permission === "default") {
		missing = "Not allowed by the browser yet. Turn this on to be asked again.";
	}

	return { supported, checked: on || waiting, missing, turn };
}
