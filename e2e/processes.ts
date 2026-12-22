import { type ChildProcess, spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";

export type Host = { child: ChildProcess; base: string; port: string };

export function startHost(
	binary: string,
	dataDir = mkdtempSync(join(tmpdir(), "agents_farm-e2e-")),
	port = "0",
	env: NodeJS.ProcessEnv = {},
): Promise<Host> {
	const child = spawn(binary, {
		env: {
			...process.env,
			AGENTS_FARM_DATA_DIR: dataDir,
			AGENTS_FARM_PORT: port,
			...env,
		},
		stdio: ["ignore", "pipe", "inherit"],
	});
	return new Promise((resolve, reject) => {
		child.once("exit", (code) => reject(new Error(`host exited: ${code}`)));
		child.stdout?.once("data", (chunk: Buffer) => {
			const base = chunk.toString().trim().replace("listening on ", "");
			resolve({ child, base, port: new URL(base).port });
		});
	});
}

export function stop(child: ChildProcess): Promise<void> {
	if (child.exitCode !== null || child.signalCode !== null) {
		return Promise.resolve();
	}
	return new Promise((resolve) => {
		child.once("exit", () => resolve());
		child.kill();
	});
}

export function freePort(): Promise<string> {
	return new Promise((resolve) => {
		const server = createServer().listen(0, "127.0.0.1", () => {
			const { port } = server.address() as { port: number };
			server.close(() => resolve(String(port)));
		});
	});
}
