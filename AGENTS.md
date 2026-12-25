# agents_farm

A single-user, localhost Rust factory that polls Azure DevOps and GitHub work items, shows them on a per-project board, and runs Claude agents through a staged delivery pipeline.

The locked v1 spec is `docs/spec.md`. Build tickets hang off tracking issue #35.

## Build, run and test

Rust backend in `src/`, TypeScript and React frontend in `web/`, one `package.json` and one `Cargo.toml` at the root. The frontend uses pnpm, never npm. Run `pnpm install` once.

- **Gate:** `./gate.sh`. It runs the format check (`cargo fmt --check`, `biome ci`), lint with warnings as errors (`cargo clippy -D warnings`, `biome ci`), the type check (`tsc` over `web/src`, `e2e` and the configs), backend tests, frontend tests, the frontend build, the release build and the Playwright suite. CI runs the same script on every pull request, on macOS and Linux. Run the gate before you finish.
- **Release:** `pnpm build`, then `cargo build --release`. The binary at `target/release/agents_farm` embeds `web/dist` and serves the page, the API and the event stream (`/api/events`) on one port. The release build fails if `web/dist` is missing.
- **Development:** `pnpm dev:all` runs both of the next two together, and the dev scripts read `.env` (copy `.env.example`). `pnpm dev:backend` (rebuilds on save and restarts only on a good build) and `pnpm dev` (Vite with hot reload, which proxies `/api` to the backend). Open the Vite port, never the backend port.
- **Environment overrides:** `AGENTS_FARM_DATA_DIR` (default `~/.agents_farm`), `AGENTS_FARM_PORT` (default 4510, also the Vite proxy target, 0 picks a free port), `AGENTS_FARM_POLL_INTERVAL_MS` (default 60000), `AGENTS_FARM_HEARTBEAT_MS` (default 15000), `AGENTS_FARM_GRACE_MS` (default 10000, how long Pause and Stop wait before a kill, and how long the app gets to end after a teardown), `AGENTS_FARM_VITE_PORT` (default 5173). `AGENTS_FARM_TRACKER_WRITES=off` stops every tracker write. In development the backend reads it from `.env` on every use, with no restart; the released binary reads it from its own environment, or live from the file that `AGENTS_FARM_ENV_FILE` names. Set your own data folder and ports when you run the backend in a worktree, so you never open the released factory's SQLite file.
- **Fakes:** `fakes/gh`, `fakes/az` and `fakes/claude` replay a scenario file. Each script's header says how. `fakes/fixtures/claude-triage.jsonl` is a real CLI run in a throwaway repository, with account and machine data stripped and a made-up `skills` list: only the skills that the stages need, since a stage without its skill pauses the run. `fakes/fixtures/azure-poll.json` is recorded from the scratch Azure DevOps project, with names, addresses and ids replaced. This repository is public, so strip the `init` lists, hook output, rate limits, signatures and home paths from every new recording.
- **Browser suite:** `e2e/`. Chromium and Firefox load the page from the release binary; the `dev` project restarts the backend behind the Vite proxy.

## Agent skills

### Implementing work

When the user asks you to start implementing an issue, always load the `work-pipeline` skill before the first edit, even when the user does not name it.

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
- Commit only through the `git-commit` skill in `.agents/skills/git-commit`. Never add attribution lines to a commit or pull request.
