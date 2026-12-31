import type { RefObject } from "react";

/** The `ref` of a message that sticks to the edge of its panel, where it can cover the focused control. */
export const showFocus = (message: HTMLElement | null) => {
	if (message) document.activeElement?.scrollIntoView({ block: "nearest" });
};

/** An element that goes away with the focus in it, or in a menu it opened, gives the focus to its panel. */
export const passFocusOn = (element: HTMLElement | null) => () => {
	if (
		element?.contains(document.activeElement) ||
		element?.querySelector("[data-popup-open]")
	)
		element.closest<HTMLElement>("[tabindex]")?.focus();
};

/**
 * For the `finalFocus` of a dialog whose button can go away while it is open: then the inbox that
 * the button was in, or else the open seed bag or detail pane.
 * With none of them, a focus that has moved on already stays there.
 */
export const triggerOrPane = (trigger: RefObject<HTMLElement | null>) => {
	// Read while the dialog is open: a button that is gone no longer tells where it was.
	const inbox = trigger.current?.closest<HTMLElement>(".inbox");
	return () => {
		if (trigger.current?.isConnected) return trigger.current;
		if (inbox?.isConnected) return inbox;
		const bag = document.querySelector<HTMLElement>(".seed-bag");
		if (bag) {
			// Returned, it would pass the focus on to its first filter.
			bag.focus();
			return false;
		}
		return (
			document.querySelector<HTMLElement>(".pane:not(.inbox)") ??
			(document.activeElement === document.body ? null : false)
		);
	};
};
