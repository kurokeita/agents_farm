import { execFileSync } from "node:child_process";
import {
	mkdirSync,
	mkdtempSync,
	readFileSync,
	rmSync,
	symlinkSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { expect } from "@playwright/test";
import { startHost, stop } from "./processes";

const repo = "acme/widgets";
export const trackerUrl = `https://github.com/${repo}`;
export const issue = {
	number: 7,
	title: "Add a farewell",
	url: `${trackerUrl}/issues/7`,
	body: "Say **goodbye**.\n\n![Mockup](https://example.com/a.png)",
	state: "OPEN",
	stateReason: null,
	labels: { nodes: [{ name: "needs-info" }] },
	assignees: { nodes: [{ login: "me" }] },
	closedByPullRequestsReferences: { nodes: [] },
};

export const pullRequest = `${trackerUrl}/pull/9`;

export function ghCalls(issues: { number: number }[], threads: unknown[] = []) {
	const query = readFileSync("src/github_issues.graphql", "utf8");
	const graphql = (operation: string, options: string[], answer: unknown) => ({
		args: [
			...["api", "graphql", ...options, "-f", "owner=acme"],
			...["-f", "name=widgets", "-f", `operationName=${operation}`],
			...["-f", `query=${query}`],
		],
		stdout: JSON.stringify(answer),
	});
	const page = (repository: unknown) => ({
		data: { viewer: { login: "me" }, repository },
	});
	const none = { totalCount: 0, nodes: [] };
	const unrelated = {
		...{ parent: null, subIssues: none, blockedBy: none, blocking: none },
		duplicateOf: null,
	};
	const reviewThreads = { pageInfo: {}, nodes: threads };
	const auth = `issue list --repo ${repo} --state all --limit 1 --json number`;
	return [
		graphql(
			"Issues",
			["--paginate", "--slurp"],
			[page({ issues: { nodes: issues } })],
		),
		...issues.map((issue) =>
			graphql("OneIssue", ["-F", `number=${issue.number}`], page({ issue })),
		),
		...issues.map(({ number }) =>
			graphql(
				"RelatedIssues",
				["-F", `number=${number}`],
				page({ issue: unrelated }),
			),
		),
		graphql(
			"ReviewThreads",
			["--paginate", "--slurp", "-F", "number=9"],
			[page({ pullRequest: { url: pullRequest, reviewThreads } })],
		),
		{ args: auth.split(" "), stdout: "[]" },
		{ args: ["repo", "view", repo, "--json", "nameWithOwner"], stdout: "{}" },
	];
}

export type Farm = Awaited<ReturnType<typeof startFarm>>;

export async function startFarm(
	scenario: (at: (name: string) => string) => unknown,
	pollIntervalMs = 200,
) {
	const folder = mkdtempSync(join(tmpdir(), "agents_farm-e2e-"));
	const at = (name: string) => join(folder, name);
	const git = (...args: string[]) =>
		execFileSync("git", [
			...["-c", "user.name=t", "-c", "user.email=t@example.com"],
			...args,
		]);
	git("init", "-q", "--bare", "-b", "main", at("remote"));
	git("init", "-q", "-b", "main", at("clone"));
	const inClone = (...args: string[]) => git("-C", at("clone"), ...args);
	inClone("commit", "-q", "--allow-empty", "-m", "first");
	inClone("remote", "add", "origin", `${trackerUrl}.git`);

	mkdirSync(at("bin"));
	for (const fake of ["gh", "az"]) {
		symlinkSync(
			resolve("target/release", `fake_${fake}`),
			join(at("bin"), fake),
		);
	}
	symlinkSync(resolve("fakes/claude"), join(at("bin"), "claude"));
	writeFileSync(at("scenario.json"), JSON.stringify(scenario(at)));
	const host = await startHost("target/release/agents_farm", at("data"), "0", {
		// The folder picker starts here.
		HOME: folder,
		PATH: `${at("bin")}:${process.env.PATH}`,
		AGENTS_FARM_FAKE_SCENARIO: at("scenario.json"),
		AGENTS_FARM_POLL_INTERVAL_MS: `${pollIntervalMs}`,
	});
	const post = (path: string, body: unknown) =>
		fetch(`${host.base}/api/projects${path}`, {
			method: "POST",
			headers: { "content-type": "application/json" },
			body: JSON.stringify(body),
		}).then((r) => r.status);
	return {
		at,
		host,
		post,
		inClone,
		async addProject(settings = {}) {
			const project = {
				...settings,
				name: "Widgets",
				tracker: "github",
				trackerUrl,
				clonePath: at("clone"),
			};
			expect(await post("", project)).toBe(200);
			// The project needs a github.com origin when it is saved, and git a local one from here on.
			inClone("remote", "set-url", "origin", at("remote"));
			inClone("push", "-q", "origin", "main");
		},
		/** A second project on the same tracker, for a repository of its own. */
		async addWebProject() {
			const clonePath = at("web");
			git("clone", "-q", at("clone"), clonePath);
			const setOrigin = ["-C", clonePath, "remote", "set-url", "origin"];
			git(...setOrigin, "https://github.com/acme/web.git");
			const project = { name: "Web", tracker: "github", trackerUrl, clonePath };
			expect(await post("", project)).toBe(200);
			git(...setOrigin, at("remote"));
		},
		async close() {
			await stop(host.child);
			rmSync(folder, { recursive: true, force: true });
		},
	};
}
