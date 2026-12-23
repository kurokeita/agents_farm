import { spawn } from "node:child_process";

// Each script runs in its own process group, so stopping it also stops what pnpm started under it.
const children = ["dev:backend", "dev"].map((script) =>
	spawn("pnpm", [script], { stdio: "inherit", detached: true }),
);

function stop(code) {
	for (const child of children) {
		try {
			process.kill(-child.pid);
		} catch {
			// Already gone.
		}
	}
	process.exit(code);
}

for (const child of children) child.once("exit", (code) => stop(code ?? 1));
// SIGHUP: a closed terminal window.
for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) {
	process.on(signal, () => stop(0));
}
