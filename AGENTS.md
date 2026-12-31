# agents_farm

A single-user, localhost Rust factory that polls Azure DevOps and GitHub work items, shows them on a per-project board, and runs Claude agents through a staged delivery pipeline.

The locked v1 spec is `docs/spec.md`. Build tickets hang off tracking issue #35.

## Build, run and test

Rust backend in `src/`, TypeScript and React frontend in `web/`, one `package.json` and one `Cargo.toml` at the root. The frontend uses pnpm, never npm. Run `pnpm bootstrap` once.

- **Gate:** `./gate.sh`. It runs the format check (`cargo fmt --check`, `biome ci`), lint with warnings as errors (`cargo clippy -D warnings`, `biome ci`), the type check (`tsc` over `web/src`, `e2e` and the configs), backend tests, frontend tests, the frontend build, the release build and the Playwright suite. CI runs the same script on every pull request, on macOS and Linux. Run the gate before you finish.
- **Release:** `pnpm build:release`, which runs `pnpm build`, then `cargo build --release --locked`. The binary at `target/release/agents_farm` embeds `web/dist` and serves the page, the API and the event stream (`/api/events`) on one port. The release build fails if `web/dist` is missing.
- **Cut a release:** raise the version in `Cargo.toml` and `Cargo.lock` through a pull request, push the tag `v<version>` on `main`, wait for the `release` workflow, then publish the draft release that it made on GitHub. Publishing starts the `homebrew` workflow, which pushes the formula to the tap `kurokeita/homebrew-brew`. It needs the secret `HOMEBREW_TAP_TOKEN` in this repository: a token that can write the contents of the tap. An agent cuts a release only through the `release` skill, which asks the dev before it pushes the tag and before it publishes.
- **Development:** `pnpm dev:all` runs both of the next two together, and the dev scripts read `.env` (copy `.env.example`). `pnpm dev:backend` (rebuilds on save and restarts only on a good build) and `pnpm dev` (Vite with hot reload, which proxies `/api` to the backend). Open the Vite port, never the backend port.
- **Environment overrides:** `AGENTS_FARM_DATA_DIR` (default `~/.agents_farm`), `AGENTS_FARM_PORT` (default 4510, also the Vite proxy target, 0 picks a free port), `AGENTS_FARM_POLL_INTERVAL_MS` (default 60000), `AGENTS_FARM_HEARTBEAT_MS` (default 15000), `AGENTS_FARM_GRACE_MS` (default 10000, how long Pause and Stop wait before a kill, and how long the app gets to end after a teardown), `AGENTS_FARM_TRACKER_TIMEOUT_MS` (default 60000, how long a `gh` or `az` call gets to answer before a kill), `AGENTS_FARM_GIT_TIMEOUT_MS` (default 300000, the same for a `git` command that talks to a remote), `AGENTS_FARM_VITE_PORT` (default 5173), `AGENTS_FARM_MAX_FARMHANDS` (default 24, the highest farmhand limit that the Farmhands pane takes). `AGENTS_FARM_TRACKER_WRITES=off` stops every tracker write. In development the backend reads it from `.env` on every use, with no restart; the released binary reads it from its own environment, or live from the file that `AGENTS_FARM_ENV_FILE` names. Set your own data folder and ports when you run the backend in a worktree, so you never open the released factory's SQLite file.
- **Fakes:** `fakes/gh.rs`, `fakes/az.rs`, `fakes/claude.rs` and `fakes/curl` replay a scenario file. Each file's header says how. The first three are compiled to the binaries `fake_gh`, `fake_az` and `fake_claude` beside `agents_farm`, since a start of `node` for each of their thousands of calls made up half of the backend tests' time. `fakes/fixtures/claude-triage.jsonl` is a real CLI run in a throwaway repository, with account and machine data stripped and a made-up `skills` list: only the skills that the stages need, since a stage without its skill pauses the run. `fakes/fixtures/azure-poll.json` is recorded from the scratch Azure DevOps project, with names, addresses and ids replaced. This repository is public, so record again only with the refresh below, which strips and checks each recording.
- **Browser suite:** `e2e/`. Chromium and Firefox load the page from the release binary; the `dev` project restarts the backend behind the Vite proxy.

### Live suite

Only the dev runs it. An agent never does, unless the dev asks for it: it uses the dev's logins, costs tokens and writes to trackers. It is outside the gate and CI, which only compile it.

- **Suite:** `AGENTS_FARM_LIVE=1 pnpm live` runs the ignored tests in the `live` modules of `src/` against the real `claude`, `gh` and `az`. Add a part of a name to run fewer, for example `pnpm live poll::live`. Each case takes back what it writes. "LEFT BEHIND" in the output names what one could not take back. Facts about Linux need a run on Linux.
- **Refresh:** `AGENTS_FARM_LIVE=1 pnpm live:refresh` records the three files in `fakes/fixtures` again. Each recording is stripped, written to `target/live` and checked. It replaces its fixture only when no home path, email address, other organization or private name is left. Read the diff, then run the gate.
- **A fact that a case confirms** loses its **Unverified** mark in `docs/spec.md`, with the CLI version that the suite printed. Take names and addresses out of the output before you paste it anywhere.

Set up once, with the places in `.env` (see `.env.example`):

1. Log in with `gh auth login` and `az login`, install the extension with `az extension add --name azure-devops`, and log in to `claude`. The plugin `mattpocock-skills` has to be on for every folder.
2. In this repository, a standing open issue: unassigned, with the label `ready-for-agent`. A standing draft pull request whose description says `Fixes #<issue>`, with an unresolved review thread on a file. Never merge, publish or close either.
3. A scratch Azure DevOps project with the Scrum process, a repo named after the project, and a current iteration for its default team. It needs an unassigned work item in the state New with the tag `ready-for-agent`, one assigned to you, one with a Markdown description, one with a linked draft pull request that has an active review thread on a file, and a completed pull request whose branch is deleted. The refresh reads the area `Greenhouse` in `Sprint 1`, and needs the 12 work items and 2 active pull requests of the committed fixture there.

## Agent skills

### Implementing work

When the user asks you to start implementing an issue, always load the `work-pipeline` skill before the first edit, even when the user does not name it.

Always claim the issue before the first edit: `gh issue edit <issue> --add-assignee @me`. This holds with or without the pipeline. An agent of a factory run skips it, since the factory claims the work item at the start of the run.

Exception: when your prompt says that you are an agent of a factory run, never load `work-pipeline`. The factory runs those stages itself, so do only your own.

### Verifying before a pull request

Always run the `verify` skill on the final state of the branch before you create a pull request, and fix what it breaks first. Only a branch that changes nothing but docs or tests skips it. An agent of a factory run leaves it to the factory's own stages.

### Issue tracker

Issues live in GitHub Issues on kurokeita/agents_farm, through the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

The five default triage labels, unchanged. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

## Agent setup

- `.agents/` is the source of truth for skills, agents and commands. `.agents/hooks/agent-setup.sh` symlinks them into `.claude/` at session start; the symlinks are not committed.
- Commit only through the `git-commit` skill in `.agents/skills/git-commit`.
