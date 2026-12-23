/** An element that goes away with the focused button in it gives the focus to its panel. */
export const passFocusOn = (element: HTMLElement | null) => () => {
	if (element?.contains(document.activeElement))
		element.closest<HTMLElement>("[tabindex]")?.focus();
};
