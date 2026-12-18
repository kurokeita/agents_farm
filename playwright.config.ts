import { defineConfig, devices } from "@playwright/test";

export default defineConfig({
	testDir: "e2e",
	forbidOnly: !!process.env.CI,
	reporter: "list",
	projects: [
		{
			name: "chromium",
			testMatch: "release.spec.ts",
			use: devices["Desktop Chrome"],
		},
		{
			name: "firefox",
			testMatch: "release.spec.ts",
			use: devices["Desktop Firefox"],
		},
		{
			name: "dev",
			testMatch: "dev-restart.spec.ts",
			use: devices["Desktop Chrome"],
		},
	],
});
