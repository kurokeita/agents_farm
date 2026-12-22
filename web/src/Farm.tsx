import { Button } from "@base-ui/react/button";
import { type CSSProperties, useEffect, useMemo, useRef } from "react";
import { drawFarm } from "./drawFarm";
import {
	BARN,
	plotViews,
	REST_BED,
	type Rect,
	SCENE_WIDTH,
	SHED,
	sceneHeight,
	signAt,
} from "./scene";
import type { Poll } from "./store";

const art = (size: number) => `calc(var(--art) * ${size})`;
const placeAt = ({ x, y, w, h }: Rect): CSSProperties => ({
	left: art(x),
	top: art(y),
	width: art(w),
	height: art(h),
});

export function Farm({
	name,
	poll,
	seedsLabel,
	warehouseLabel,
	onOpen,
}: {
	name: string;
	poll: Poll | undefined;
	seedsLabel: string;
	warehouseLabel: string;
	onOpen: (panel: "seeds" | "warehouse") => void;
}) {
	const canvas = useRef<HTMLCanvasElement>(null);
	const plots = useMemo(() => plotViews(poll), [poll]);
	useEffect(() => {
		if (canvas.current) drawFarm(canvas.current, plots);
	}, [plots]);

	return (
		<div className="world">
			<canvas
				ref={canvas}
				role="img"
				aria-label={`Farm of ${name}`}
				style={{
					aspectRatio: `${SCENE_WIDTH} / ${sceneHeight(plots.length)}`,
				}}
			/>
			<Button
				className="place"
				style={placeAt(BARN)}
				onClick={() => onOpen("warehouse")}
			>
				<span className="name-sign">{warehouseLabel}</span>
			</Button>
			<div className="place" style={placeAt(REST_BED)}>
				<span className="name-sign">Rest bed</span>
			</div>
			<Button
				className="place"
				style={placeAt(SHED)}
				onClick={() => onOpen("seeds")}
			>
				<span className="name-sign">{seedsLabel}</span>
			</Button>
			{plots.map((view, i) => (
				<div
					// biome-ignore lint/suspicious/noArrayIndexKey: a plot is its place in the field
					key={i}
					className="place"
					style={placeAt(signAt(i))}
				>
					<div className="plot-sign" title={view?.title}>
						{view && <b>{view.title}</b>}
						<small>{view ? view.state : "Bare soil"}</small>
					</div>
				</div>
			))}
		</div>
	);
}
