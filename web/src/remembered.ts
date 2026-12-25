import { useEffect, useState } from "react";

/** An on/off choice that the browser remembers, off by default. Every open tab can follow it. */
export function useRemembered(key: string, { everyTab = false } = {}) {
	const [on, setOn] = useState(() => {
		try {
			return localStorage.getItem(key) !== null;
		} catch {
			return false; // The browser blocks site data.
		}
	});
	useEffect(() => {
		if (!everyTab) return;
		const follow = (e: StorageEvent) => {
			// Cleared site data has no key.
			if (e.key === key || e.key === null) setOn(e.newValue !== null);
		};
		window.addEventListener("storage", follow);
		return () => window.removeEventListener("storage", follow);
	}, [key, everyTab]);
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
