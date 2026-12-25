// Runs the live cases whose name holds the first argument, or every one. AGENTS.md says what to set
// up first. The names of the fixture refreshes begin with `live::refresh_`.
import { spawn, spawnSync } from "node:child_process";
import { resolve } from "node:path";
import { createInterface } from "node:readline";

// So a switch of the tracker writes in the file counts during the run too.
process.env.AGENTS_FARM_ENV_FILE ??= resolve(".env");

const filter = process.argv[2] ?? "live::";
const refreshes = filter.includes("refresh_");
console.log(
	refreshes
		? `The refresh records the files in fakes/fixtures again. It reads this repository's issues and the
scratch Azure DevOps project, and starts one Claude agent in a throwaway repository, which costs
tokens. It writes to no tracker.`
		: `The live suite runs the real claude, gh and az on your logins. It starts about 16 Claude agents
in throwaway repositories, which costs tokens. It writes to the standing test issue and to the
scratch Azure DevOps project, and takes each write back.`,
);
if (process.env.AGENTS_FARM_LIVE !== "1") {
	console.error("Refused: set AGENTS_FARM_LIVE=1 to agree to that.");
	process.exit(1);
}

const output = (program, ...args) =>
	spawnSync(program, args, { encoding: "utf8" }).stdout?.trim() ?? "";
const az = JSON.parse(output("az", "version", "-o", "json") || "{}");
console.log(`claude: ${output("claude", "--version") || "missing"}
gh: ${output("gh", "--version").split("\n")[0] || "missing"}
az: ${az["azure-cli"] ?? "missing"}
azure-devops extension: ${az.extensions?.["azure-devops"] ?? "missing"}`);

const skip = refreshes ? [] : ["--skip", "live::refresh_"];
const cases = ["--ignored", "--nocapture", "--test-threads=1", ...skip];
const child = spawn(
	"cargo",
	["test", "--bin", "agents_farm", filter, "--", ...cases],
	{ stdio: ["inherit", "pipe", "inherit"] },
);
const notes = [];
let tokens = 0;
createInterface({ input: child.stdout }).on("line", (line) => {
	console.log(line);
	if (/SKIPPED: |FINDING: /.test(line)) notes.push(line);
	tokens += Number(line.match(/tokens: (\d+)/)?.[1] ?? 0);
});
child.on("close", (code) => {
	console.log("\nFindings and skipped parts:");
	for (const line of notes) console.log(line);
	console.log(
		`Total tokens: ${tokens}, without those of agents that a case killed.`,
	);
	if (refreshes) console.log("Read the diff, then run ./gate.sh.");
	process.exit(code ?? 1);
});
