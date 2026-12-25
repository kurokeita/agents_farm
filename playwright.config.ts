import { defineConfig, devices } from "@playwright/test";

const onRelease = ["release.spec.ts", "transcript.spec.ts", "journeys.spec.ts"];

export default defineConfig({
	testDir: "e2e",
	forbidOnly: !!process.env.CI,
	reporter: "list",
	projects: [
		{
			name: "chromium",
			testMatch: onRelease,
			use: devices["Desktop Chrome"],
		},
		{
			name: "firefox",
			testMatch: onRelease,
			use: devices["Desktop Firefox"],
		},
		{
			name: "dev",
			testMatch: "dev-restart.spec.ts",
			use: devices["Desktop Chrome"],
		},
	],
});
