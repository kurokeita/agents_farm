import { Button } from "@base-ui/react/button";
import { useFarm } from "./store";

export function App({ reconnect }: { reconnect: () => void }) {
	const live = useFarm((s) => s.live);
	const projects = useFarm((s) => s.farm.projects);
	return (
		<main className="farm">
			<h1>agents_farm</h1>
			{!live && (
				<div className="banner" role="status">
					Reconnecting to the factory…
					<Button className="pixel-button" onClick={reconnect}>
						Retry now
					</Button>
				</div>
			)}
			{projects.length === 0 && <p>No projects yet.</p>}
		</main>
	);
}
