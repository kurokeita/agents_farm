import { existsSync } from "node:fs";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

if (existsSync(".env")) process.loadEnvFile(".env");

const backend = `http://127.0.0.1:${process.env.AGENTS_FARM_PORT ?? 4510}`;

export default defineConfig({
	root: "web",
	plugins: [react()],
	build: { outDir: "dist", emptyOutDir: true },
	server: {
		port: Number(process.env.AGENTS_FARM_VITE_PORT ?? 5173),
		strictPort: true,
		proxy: { "/api": backend },
	},
	test: {
		environment: "jsdom",
		setupFiles: ["./src/test-setup.ts"],
	},
});
