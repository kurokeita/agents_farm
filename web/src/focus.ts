import type { RefObject } from "react";

/** An element that goes away with the focus in it, or in a menu it opened, gives the focus to its panel. */
export const passFocusOn = (element: HTMLElement | null) => () => {
	if (
		element?.contains(document.activeElement) ||
		element?.querySelector("[data-popup-open]")
	)
		element.closest<HTMLElement>("[tabindex]")?.focus();
};

/**
 * For the `finalFocus` of a dialog whose button can go away while it is open: then the detail pane.
 * With no pane either, a focus that has moved on already stays there.
 */
export const triggerOrPane = (trigger: RefObject<HTMLElement | null>) => () =>
	trigger.current ??
	document.querySelector<HTMLElement>(".pane:not(.inbox)") ??
	(document.activeElement === document.body ? null : false);
