import { type MouseEvent, useEffect, useMemo, useRef } from "react";
import { drawFarm } from "./drawFarm";
import {
	buildingAt,
	plotViews,
	SCALE,
	SCENE_WIDTH,
	sceneHeight,
} from "./scene";
import type { Poll } from "./store";

function buildingUnder(e: MouseEvent<HTMLCanvasElement>) {
	const box = e.currentTarget.getBoundingClientRect();
	const artPixels = SCENE_WIDTH / box.width;
	return buildingAt(
		(e.clientX - box.left) * artPixels,
		(e.clientY - box.top) * artPixels,
	);
}

export function Farm({
	name,
	poll,
	onOpen,
}: {
	name: string;
	poll: Poll | undefined;
	onOpen: (panel: "seeds" | "warehouse") => void;
}) {
	const canvas = useRef<HTMLCanvasElement>(null);
	const plots = useMemo(() => plotViews(poll), [poll]);
	useEffect(() => {
		if (canvas.current) drawFarm(canvas.current, plots);
	}, [plots]);

	return (
		<canvas
			ref={canvas}
			className="scene"
			role="img"
			aria-label={`Farm of ${name}`}
			style={{
				width: SCENE_WIDTH * SCALE,
				aspectRatio: `${SCENE_WIDTH} / ${sceneHeight(plots.length)}`,
			}}
			onMouseMove={(e) => {
				e.currentTarget.style.cursor = buildingUnder(e) ? "pointer" : "";
			}}
			onClick={(e) => {
				const building = buildingUnder(e);
				if (building) onOpen(building);
			}}
		/>
	);
}
