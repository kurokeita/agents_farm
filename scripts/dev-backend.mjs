import { spawn, spawnSync } from "node:child_process";
import { existsSync, watch } from "node:fs";
import { resolve } from "node:path";

// The backend child inherits these. Variables already set in the shell are kept.
if (existsSync(".env")) process.loadEnvFile(".env");
// The backend reads AGENTS_FARM_TRACKER_WRITES from this file again on every use.
process.env.AGENTS_FARM_ENV_FILE ??= resolve(".env");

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
