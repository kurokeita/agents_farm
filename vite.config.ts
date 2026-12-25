import { existsSync } from "node:fs";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

if (existsSync(".env")) process.loadEnvFile(".env");

const backend = `http://127.0.0.1:${process.env.AGENTS_FARM_PORT ?? 4510}`;
const vitePort = Number(process.env.AGENTS_FARM_VITE_PORT ?? 5173);

export default defineConfig({
	root: "web",
	// Vite allows one dev server per cache folder, so each port gets its own.
	cacheDir: `../node_modules/.vite/${vitePort}`,
	plugins: [react()],
	// The page loads from localhost, so one chunk of mostly libraries costs little.
	build: { chunkSizeWarningLimit: 700 },
	server: {
		port: vitePort,
		strictPort: true,
		proxy: { "/api": backend },
	},
	test: {
		environment: "jsdom",
		setupFiles: ["./src/test-setup.ts"],
		restoreMocks: true,
		unstubGlobals: true,
	},
});
