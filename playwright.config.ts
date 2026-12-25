import { defineConfig, devices } from "@playwright/test";

export default defineConfig({
	testDir: "e2e",
	forbidOnly: !!process.env.CI,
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
