import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { openStream } from "./stream";

class FakeSource {
	static all: FakeSource[] = [];
	listeners = new Map<string, (e: MessageEvent) => void>();
	onerror: (() => void) | null = null;
	closed = false;
	constructor(public url: string) {
		FakeSource.all.push(this);
	}
	addEventListener(name: string, fn: (e: MessageEvent) => void) {
		this.listeners.set(name, fn);
	}
	emit(name: string, data = "") {
		this.listeners.get(name)?.(new MessageEvent(name, { data }));
	}
	close() {
		this.closed = true;
	}
}

const snapshot =
	'{"farm":{"projects":[],"polls":{},"farmhands":{"limit":12,"busy":[]}},"inbox":[]}';

const quiet = {
	onSnapshot: () => {},
	onLive: () => {},
	onAgentEvent: () => {},
	onGap: () => {},
};

beforeEach(() => {
	FakeSource.all = [];
	vi.useFakeTimers();
	vi.stubGlobal("EventSource", FakeSource);
});
afterEach(() => {
	vi.useRealTimers();
	vi.unstubAllGlobals();
});

test("snapshot marks the stream live and hands over the farm", () => {
	const live = vi.fn();
	const onSnapshot = vi.fn();
	openStream({ ...quiet, onSnapshot, onLive: live });
	FakeSource.all[0].emit("snapshot", snapshot);
	expect(onSnapshot).toHaveBeenCalledWith({
		farm: { projects: [], polls: {}, farmhands: { limit: 12, busy: [] } },
		inbox: [],
	});
	expect(live).toHaveBeenLastCalledWith(true);
});

test("30 seconds without an event or heartbeat opens a fresh stream", () => {
	const live = vi.fn();
	openStream({ ...quiet, onLive: live });
	const first = FakeSource.all[0];
	first.emit("snapshot", snapshot);
	vi.advanceTimersByTime(20_000);
	first.emit("heartbeat");
	vi.advanceTimersByTime(29_000);
	expect(FakeSource.all).toHaveLength(1);
	vi.advanceTimersByTime(1_000);
	expect(live).toHaveBeenLastCalledWith(false);
	expect(first.closed).toBe(true);
	expect(FakeSource.all).toHaveLength(2);
});

test("a stream error closes the old stream and opens a fresh one", () => {
	const live = vi.fn();
	openStream({ ...quiet, onLive: live });
	const first = FakeSource.all[0];
	first.emit("snapshot", snapshot);
	first.onerror?.();
	expect(first.closed).toBe(true);
	expect(live).toHaveBeenLastCalledWith(false);
	vi.advanceTimersByTime(1_000);
	expect(FakeSource.all).toHaveLength(2);
	FakeSource.all[1].emit("snapshot", snapshot);
	expect(live).toHaveBeenLastCalledWith(true);
});

test("agent events pass through, and every connect or lag reports a gap", () => {
	const onAgentEvent = vi.fn();
	const onGap = vi.fn();
	openStream({ ...quiet, onAgentEvent, onGap });
	const source = FakeSource.all[0];
	source.emit("open");
	const event = { agent: 5, line: 1, event: { type: "activity" } };
	source.emit("agent", JSON.stringify(event));
	expect(onAgentEvent).toHaveBeenCalledWith(event);
	expect(onGap).toHaveBeenCalledTimes(1);
	source.emit("missed");
	expect(onGap).toHaveBeenCalledTimes(2);
});

test("reconnect now skips the wait", () => {
	const stream = openStream(quiet);
	FakeSource.all[0].onerror?.();
	stream.reconnect();
	expect(FakeSource.all).toHaveLength(2);
	vi.advanceTimersByTime(1_000);
	expect(FakeSource.all).toHaveLength(2);
});
