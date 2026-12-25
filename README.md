# agents_farm

A factory for one developer on one machine. It polls the work items of your GitHub and Azure DevOps projects, shows each project as a small farm, and runs Claude agents on a work item through a staged pipeline that ends in a draft pull request.

You stay in charge: you read the live transcripts, answer the agents' questions in an inbox, send feedback during a run, and decide what gets published.

- **Single user, localhost.** No accounts and no hosted mode.
- **Your own logins.** The factory reaches GitHub through `gh` and Azure DevOps through `az`. It stores no tracker credentials.
- **One binary.** The page, the API and the event stream come from one file on one port.

## Status

The factory is at version 0.1.0. It runs on macOS and Linux. Windows is not supported.

## What you need

| Tool | For |
| --- | --- |
| `git` | Worktrees and branches of your clones |
| [Claude Code](https://code.claude.com/docs) (`claude`), logged in | Every agent is a Claude process |
| The `mattpocock-skills` plugin, on for the clones you add | The triage and implement stages |
| [`gh`](https://cli.github.com), logged in | GitHub projects |
| [`az`](https://learn.microsoft.com/cli/azure/) with the `azure-devops` extension, logged in | Azure DevOps projects |

A stage whose skill is not loaded pauses the run and says which skill is missing.

## Install

On macOS and Linux, with [Homebrew](https://brew.sh):

```sh
brew install kurokeita/brew/agents_farm
```

### Download by hand

Download the archive for your platform from the [releases page](https://github.com/kurokeita/agents_farm/releases), check it against `SHA256SUMS`, and unpack it:

```sh
shasum -a 256 agents_farm-v0.1.0-aarch64-apple-darwin.tar.gz
tar -xzf agents_farm-v0.1.0-aarch64-apple-darwin.tar.gz
```

Put `agents_farm` in a folder on your `PATH`.

The macOS binaries are not signed. If macOS blocks the downloaded copy, allow it:

```sh
xattr -d com.apple.quarantine agents_farm
```

### Build from source

You need stable Rust, Node 24 and pnpm.

```sh
pnpm install
pnpm build
cargo build --release
```

The binary is `target/release/agents_farm`.

## Run

```sh
agents_farm
```

Open the address that it prints, `http://127.0.0.1:4510` by default.

1. Press **Add project**. Choose the tracker, paste the tracker URL, and pick a clone that you already have. The factory never clones.
2. Open the seed bag. It lists the work items that no run has started on yet.
3. **Plant** a work item. A new one gets a triage run, and one that is ready for an agent gets a working run.
4. Watch the transcript, and answer in the inbox when an agent asks.
5. Review the draft pull request. Use **Fix** to send findings and review threads back for a rework run.

A working run goes through up to ten stages: Verify, Implement, Browser check, Simplify, Review, Judge, Fix, Final browser check, Draft PR and Summary. Each stage is a fresh Claude process in a git worktree of its own.

### What the agents may do

- Agents run in Claude Code's `auto` permission mode, with no sandbox. Add only projects whose code you trust agents to run.
- The factory opens pull requests as drafts. It never merges, and it never publishes one without your click.
- The factory never resolves a review thread. It proposes a reply, and you post or skip it.

### Settings

The factory reads these environment variables:

| Variable | Default | Meaning |
| --- | --- | --- |
| `AGENTS_FARM_DATA_DIR` | `~/.agents_farm` | The SQLite file and the files of every run |
| `AGENTS_FARM_PORT` | `4510` | The port. `0` picks a free one |
| `AGENTS_FARM_POLL_INTERVAL_MS` | `60000` | Time between tracker polls |
| `AGENTS_FARM_MAX_FARMHANDS` | `24` | The highest farmhand limit that the Farmhands pane takes |
| `AGENTS_FARM_TRACKER_WRITES` | on | `off` stops every write to a tracker: claims, tags, comments and pull requests |
| `AGENTS_FARM_ENV_FILE` | none | A file from which `AGENTS_FARM_TRACKER_WRITES` is read live, with no restart |

To try the factory without touching your trackers, start it with `AGENTS_FARM_TRACKER_WRITES=off`.

Copy the data folder before you upgrade. One data folder serves one running factory: a second one on the same folder ends and says why.

## Develop

```sh
pnpm install
cp .env.example .env
pnpm dev:all
```

Open the Vite port, never the backend port. `./gate.sh` runs every check that CI runs: format, lint, types, tests, both builds and the browser suite.

When the factory works on its own repository, run it as an installed binary with its own data folder and port, never from the clone that its agents edit.

- [`AGENTS.md`](AGENTS.md): how to build, test and release.
- [`docs/spec.md`](docs/spec.md): the v1 spec. It decides what is right.
- [`GLOSSARY.md`](GLOSSARY.md): the terms of the farm.
- [`docs/adr`](docs/adr): the decisions that are hard to reverse.

## License

[AGPL-3.0-only](LICENSE).
