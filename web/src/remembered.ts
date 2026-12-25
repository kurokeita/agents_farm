import { useState } from "react";

/** An on/off choice that the browser remembers, off by default. */
export function useRemembered(key: string) {
	const [on, setOn] = useState(() => {
		try {
			return localStorage.getItem(key) !== null;
		} catch {
			return false; // The browser blocks site data.
		}
	});
	const remember = (on: boolean) => {
		setOn(on);
		try {
			if (on) localStorage.setItem(key, "true");
			else localStorage.removeItem(key);
		} catch {
			// The browser blocks site data, so the choice lasts until a reload.
		}
	};
	return [on, remember] as const;
}
