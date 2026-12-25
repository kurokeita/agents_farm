import "@fontsource/press-start-2p";
import "@fontsource/vt323";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./pixel.css";
import { useFarm } from "./store";
import { openStream } from "./stream";
import { loadTranscript, onAgentEvent } from "./transcript";

const stream = openStream({
	onSnapshot: (snapshot) => useFarm.setState(snapshot),
	onLive: (live) => useFarm.setState({ live }),
	onAgentEvent,
	onGap: loadTranscript,
});

addEventListener("popstate", () =>
	useFarm.setState({ path: location.pathname, paneTab: "overview" }),
);

createRoot(document.getElementById("root") as HTMLElement).render(
	<StrictMode>
		<App reconnect={stream.reconnect} />
	</StrictMode>,
);
