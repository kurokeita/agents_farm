# Existing open-source agent kanbans and orchestrators

Research date: 2026-12-17. All sources were read on that date.

## Question

Which existing open-source tools already cover the must-haves of a single-user
localhost "agent factory", and where do they fall short?

Must-haves used for scoring:

1. **Tracker sync**: polls Azure DevOps work items and GitHub issues through the `az` and `gh` CLIs, or an equivalent sync.
2. **Board**: per-project board with drag-and-drop over custom local states (New, Ready-for-agent, Ready-for-human, Triaging, Working, Drafted, Ready-for-merge, Done).
3. **Pipeline**: configurable multi-stage pipeline with one separate agent per stage, including N parallel code reviews and browser tests with video.
4. **Inbox**: agent questions collected in one place, answers flow back.
5. **Live transcripts**.
6. **Mid-run feedback injection**.
7. **Rust backend**.
8. **Claude Code support**.

## Answer in short

- No project meets all eight. No project polls Azure DevOps through the `az` CLI.
- **Vibe Kanban** is the only Rust candidate with real traction. It is in maintenance after its company shut down. It has no tracker polling and no stage pipeline, and its kanban board now needs a separate self-hosted server.
- **Kandev** is the closest on features: custom workflow steps as board columns, a per-step agent, a clarification tool, GitHub issue intake, and a third-party Azure DevOps plugin. It is Go and AGPL-3.0, so it fails the Rust must-have.
- **Recommendation**: build fresh in Rust. Reuse Vibe Kanban's Apache-2.0 executor and worktree crates as code. Use Kandev's workflow format and the Symphony spec as design references only. Before writing the spec, spend a day running Kandev with its Azure DevOps plugin, because it is the cheapest test of whether the Rust must-have is worth its cost.

## How to read the cells

- **Yes**: the source cited states it.
- **No**: checked in source or docs, and absent.
- **Partial**: present with a stated limit.
- **Unverified**: not found in the pages read. This is not a "no".

Effort figures are the author's rough estimates in weeks for one developer
working with coding agents. They are not measured.

## Method and limits

- Candidates came from web searches for agent kanbans and coding-agent orchestrators.
- Repository facts (license, language, stars, last push, releases, file trees, file contents) came from the public GitHub REST API and raw files on each default branch.
- No repository was cloned or run. No claim here rests on hands-on testing.
- Star counts and dates are a snapshot.

---

## 1. Vibe Kanban (BloopAI/vibe-kanban)

