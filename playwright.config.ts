import { defineConfig, devices } from "@playwright/test";

export default defineConfig({
	testDir: "e2e",
	forbidOnly: !!process.env.CI,
	// Each worker's browsers hold about 0.7 GB, which pushes a gate on a busy machine into swap.
	workers: process.env.CI ? undefined : 1,
	reporter: "list",
	projects: [
		{
			name: "chromium",
			testIgnore: "dev-restart.spec.ts",
			use: devices["Desktop Chrome"],
		},
		{
			name: "firefox",
			testIgnore: "dev-restart.spec.ts",
			use: devices["Desktop Firefox"],
		},
		{
			name: "dev",
			testMatch: "dev-restart.spec.ts",
			use: devices["Desktop Chrome"],
		},
	],
});
