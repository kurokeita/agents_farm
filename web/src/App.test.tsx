import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import { useFarm } from "./store";

beforeEach(() => useFarm.setState({ live: false }));

test("shows the reconnecting banner with a retry button while the stream is down", () => {
	const reconnect = vi.fn();
	render(<App reconnect={reconnect} />);
	expect(screen.getByRole("status")).toHaveTextContent("Reconnecting");
	fireEvent.click(screen.getByRole("button", { name: "Retry now" }));
	expect(reconnect).toHaveBeenCalledOnce();
});

test("hides the banner once the stream is live", () => {
	useFarm.setState({ live: true });
	render(<App reconnect={() => {}} />);
	expect(screen.queryByRole("status")).toBeNull();
	expect(screen.getByRole("heading", { name: "agents_farm" })).toBeVisible();
});
