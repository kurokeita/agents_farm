import { create } from "zustand";

export type AgentEvent =
	| { type: "stage-start" }
	| { type: "stage-end"; outcome: { status: string; summary: string } }
	| { type: "text"; text: string }
	| { type: "message"; role: string; text: string }
	| { type: "thinking"; text: string }
	| { type: "tool-call"; id: string; name: string; input: unknown }
	| { type: "tool-result"; id: string; content: unknown; error: boolean }
	| { type: "activity" };

/** An event and the line of the stream log it was read from. */
export type LoggedEvent = { line: number; event: AgentEvent };
export type LiveEvent = LoggedEvent & { agent: number };

/** A `text` entry is the message in progress. It is always the last one of its stage. */
export type Entry = Exclude<AgentEvent, { type: "activity" }>;

type Transcript = {
	agent: number | undefined;
	status: "loading" | "ready" | "deleted" | "failed";
	entries: Entry[];
	/** By agent, and also for those whose transcript is not open. */
	lastEvents: Record<number, number | null>;
};

export const useTranscript = create<Transcript>(() => ({
	agent: undefined,
	status: "loading",
	entries: [],
	lastEvents: {},
}));

let waiting: LoggedEvent[] = [];
let arrivals: Record<number, number> = {};
let lastLoadedLine = -1;
let load = 0;
let loading = false;
let frame = 0;

function append(entries: Entry[], events: LoggedEvent[]): Entry[] {
	const next = [...entries];
	for (const { event } of events) {
		if (event.type === "activity") continue;
		const last = next.at(-1);
		if (last?.type !== "text" || event.type === "stage-end") {
			next.push(event);
		} else if (event.type === "text") {
			next[next.length - 1] = { type: "text", text: last.text + event.text };
		} else if (event.type === "message" && event.role === "assistant") {
			next[next.length - 1] = event;
		} else {
			next.splice(-1, 0, event);
		}
	}
	return next;
}

function applyWaiting() {
	frame = 0;
	if (loading) return;
	const fresh = waiting.filter((e) => e.line > lastLoadedLine);
	const arrived = arrivals;
	waiting = [];
	arrivals = {};
	useTranscript.setState((s) => ({
		entries:
			s.status === "ready" && fresh.length > 0
				? append(s.entries, fresh)
				: s.entries,
		lastEvents: { ...s.lastEvents, ...arrived },
	}));
}

export function onAgentEvent({ agent, line, event }: LiveEvent) {
	if (agent === useTranscript.getState().agent) waiting.push({ line, event });
	arrivals[agent] = Date.now();
	if (frame === 0) frame = requestAnimationFrame(applyWaiting);
}

/** Also runs again after a gap in the stream: the stream log holds what the page missed. */
export async function loadTranscript() {
	const { agent } = useTranscript.getState();
	if (agent === undefined) return;
	load += 1;
	const thisLoad = load;
	loading = true;
	let next: Partial<Transcript>;
	try {
		const res = await fetch(`/api/agents/${agent}/transcript`);
		if (res.ok) {
			const { events, lastEventAt } = (await res.json()) as {
				events: LoggedEvent[];
				lastEventAt: number | null;
			};
			const { lastEvents } = useTranscript.getState();
			next = {
				status: "ready",
				entries: append([], events),
				lastEvents: { ...lastEvents, [agent]: lastEventAt },
			};
			if (thisLoad === load) {
				lastLoadedLine = events.reduce((max, e) => Math.max(max, e.line), -1);
			}
		} else {
			next = { status: res.status === 410 ? "deleted" : "failed" };
		}
	} catch {
		next = { status: "failed" };
	}
	if (thisLoad !== load) return;
	loading = false;
	useTranscript.setState(next);
	applyWaiting();
}

export function openTranscript(agent: number | undefined) {
	load += 1;
	loading = false;
	waiting = [];
	lastLoadedLine = -1;
	useTranscript.setState({ agent, status: "loading", entries: [] });
	loadTranscript();
}
