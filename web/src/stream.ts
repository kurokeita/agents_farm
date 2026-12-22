import type { Snapshot } from "./store";
import type { LiveEvent } from "./transcript";

const SILENCE_MS = 30_000;
const RETRY_MS = 1_000;

type Handlers = {
	onSnapshot: (snapshot: Snapshot) => void;
	onLive: (live: boolean) => void;
	onAgentEvent: (event: LiveEvent) => void;
	/** Agent events may have been missed: at every connect, or when the page read too slowly. */
	onGap: () => void;
};

// EventSource does not reconnect by itself through the Vite proxy after a backend
// restart, so every error and every 30 s of silence gets a fresh stream.
export function openStream({
	onSnapshot,
	onLive,
	onAgentEvent,
	onGap,
}: Handlers) {
	let source: EventSource | undefined;
	let timer: ReturnType<typeof setTimeout> | undefined;

	const reconnectAfter = (ms: number) => {
		clearTimeout(timer);
		timer = setTimeout(() => {
			onLive(false);
			reconnect();
		}, ms);
	};
	function reconnect() {
		source?.close();
		source = new EventSource("/api/events");
		reconnectAfter(SILENCE_MS);
		source.addEventListener("snapshot", (e) => {
			onSnapshot(JSON.parse(e.data));
			onLive(true);
			reconnectAfter(SILENCE_MS);
		});
		source.addEventListener("heartbeat", () => reconnectAfter(SILENCE_MS));
		source.addEventListener("agent", (e) => {
			onAgentEvent(JSON.parse(e.data));
			reconnectAfter(SILENCE_MS);
		});
		source.addEventListener("missed", onGap);
		source.addEventListener("open", onGap);
		source.onerror = () => {
			source?.close();
			onLive(false);
			reconnectAfter(RETRY_MS);
		};
	}

	reconnect();
	return { reconnect };
}
