---
name: verify
description: "Check a change to agents_farm by running the release binary against the fakes and trying to break it in the browser. Required before creating a pull request for any change to what the factory or its page does, but not for docs or tests alone."
user-invocable: true
---

Run everything from the root of the checkout that holds the change.

1. Build: `pnpm build`, then `cargo build --release`. The binary embeds `web/dist`, so a page change needs both.
2. Start a throwaway factory. The binary's defaults are the user's own data folder and the real `gh`, `az` and `claude`, so set all of these, with `<tmp>` a new folder of your own:

   ```sh
   PATH="<tmp>/bin:$PATH" AGENTS_FARM_FAKE_SCENARIO=<tmp>/scenario.json \
   AGENTS_FARM_DATA_DIR=<tmp>/data AGENTS_FARM_PORT=0 AGENTS_FARM_POLL_INTERVAL_MS=200 \
   target/release/agents_farm
   ```

   `<tmp>/bin` holds the symlinks `gh` to `target/release/fake_gh`, `az` to `target/release/fake_az` and `claude` to `target/release/fake_claude`, and `curl` to `fakes/curl` for a clip on Azure DevOps. `startFarm` and its `addProject` in `e2e/farm.ts` show the whole setup: scenario, clone, local remote and first project. The binary prints its address.
3. Use a workflow to find edge cases. Give each agent its own factory from step 2 and its own Playwright script, since the browser tools share one page. A `.cjs` script in `<tmp>` finds `@playwright/test` when you run it with `NODE_PATH=$PWD/node_modules`. Use the changed feature as a user would, then try to break it:
   - odd or huge titles, bodies and agent output
   - Pause, Stop or a closed pane halfway, and the same button twice
   - a reload, a second tab, and a factory killed mid-run and started again on the same data folder
   - `gh`, `az` or `claude` failing, by a nonzero `exit` in the scenario
   - `AGENTS_FARM_TRACKER_WRITES=off`: `calls.jsonl` beside the scenario must show no write
   - Firefox, a narrow window, the keyboard alone

   `docs/spec.md` decides what is right. Reproduce each break yourself before you report it.
4. Stop the factories you started, by PID. Say what you ran and what it showed, with a screenshot of any visible change. If it didn't build or start, give the error.
