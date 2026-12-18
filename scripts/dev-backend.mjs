import { spawn, spawnSync } from "node:child_process";
import { watch } from "node:fs";

const SETTLE_MS = 500;
const binary = "target/debug/agents_farm";
let backend;
let timer;

function buildAndRestart() {
	console.log("[dev-backend] building");
	if (spawnSync("cargo", ["build"], { stdio: "inherit" }).status !== 0) {
		console.log("[dev-backend] build failed, the running backend stays up");
		return;
	}
	const start = () => {
		backend = spawn(binary, { stdio: "inherit" });
	};
	if (backend && backend.exitCode === null && backend.signalCode === null) {
		backend.once("exit", start);
		backend.kill();
	} else {
		start();
	}
}

function changed() {
	clearTimeout(timer);
	timer = setTimeout(buildAndRestart, SETTLE_MS);
}

for (const path of ["src", "build.rs", "Cargo.toml"]) {
	watch(path, { recursive: true }, changed);
}
process.on("SIGINT", () => {
	backend?.kill();
	process.exit(0);
});
buildAndRestart();
