import { expect, test } from "@playwright/test";
import { type Host, startHost, stop } from "./processes";

let host: Host;
test.beforeAll(async () => {
	host = await startHost("target/release/agents_farm");
});
test.afterAll(() => stop(host.child));

test("the release binary serves the page and a live stream", async ({
	page,
}) => {
	const response = await page.goto(host.base);
	expect(response?.headers()["content-security-policy"]).toBe(
		"frame-ancestors 'none'",
	);
	await expect(page.getByRole("dialog", { name: "Add project" })).toBeVisible();
	await expect(page.getByRole("status")).toBeHidden();
});
