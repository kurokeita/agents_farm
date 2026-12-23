import { type ChildProcess, spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { freePort, startHost, stop } from "./processes";

const backendBinary = "target/debug/agents_farm";

test("the stream recovers through the Vite proxy after a backend restart", async ({
	page,
}) => {
	const dataDir = mkdtempSync(join(tmpdir(), "agents_farm-dev-"));
	let backend = await startHost(backendBinary, dataDir);
	const vitePort = await freePort();
	const vite: ChildProcess = spawn("node_modules/.bin/vite", {
		env: {
			...process.env,
			AGENTS_FARM_PORT: backend.port,
			AGENTS_FARM_VITE_PORT: vitePort,
		},
		stdio: "ignore",
	});
	try {
		await expect
			.poll(() =>
				fetch(`http://localhost:${vitePort}/`).then(
					(r) => r.status,
					() => 0,
				),
			)
			.toBe(200);
		await page.clock.install();
		await page.goto(`http://localhost:${vitePort}/`);
		// The first-project dialog is modal and stays open, so the banner is behind it.
		const banner = page.getByRole("status", { includeHidden: true });
		await expect(
			page.getByRole("dialog", { name: "Add project" }),
		).toBeVisible();
		await expect(banner).toBeHidden();

		await stop(backend.child);
		// The Vite proxy keeps the page's stream open after the backend dies, so only the 30 s watchdog notices.
		await page.clock.fastForward(30_000);
		await expect(banner).toContainText("Reconnecting");

		backend = await startHost(backendBinary, dataDir, backend.port);
		await expect(banner).toBeHidden({ timeout: 10_000 });
	} finally {
		await stop(backend.child);
		await stop(vite);
		rmSync(join("node_modules/.vite", vitePort), {
			recursive: true,
			force: true,
		});
	}
});
