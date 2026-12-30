import { Button } from "@base-ui/react/button";
import {
	type CSSProperties,
	useEffect,
	useLayoutEffect,
	useMemo,
	useRef,
	useState,
	useSyncExternalStore,
} from "react";
import { drawFarm } from "./drawFarm";
import { drawFarmhands } from "./drawFarmhands";
import { freeFarmhands, nextScene, plotPhases, type Scene } from "./farmhands";
import { Meters } from "./prototype/Meters";
import {
	BARN,
	isPaused,
	marketAt,
	type PlotView,
	plotViews,
	plotWithSignAt,
	type Rect,
	restBedAt,
	SCENE_WIDTH,
	sceneHeight,
	shedAt,
} from "./scene";
import { type Farmhands, type Poll, useFarm } from "./store";

const REDUCED_MOTION = "(prefers-reduced-motion: reduce)";
function onMotionChange(changed: () => void) {
	const query = matchMedia(REDUCED_MOTION);
	query.addEventListener("change", changed);
	return () => query.removeEventListener("change", changed);
}
const clock = () => performance.now() / 1000;

const art = (size: number) => `calc(var(--art) * ${size})`;
const placeAt = ({ x, y, w, h }: Rect): CSSProperties => ({
	left: art(x),
	top: art(y),
	width: art(w),
	height: art(h),
});

export function Farm({
	project,
	name,
	poll,
	farmhands,
	seedsLabel,
	warehouseLabel,
	marketLabel,
	onOpen,
	onOpenItem,
}: {
	project: number;
	name: string;
	poll: Poll | undefined;
	farmhands: Farmhands;
	seedsLabel: string;
	warehouseLabel: string;
	marketLabel: string;
	onOpen: (panel: "seeds" | "warehouse" | "market") => void;
	onOpenItem: (number: number) => void;
}) {
	const { limit } = farmhands;
	const inbox = useFarm((s) => s.inbox);
	const canvas = useRef<HTMLCanvasElement>(null);
	const farmhandCanvas = useRef<HTMLCanvasElement>(null);
	const scene = useRef<Scene | null>(null);
	// Joined to one string, so a frame that changes no plot renders nothing.
	const [joinedPhases, setJoinedPhases] = useState("");
	const still = useSyncExternalStore(
		onMotionChange,
		() => matchMedia(REDUCED_MOTION).matches,
	);
	const phases = useMemo(
		() => (still ? [] : joinedPhases.split(",")),
		[joinedPhases, still],
	);
	const plots = useMemo(() => {
		const waitingOnDev = inbox
			.filter((of) => of.project === project)
			.map((of) => of.workItem);
		const views: (PlotView | undefined)[] = plotViews(poll, waitingOnDev);
		while (views.length < phases.length) views.push(null);
		return views.map((view, i) => {
			if (phases[i] === "unbuilt" || phases[i] === "gone") return undefined;
			return phases[i] === "unplanted" ? null : view;
		});
	}, [poll, phases, inbox, project]);
	const height = sceneHeight(plots.length, limit);

	useEffect(() => {
		if (canvas.current) drawFarm(canvas.current, plots, limit);
	}, [plots, limit]);

	// Before the paint, so a plot that is still to be built or destroyed does not blink.
	// biome-ignore lint/correctness/useExhaustiveDependencies: a farmhand done with one plot goes on to one that waits
	useLayoutEffect(() => {
		const now = still ? 0 : clock();
		const plots = poll?.plots ?? [];
		const paused = plots.map((n) => n !== null && isPaused(poll, n));
		const fromMarket = (poll?.workItems ?? [])
			.filter((w) => w.state === "ready-for-merge" && w.owner !== "mine")
			.map((w) => w.number);
		const farm = { ...farmhands, project, plots, paused, fromMarket };
		scene.current = nextScene(scene.current, farm, now, still);
		setJoinedPhases(plotPhases(scene.current, now).join());
		if (still && farmhandCanvas.current) {
			drawFarmhands(farmhandCanvas.current, scene.current, limit, now);
		}
	}, [farmhands, limit, project, poll, still, joinedPhases]);

	useEffect(() => {
		if (still) return;
		let frame = requestAnimationFrame(function draw() {
			const now = clock();
			if (farmhandCanvas.current && scene.current) {
				drawFarmhands(farmhandCanvas.current, scene.current, limit, now);
				setJoinedPhases(plotPhases(scene.current, now).join());
			}
			frame = requestAnimationFrame(draw);
		});
		return () => cancelAnimationFrame(frame);
	}, [limit, still]);

	return (
		<div className="world">
			<canvas
				ref={canvas}
				role="img"
				aria-label={`Farm of ${name}`}
				style={{ aspectRatio: `${SCENE_WIDTH} / ${height}` }}
			/>
			<Button
				className="place"
				style={placeAt(BARN)}
				onClick={() => onOpen("warehouse")}
			>
				<span className="name-sign">{warehouseLabel}</span>
			</Button>
			<Meters place="farm" />
			<div className="place" style={placeAt(restBedAt(limit))}>
				<span className="name-sign">
					{`Rest bed · ${freeFarmhands(farmhands).length} of ${limit}`}
				</span>
			</div>
			<Button
				className="place"
				style={placeAt(shedAt(limit))}
				onClick={() => onOpen("seeds")}
			>
				<span className="name-sign">{seedsLabel}</span>
			</Button>
			<Button
				className="place"
				style={placeAt(marketAt(limit))}
				onClick={() => onOpen("market")}
			>
				<span className="name-sign">{marketLabel}</span>
			</Button>
			{plots.map((view, i) => {
				const number = poll?.plots[i];
				return (phases[i] ?? "shown") !== "shown" ? null : (
					<Button
						// biome-ignore lint/suspicious/noArrayIndexKey: a plot is its place in the field
						key={i}
						className="place"
						style={placeAt(plotWithSignAt(i))}
						disabled={!view || !number}
						onClick={() => number && onOpenItem(number)}
					>
						<span
							className={view?.waitingOnDev ? "plot-sign warn" : "plot-sign"}
							title={view?.title}
						>
							{view && <b>{view.title}</b>}
							<small>{view ? view.state : "Bare soil"}</small>
						</span>
					</Button>
				);
			})}
			<canvas
				ref={farmhandCanvas}
				className="farmhands"
				width={SCENE_WIDTH}
				height={height}
			/>
		</div>
	);
}