**License**: Apache-2.0. [repo](https://github.com/BloopAI/vibe-kanban)

**Stack and architecture**

- Rust and TypeScript in near-equal parts (about 3.96 MB Rust, 3.47 MB TypeScript), plus PL/pgSQL. Source: GitHub languages API for the repo.
- A Cargo workspace of about 35 crates, including `executors`, `worktree-manager`, `workspace-manager`, `git`, `git-host`, `db`, `services`, `server`, `mcp`, `review`, `tauri-app`, `remote`, and a family of `relay-*` crates. Source: [`crates/`](https://github.com/BloopAI/vibe-kanban/tree/main/crates).
- Local state uses SQLx migrations in [`crates/db/migrations`](https://github.com/BloopAI/vibe-kanban/tree/main/crates/db/migrations). The README lists `sqlx-cli` as a dev tool. The local database engine is SQLite according to a secondary source only (Unverified).
- Frontend is a web app in `packages/local-web`. A Tauri desktop shell exists (`crates/tauri-app`). Source: [README](https://github.com/BloopAI/vibe-kanban/blob/main/README.md).

**Project health**

- The README opens with "Vibe Kanban is sunsetting." [README](https://github.com/BloopAI/vibe-kanban/blob/main/README.md)
- The company announced its shutdown on 2026-04-10. Hosted services (kanban issues, comments, projects, organizations) end, and the project continues as community-maintained open source. [announcement](https://www.vibekanban.com/blog/shutdown)
- The announcement promised a community roadmap. No roadmap or governance file was found in the repository tree (checked by file name).
- Still shipping: release v0.1.48 on 2026-12-05. 43 commits since 2026-05-11 by 7 authors, of which one author wrote 35. Recent work is mostly security fixes, ACP agent support, and removal of hosted-cloud code. Source: GitHub commits and releases API.
- 29.0k stars, 339 open issues, 136 open pull requests. Not archived.

**Must-haves**

| Must-have | Result | Evidence |
| --- | --- | --- |
| Tracker sync | No | No poller or issue-import code in the tree (checked by file name). `gh` and `az` are used for pull requests only: [`git-host/src/azure/cli.rs`](https://github.com/BloopAI/vibe-kanban/blob/main/crates/git-host/src/azure/cli.rs) wraps `az repos`, and the [GitHub integration doc](https://github.com/BloopAI/vibe-kanban/blob/main/docs/integrations/github-integration.mdx) covers PR creation through `gh`. |
| Board with custom states | Partial | Issues, the kanban board, and custom columns need a self-hosted "remote server"; release builds from 0.1.47 hide them otherwise. That server needs Docker Compose, a GitHub or Google OAuth application, a JWT secret, and an ElectricSQL database role ([local setup doc](https://github.com/BloopAI/vibe-kanban/blob/main/docs/self-hosting/local-development.mdx)). [self-hosting overview](https://github.com/BloopAI/vibe-kanban/blob/main/docs/self-hosting/overview.mdx), [board customization](https://github.com/BloopAI/vibe-kanban/blob/main/docs/cloud/customisation.mdx). The local task model has a fixed status enum (Todo, InProgress, InReview, Done, Cancelled): [`db/src/models/task.rs`](https://github.com/BloopAI/vibe-kanban/blob/main/crates/db/src/models/task.rs). |
| Stage pipeline, agent per stage | No | No workflow, pipeline, or stage code in the tree. Executor actions are limited to initial run, follow-up, review, and script: [`executors/src/actions`](https://github.com/BloopAI/vibe-kanban/tree/main/crates/executors/src/actions). |
| Question inbox | Partial | Claude's `AskUserQuestion` tool is intercepted by a hook and routed through an approvals service inside the session: [`executors/claude.rs`](https://github.com/BloopAI/vibe-kanban/blob/main/crates/executors/src/executors/claude.rs), [`services/approvals`](https://github.com/BloopAI/vibe-kanban/tree/main/crates/services/src/services/approvals). A cross-task inbox view is Unverified. |
| Live transcripts | Yes | Stream-JSON output is normalized and stored per execution process (`execution_process_logs` model and `normalize_logs` modules, seen by file name). A [monitoring doc](https://github.com/BloopAI/vibe-kanban/blob/main/docs/core-features/monitoring-task-execution.mdx) exists but was not opened. |
| Mid-run injection | Partial | One follow-up message per session is queued and consumed when the current execution finishes: [`services/queued_message.rs`](https://github.com/BloopAI/vibe-kanban/blob/main/crates/services/src/services/queued_message.rs). Follow-ups start a new process with `--resume`. The protocol layer does hold stdin open and has `send_user_message` and `interrupt`: [`claude/protocol.rs`](https://github.com/BloopAI/vibe-kanban/blob/main/crates/executors/src/executors/claude/protocol.rs). |
| Rust backend | Yes | See stack. |
| Claude Code | Yes | Runs `claude -p` with `--output-format=stream-json --input-format=stream-json` and `--permission-prompt-tool=stdio`: [`executors/claude.rs`](https://github.com/BloopAI/vibe-kanban/blob/main/crates/executors/src/executors/claude.rs). |

**Extension points**

- An MCP server (`crates/mcp`) for task and issue operations.
- Per-agent configuration profiles ([agent configurations doc](https://github.com/BloopAI/vibe-kanban/blob/main/docs/configuration-customisation/agent-configurations.mdx), found by file name, not opened).
- Crate boundaries, checked in each `Cargo.toml`: `executors` depends on the `utils` and `git` crates only. `worktree-manager` depends on `git` and `utils`. `git-host` depends on `db` and `utils`, so its CLI wrappers do not lift out cleanly.
- The workspace pins a nightly Rust toolchain (`nightly-2026-08-01` in [`rust-toolchain.toml`](https://github.com/BloopAI/vibe-kanban/blob/main/rust-toolchain.toml)). Whether the executor crate needs nightly features is Unverified.
- No plugin system was found. Changes mean forking the crates.

**Effort to close the gaps (estimate)**

- Fork: 10 to 14 weeks. Tracker poller (2 to 3), local board with custom states (3 to 4), pipeline engine with parallel review fan-out (4 to 6), inbox (1 to 2), mid-run delivery (about 1).
- The board figure assumes moving the existing board off the remote server (Postgres, ElectricSQL, OAuth sign-in) onto the local database. Running that server stack on localhost instead would cut the board work to about 1 week, and the fork to 8 to 11 weeks, at the price of Docker and an OAuth application for a single-user tool.
- The fork also carries relay, remote, WebRTC, and cloud crates that a single-user localhost tool does not need, and a maintenance stream with one main author.

---

## 2. Kandev (kdlbs/kandev)

**License**: AGPL-3.0. [README](https://github.com/kdlbs/kandev/blob/main/README.md)

**Stack and architecture**

- Go backend (about 122 MB of Go source by the languages API), Vite and React frontend, Tauri desktop shell. [README](https://github.com/kdlbs/kandev/blob/main/README.md)
- Agents run through a per-session control process (`agentctl`) and mostly speak the Agent Client Protocol. Claude Code uses the `@agentclientprotocol/claude-agent-acp` adapter. A CLI passthrough mode runs any agent in a PTY. [README](https://github.com/kdlbs/kandev/blob/main/README.md)
- Git worktrees per task, one per repository for multi-repo tasks. [README](https://github.com/kdlbs/kandev/blob/main/README.md)

**Project health**

- Created 2026-01-09. Release v0.109.0 on 2026-12-15. At least 100 commits in the 30 days before the research date (API page limit reached). At least 100 contributors (same limit). 1.3k stars. Source: GitHub API.

**Must-haves**

| Must-have | Result | Evidence |
| --- | --- | --- |
| Tracker sync | Partial | Core pulls issues from GitHub, GitLab, Jira, Linear, and Sentry into the kanban. Azure DevOps comes from a third-party plugin, [JnManso/kandev-plugin-azure-devops](https://github.com/JnManso/kandev-plugin-azure-devops) (AGPL-3.0, Go, 9 stars, created 2026-11-03). Its WIQL work-item watches create one task per match. It signs in with a PAT or a Microsoft account, so it most likely calls the REST API and not the `az` CLI (inferred, not checked in source). Whether core GitHub intake uses `gh` is Unverified. |
| Board with custom states | Yes | Workflow steps are the board columns. Each step has a name, position, color, and `allow_manual_move`, which controls dragging a task into it. [workflow import/export](https://github.com/kdlbs/kandev/blob/main/docs/workflow-import-export.md) |
| Stage pipeline, agent per stage | Partial | Each step has its own prompt, an optional `agent_profile` override, a session policy (`reuse` or `new`), and events such as `auto_start_agent`, `reset_agent_context`, and `move_to_next`. The shipped Feature Dev workflow runs Todo, Spec, Work, Review, QA, PR, CI Fixup, Done. [workflow tips](https://github.com/kdlbs/kandev/blob/main/docs/workflow-tips.md), [`feature-dev.yml`](https://github.com/kdlbs/kandev/blob/main/apps/backend/config/workflows/feature-dev.yml). N parallel reviewers in one step: the `queue_run_for_each_participant` action exists, but participants are excluded from the portable format and belong to the experimental Office mode (Unverified for normal use). Browser test with video: Unverified. |
| Question inbox | Partial | Agents ask through an `ask_user_question_kandev` MCP tool, and the backend has a `clarification` package. [`feature-dev.yml`](https://github.com/kdlbs/kandev/blob/main/apps/backend/config/workflows/feature-dev.yml), [`internal/clarification`](https://github.com/kdlbs/kandev/tree/main/apps/backend/internal/clarification). A named inbox is documented only for Office mode, which is off by default. |
| Live transcripts | Yes (not tested) | Integrated chat view per session per the [README](https://github.com/kdlbs/kandev/blob/main/README.md). A [WebSocket API doc](https://github.com/kdlbs/kandev/blob/main/docs/WEBSOCKET_API.md) exists (found by file name, not opened). |
| Mid-run injection | Partial | A message sent to a running task is queued for the next turn. An idle task receives it at once. [features](https://github.com/kdlbs/kandev/blob/main/docs/features.md) |
| Rust backend | No | Go. |
| Claude Code | Yes | Through the ACP adapter. |

**Extension points**

- Plugin SDK and marketplace. Plugins run privileged inside Kandev. [plugin SDK](https://github.com/kdlbs/kandev/tree/main/apps/packages/plugin-sdk)
- Workflows as portable YAML. [workflow import/export](https://github.com/kdlbs/kandev/blob/main/docs/workflow-import-export.md)
- An external MCP endpoint (streamable HTTP or SSE) to drive Kandev from outside. [features](https://github.com/kdlbs/kandev/blob/main/docs/features.md)
- Custom agent profiles and CLI passthrough.

**Effort to close the gaps (estimate)**

- Extend without forking: 3 to 5 weeks. The custom states and stages are configuration. The work is the parallel review fan-out, the browser-video stages (prompts plus scripts), and tracker polling through `az` if the CLI is a hard requirement.
- The Rust must-have cannot be met by extending. A rewrite of the core would be a fresh build.
- License note: a fork or plugin pushed to a personal repository must stay AGPL-3.0. This is not legal advice.

---

## 3. Agent Orchestrator (OrchestratorInc/agent-orchestrator)

Formerly under ComposioHQ; the old path redirects.

**License**: Apache-2.0. [LICENSE](https://github.com/OrchestratorInc/agent-orchestrator/blob/main/LICENSE)

**Stack**: TypeScript and Go in near-equal parts, with Swift and Kotlin mobile apps. Go daemon under `backend/`. Source: GitHub languages API and repo tree.

**Health**: 15.9k stars, release v0.16.0 on 2026-12-12, pushed on the research date, at least 100 contributors.

**Must-haves**

| Must-have | Result | Evidence |
| --- | --- | --- |
| Tracker sync | Partial | GitHub and GitLab issue intake only. It is opt-in, off by default, and read-only toward the tracker. Linear and external tracker plugins are stated as unsupported. No Azure DevOps adapter in `backend/internal/adapters/tracker`. [tracker docs](https://github.com/OrchestratorInc/agent-orchestrator/blob/main/frontend/src/docs/content/plugins/trackers/index.mdx) |
| Board with custom states | No | Lanes (Working, Needs you, In review, Ready to merge) are derived from agent, PR, CI, and review state. [README](https://github.com/OrchestratorInc/agent-orchestrator/blob/main/README.md). Custom lanes are Unverified. |
| Stage pipeline | No | Three fixed roles (orchestrator, worker, reviewer) instead of configurable stages. [per-role agents](https://github.com/OrchestratorInc/agent-orchestrator/blob/main/frontend/src/docs/content/guides/per-role-agents.mdx) |
| Question inbox | Yes | A "Needs you" lane and push notifications when an agent has a question; reply in chat. [README](https://github.com/OrchestratorInc/agent-orchestrator/blob/main/README.md) |
| Live transcripts | Yes | Structured chat or the agent's own terminal UI. [README](https://github.com/OrchestratorInc/agent-orchestrator/blob/main/README.md) |
| Mid-run injection | Yes (not tested) | Chat with a running session, per the README. Delivery timing is Unverified. |
| Rust backend | No | Go and TypeScript. |
| Claude Code | Yes | Listed among 44 agents. |

**Extension points**: limited. Agent, runtime, workspace, tracker, SCM, notifier, and terminal support are capabilities compiled into the app; the docs state they are not installable plugins ([capabilities doc](https://github.com/OrchestratorInc/agent-orchestrator/blob/main/frontend/src/docs/content/plugins/index.mdx)). A new tracker means a Go adapter in a fork. There is also an `ao` CLI and a daemon API (per the README, not opened).

**Effort (estimate)**: 8 to 12 weeks to add custom states and a stage pipeline against a model built around PR-derived lanes. Not Rust.

---

## 4. Symphony (openai/symphony): a design reference, not a fork target

- **License**: Apache-2.0. **Stack**: a language-neutral specification plus an Elixir reference implementation. 28.5k stars. Last push 2026-09-15. The README calls it an engineering preview. [README](https://github.com/openai/symphony/blob/main/README.md)
- The README demo monitors a Linear board. The spec targets the Codex app-server protocol and names a specific dashboard as a non-goal. [SPEC.md](https://github.com/openai/symphony/blob/main/SPEC.md)
- Why it matters here: the spec defines the parts a fresh build needs and that no board tool documents as well. These are the poll loop, candidate selection, concurrency limits, retry and backoff, reconciliation of running work against tracker state, workspace safety rules, and a repository-owned `WORKFLOW.md` contract (SPEC sections 5 to 9).
- The README invites readers to implement the spec in a language of their choice.
- Fails the board, pipeline, inbox, Rust, and Claude Code must-haves as shipped.

---

## 5. Smaller or adjacent projects

Each was read at README level only.

| Project | License | Stack | Last push | Why it is not a base |
| --- | --- | --- | --- | --- |
| [cline/kanban](https://github.com/cline/kanban) | Apache-2.0 | TypeScript | 2026-11-13 | Research preview. Fixed card flow, no tracker sync or stages found. Worktree per card, agent terminal view, and diff comments sent to the agent. |
| [epatel/claude-agents-dashboard](https://github.com/epatel/claude-agents-dashboard) | MIT | Python, Claude Agent SDK | 2026-12-05 | 8 stars. Fixed columns that include a Questions column, an `ask_user` MCP clarification flow, and a live work log over WebSocket. A useful small reference for the inbox. No tracker sync, no stages. |
| [mraza007/baton](https://github.com/mraza007/baton) | MIT | Python | 2026-03-27 | Polls GitHub issues with `gh issue list` and runs `claude -p` in worktrees from a `WORKFLOW.md`. No board, one stage, stale. A reference for the `gh` poller. |
| [weslien/maestro](https://github.com/weslien/maestro) | README says MIT; no license file detected by the API | Go | 2026-03-13 | Polls a GitHub Projects V2 board through `gh api graphql`. Four phases with a per-phase model, one shared session. Terminal UI only. 1 star, stale. |
| [UrRhb/agentflow](https://github.com/UrRhb/agentflow) | MIT | Shell, Claude Code plugins | 2026-04-01 | Seven-stage pipeline with builder, reviewer, and tester agents. The board lives in Asana only. No local UI. Stale. |
| [osmove/backlog](https://github.com/osmove/backlog) | Apache-2.0, with one package under BUSL-1.1 per its README | TypeScript, Svelte | 2026-07-04 | Local board and worktrees. GitHub Issues source status Unverified. 12 stars. |
| [langwatch/kanban-code](https://github.com/langwatch/kanban-code) | Apache-2.0 | Swift | 2026-12-17 | Native desktop app. GitHub issues appear as a backlog column per a search summary (Unverified). No stage pipeline found. |
| [smtg-ai/claude-squad](https://github.com/smtg-ai/claude-squad) | AGPL-3.0 | Go | 2026-11-13 | Terminal session manager. No board, tracker, or stages. |
| [AndyMik90/Aperant](https://github.com/AndyMik90/Aperant) (formerly Auto-Claude) | AGPL-3.0 | TypeScript | 2026-06-14 | Not read beyond metadata (Unverified). |
| [paperclipai/paperclip](https://github.com/paperclipai/paperclip) | MIT | TypeScript | 2026-12-17 | Not read beyond metadata (Unverified). Described as agent management for teams, not a delivery pipeline. |
| [ParadevAI/Paradev](https://github.com/ParadevAI/Paradev) (formerly Superset) | MIT per the API; a secondary source said Elastic License 2.0 (conflict, Unverified) | TypeScript | 2026-12-17 | Parallel agent workspaces. Not read beyond metadata. |
| [tryemerge/code-factory](https://github.com/tryemerge/code-factory) | None detected | TypeScript per the API | 2025-10-27 | 0 stars, stale. A search summary claimed a Rust backend; the API does not support that. |

One search result named an event-driven orchestrator linking GitHub and Azure
DevOps to Claude Code. Its repository returned 404, so it is excluded.

---

## Comparison

| Must-have | Vibe Kanban | Kandev | Agent Orchestrator | Symphony |
| --- | --- | --- | --- | --- |
| Azure DevOps work items | No | Partial (third-party plugin; transport inferred as REST) | No | No |
| GitHub issues | No | Yes | Partial (opt-in, read-only) | No (Linear) |
| Uses `az` and `gh` CLIs for sync | No (CLIs used for PRs only) | No for Azure DevOps; GitHub Unverified | Unverified | No |
| Board with custom local states | Partial (needs self-hosted server; local enum fixed) | Yes | No | No |
| Configurable stages, agent per stage | No | Yes | No | No (one workflow prompt) |
| N parallel code reviews | No | Unverified | No | No |
| Browser test with video | Unverified | Unverified | Unverified | Unverified (the demo shows walkthrough videos) |
| Question inbox | Partial (per session) | Partial (tool yes, inbox view Office-only) | Yes | No |
| Live transcripts | Yes | Yes | Yes | Partial (status surface) |
| Mid-run injection | Partial (queued to end of run) | Partial (queued to next turn) | Yes (not tested) | No |
| Rust backend | Yes | No (Go) | No (Go, TypeScript) | No (Elixir) |
| Claude Code | Yes | Yes | Yes | No (Codex) |
| License | Apache-2.0 | AGPL-3.0 | Apache-2.0 | Apache-2.0 |
| Health | Maintenance, one main author | Very active | Very active | Preview, quiet since September 2026 |
| Effort to close gaps (estimate) | 10 to 14 weeks as a fork | 3 to 5 weeks, never Rust | 8 to 12 weeks, never Rust | Not a base |

---

## Recommendation

The Rust must-have decides the outcome, so the three options are stated as an
explicit tradeoff.

| Option | Estimate | Meets Rust | Main cost |
| --- | --- | --- | --- |
| A. Adopt Kandev and extend it with workflows and a plugin | 3 to 5 weeks | No | Go and AGPL-3.0. Azure DevOps depends on a young third-party plugin. |
| B. Fork Vibe Kanban | 10 to 14 weeks, or 8 to 11 if the board server runs on localhost | Yes | Inherits a sunset codebase with relay, remote, and cloud crates this project does not need. Its board is bound to a server that needs Docker and OAuth sign-in. |
| C. Build fresh in Rust and reuse parts | 8 to 12 weeks for a first usable version | Yes | The most new code to own. |

**Recommended: option C**, with these reuse sources:

- **Code, under Apache-2.0**: Vibe Kanban's Claude Code executor and stream-JSON protocol client (`crates/executors`) and its worktree manager (`crates/worktree-manager`). Both depend only on the `utils` and `git` crates, so four crates come along. These are the parts that are costly to get right, and they already handle questions, permissions, interrupt, and resume. The `gh` and `az` wrappers in `crates/git-host` depend on the `db` crate, so treat them as a reference to rewrite. The workspace pins nightly Rust, which the lifted crates may also need (Unverified).
- **Design only, no copied code**: Kandev's workflow step schema (step as column, per-step prompt, agent profile, session policy, enter and turn-complete events) and its clarification tool. Kandev is AGPL-3.0, so copy ideas and not source.
- **Design only**: the Symphony spec for polling, reconciliation, retry, and concurrency.
- **Small references**: baton for a `gh issue list` poller, and claude-agents-dashboard for a Questions column backed by an MCP `ask_user` tool.

Reasons:

1. The differentiating must-haves (CLI-based polling of two trackers, eight custom local states, a stage pipeline with parallel reviews and video evidence) are missing from every Rust candidate. A fork of Vibe Kanban would write the same poller, pipeline, and inbox code as a fresh build. It saves the board and UI shell only if the server stack is acceptable on localhost, and it carries code that is not needed. Options B and C are close on effort; the choice rests on ownership and simplicity, not on weeks.
2. The parts that Vibe Kanban does well are separable crates under a permissive license.
3. Kandev shows that the step-as-column workflow model works in practice, which lowers the design risk of the fresh build.

**Main risk**: the fresh build rests on Claude Code's headless stream-JSON
control channel (`--input-format=stream-json`, `--permission-prompt-tool=stdio`,
control requests). The code to reuse comes from a project in maintenance with
one main author, and its history shows it has had to track Claude Code releases
(for example the 2026-11-29 commit "unpin claude code and use @latest"). When
that channel changes, this project owns the fix. The parallel research on Claude
Code control should confirm which parts of the channel are documented and
stable.

**Cheapest check before committing**: install Kandev and the Azure DevOps
plugin, load a custom workflow with the eight states, and run one work item
through it. If that covers the daily need, the Rust must-have costs roughly 3 to
9 extra weeks (8 to 12 against 3 to 5) and should be a deliberate choice.

## Not verified

- Nothing was installed or run. Every "Yes" is a documentation or source claim.
- Vibe Kanban: whether any kanban board works without the self-hosted server, and the local database engine.
- Kandev: parallel reviewers outside Office mode, how core GitHub intake authenticates, the exact inbox view, and the quality of the third-party Azure DevOps plugin.
- Agent Orchestrator: custom lanes and mid-run delivery timing.
- Browser testing with video in any candidate.
- Aperant, Paperclip, Paradev, and kanban-code were read at metadata level only.
