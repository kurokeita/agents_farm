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
	await page.goto(host.base);
	await expect(page.getByRole("dialog", { name: "Add project" })).toBeVisible();
	await expect(page.getByRole("status")).toBeHidden();
});
