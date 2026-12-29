// PROTOTYPE, never merge. No stream: the page shows the fake snapshot of `prototype/data.ts`.
// Three variants of the phone layout on the real page, switchable via `?variant=now|tabs|sheets`.
import "@fontsource/press-start-2p";
import "@fontsource/vt323";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./pixel.css";
import { fakeTheFactory, snapshot } from "./prototype/data";
import { useFarm } from "./store";

fakeTheFactory();
useFarm.setState({ ...snapshot, live: true });

addEventListener("popstate", () =>
	useFarm.setState({ path: location.pathname, paneTab: "overview" }),
);

createRoot(document.getElementById("root") as HTMLElement).render(
	<StrictMode>
		<App reconnect={() => {}} />
	</StrictMode>,
);
