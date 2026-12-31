# agents_farm spec

The locked spec for agents_farm: the locked v1 spec and the locked phase 2 part. Build tickets are sliced from this file and cite its sections.

## Contents

1. [Overview](#overview)
2. [Projects](#projects)
3. [Trackers](#trackers)
4. [Work items and local state](#work-items-and-local-state)
5. [Commands and consent](#commands-and-consent)
6. [Agent runner](#agent-runner)
7. [Pipeline](#pipeline)
8. [Rework](#rework)
9. [Run lifecycle](#run-lifecycle)
10. [Inbox](#inbox)
11. [Backend](#backend)
12. [Frontend stack](#frontend-stack)
13. [Farm view](#farm-view)
14. [Daemon mode](#daemon-mode)
15. [Config file](#config-file)
16. [Remote access](#remote-access)
17. [Security of the page](#security-of-the-page)
18. [Phone layout](#phone-layout)
19. [Installed app](#installed-app)
20. [Push notifications](#push-notifications)
21. [Keyboard and Search](#keyboard-and-search)
22. [Settings](#settings)
23. [Signboard](#signboard)
24. [Outside sessions](#outside-sessions)
25. [Reviewing pull requests](#reviewing-pull-requests)
26. [Linux](#linux)
27. [Testing](#testing)
28. [Unverified facts](#unverified-facts)
29. [Out of scope](#out-of-scope)

## Overview

### What agents_farm is

agents_farm is a factory for one dev on one machine. It polls the work items of Azure DevOps and GitHub projects, shows each project as a farm, and runs Claude agents on a work item through a staged delivery pipeline. The dev reads live transcripts, answers agent questions in an inbox, and gives feedback while a run is in progress.

- **Single user, on the dev's own machine.** The factory serves one dev from their own machine: under `localhost` at the desk, and under the remote names for a trusted device of the dev's tailnet. It has no accounts and no hosted mode. See Remote access.
- **Claude only.** Every agent is a Claude process.
- **Trackers through the CLIs.** The factory reaches Azure DevOps through `az` and GitHub through `gh`, with the dev's existing logins. It stores no tracker credentials.
- **The factory builds itself.** After the first release, this repository is the first project set up in the factory. Every rule in this spec must hold when the factory's agents edit the factory's own code.

### How to read this spec

- This file is the locked spec for v1 and for phase 2. It wins over every ticket of the maps it came from. A change to the spec is a normal commit to this file.
- Each section states the rule that stands. The Sources line at the end of a v1 section links the tickets and change comments the rules came from. A phase 2 section has no Sources line. The tickets are history only.
- The spec uses the terms of `GLOSSARY.md`.
- A rule marked **Unverified:** rests on a fact that no test has confirmed. The Unverified facts section lists every one.
- Build tickets cite sections of this file, not map tickets.

### Build approach

- agents_farm is a fresh Rust codebase. Rust is a firm requirement.
- No existing orchestrator is adopted, trialed or forked.
- No code is copied from Vibe Kanban and none of its crates is a dependency. Its Claude executor and worktree crates are a reference only.
- The factory writes its own small Claude-only stream-json client. See Agent runner.
- The factory manages worktrees with plain `git worktree` commands. See Run lifecycle.
- Two designs serve as references for ideas only: Kandev's step-as-column workflow model, and the Symphony spec for polling, reconciliation, retry and concurrency.

### License

- agents_farm carries **AGPL-3.0-only**: the GNU Affero General Public License, version 3 only, not "or later".
- The repository marks it with one `LICENSE` file at the root and the SPDX id `AGPL-3.0-only` in the `license` field of `Cargo.toml` and `package.json`.
- Files carry no license header, so an agent that adds a file has nothing to add and the gate has nothing to check.
- The farmhand art is code and carries the same license.
- v1 has no dependency license check.
- The farm toolbar shows a Source link to the repository. In a window less than 750 pixels wide the link is the Source row at the foot of the Factory group list of Settings. So the page offers the source at every width. See Farm view and Phone layout.
- Code that the factory's agents write in this repository falls under the same license, with no extra step per run.

Sources: [Existing agent orchestrators versus the must-haves](https://github.com/kurokeita/agents_farm/issues/3), [Build from scratch, adopt or fork](https://github.com/kurokeita/agents_farm/issues/5), [Repository license](https://github.com/kurokeita/agents_farm/issues/31), [Form of the final spec and how it is assembled](https://github.com/kurokeita/agents_farm/issues/30)

## Projects

### What a project is

- A project is one tracker scope paired with one local clone of a repo, plus its own settings.
- Every project has its own farm. See Farm view.
- One project covers a whole monorepo.
- The factory keeps every project in its own store. See Backend.
- The Add project dialog adds a project. Settings edits and removes one. Nothing else edits a project, and the factory writes nothing about a project into the project's repo.
- The factory can hold zero projects, both at first start and after the last project is removed.

### What setup asks for

Setup asks for the fields of this table and for the quality gate commands. The Add project dialog holds them all, and Settings edits them afterwards. See The Add project dialog, and Settings.

| Field | Rule |
| - | - |
| Name | The project's name. |
| Tracker | A dropdown with two values: Azure DevOps or GitHub. The factory does not detect the tracker from a URL. |
| Tracker URL | The URL of the tracker scope the project reads. |
| Clone path | The path to a clone the dev already has. The factory never clones. The factory reads the repo URL from the clone's `origin` remote. |
| Area path | Azure DevOps only. Required. The scope includes the area path's children. |
| Iteration | Azure DevOps only. One of three choices: the team's current iteration (default), a fixed iteration path with its children, or any iteration. |
| Team | Azure DevOps only, and only with the team's current iteration. Optional. Empty means the default team of the Azure DevOps project. |

- A GitHub project has no query filter. Its scope is every issue in the repo, open and closed.
- A project polls every kind. There is no kind setting.
- The tracker scope and the repo of a project sit on the same host. The dialog refuses a clone whose `origin` is on the other host. See Out of scope.
- A project can be edited at any time. A run in flight and an existing worktree keep the values they started with. A change applies from the next run. The git identity, the stage note and the stage skill are the exceptions on the other side: each agent start takes their present values. See Git identity, and Stage note and stage skill.
- The clone path is another exception. The save refuses another one while the project has a factory worktree in the present clone, or a run on its way to cut one. The error names the work items, and nothing is saved. The dev tears the worktrees down first.
- A run stores no clone path of its own: it always uses the project's present one. So the dev can move a clone together with its worktrees: move the folder, run `git worktree repair` in it with the path of each worktree, and save the new clone path. The factory then finds the worktrees in the new place.

### The auth check at setup

- Setup runs an auth check of two read calls: one against that tracker scope and one against that repo.
- Both calls use the CLI of the project's tracker.
- A login alone does not pass. The check proves access to that tracker scope and that repo.
- A failed check does not block the save. The project is saved, and the Add project dialog or the tab of Settings shows the failure as a warning. The project's poll then raises its Notice. See Inbox.

Settled when the first Azure DevOps project shipped:

- An Azure DevOps Tracker URL is the address of any page of the project, on `https://dev.azure.com/<organization>/<project>` or the older `https://<organization>.visualstudio.com/<project>`. The host saves it as `https://dev.azure.com/<organization>/<project>`, with a space as `%20`.
- The `origin` can be an HTTPS or an SSH remote on either host. The host stores the repo as `https://dev.azure.com/<organization>/<project>/_git/<repo>`.
- The two read calls are the poll's WIQL query with `$top=1` for the tracker scope, and `az repos show` for the repo.
- Projects of different repos can share a Tracker URL and an area path. See Holding for how they keep off each other's work items. Two projects of one repo can share a Tracker URL only when neither area path is the other or lies under it. Iterations do not count, since they move. An overlap is refused.
- A changed Tracker URL or area path clears the plots. A changed iteration or team keeps them. Another letter case is not a change, and the stored spelling stays.
- Two saves of one project can overlap, since each waits for its auth check. The one that ends last wins with all its values. The polls always follow the Tracker URL and scope that are stored.

Settled when the first GitHub project shipped:

- A GitHub Tracker URL is `https://github.com/<owner>/<repo>`, with an optional trailing slash.
- Projects of different repos can share a GitHub Tracker URL. See Holding. A second project with the same Tracker URL and the same repo is refused.
- The two read calls are `gh issue list --repo <owner>/<repo> --state all --limit 1 --json number` for the tracker scope and `gh repo view <owner>/<repo> --json nameWithOwner` for the repo named by the clone's `origin`.
- A clone path that is not a git clone, or whose clone has no `origin` remote, is refused and nothing is saved. So is a folder inside a clone, because a worktree holds the whole repository. The error names the root of the clone.
- Tests script the fake `gh` with a JSON file named by `AGENTS_FARM_FAKE_SCENARIO`: `{"gh": [{"args": [...], "stdout": "", "stderr": "", "exit": 0}]}`. A call replays the entry whose args match exactly; any other call exits 99.
- There is no router library. The open project is the path `/projects/<id>`, kept with `history.pushState`.
- With no project and a live stream, the Add project dialog stays open on Escape at the desk, because the screen has nothing else to show. See With no project.

### The Add project dialog

- The Add project dialog adds a project. It holds only the fields that a project cannot start without:

| Field | Shown for |
| - | - |
| Name | every project |
| Tracker | every project |
| Tracker URL | every project |
| Clone path | every project |
| Quality gate commands | every project |
| Area path | Azure DevOps projects |
| Iteration | Azure DevOps projects |
| Team | Azure DevOps projects with the team's current iteration |

- Every other project setting takes its default. The dev edits it in Settings afterwards.
- The rules of What setup asks for and of The auth check at setup hold for these fields: the refusals, the auth check and the picker of the clone path. See Settings for the picker.
- The `+` of the top bar opens the dialog. Settings has no add mode.
- **Desk only.** Adding a project is desk only. A remote caller sees no `+`, at any width, and the API answers 403. See Remote access. A window less than 750 pixels wide shows no `+` either. See Phone layout.
- **After Add:** the farm switches to the new project and the dialog closes. Settings does not open by itself.
- **When the auth check fails,** the project is saved all the same. The dialog stays, with the warning and a Close button.
- The error of a refused Add and the warning of a failed auth check stay in view while the dialog scrolls.
- The browser's Back and Forward leave the open dialog alone, with the focus and what was typed.

**Unverified:** whether the dialog takes an empty list of quality gate commands. Nothing of the dialog was built or run.

### With no project

- **At the desk,** in a window of 750 pixels or wider, the Add project dialog is open and stays open on Escape. This holds at a first start and after the last project is removed. Nothing else opens until a project exists, Settings included. So the desk cannot reach the Factory group of Settings, with the password and the remote names, before the first project.
- **A remote caller, and any window less than 750 pixels wide,** sees the empty farm with the line "Add a project at the desk". The Factory group of Settings opens there, so a device can still be removed or logged out.

### Git identity

- The git identity is a project setting of two fields: a git user name and an email.
- Both are set or both are empty. The save refuses one alone. Each is trimmed, and the save refuses a line break or an angle bracket in either.
- The factory does not check that the email is real, or that it belongs to the tracker login.
- **Set:** the host sets `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL`, `GIT_COMMITTER_NAME` and `GIT_COMMITTER_EMAIL` in the environment of every agent of the project. So the identity is the author and the committer of every commit that an agent makes, in every stage.
- **Empty:** the host sets none of the four. Git decides from the clone's config or the global one, as in v1.
- The factory writes nothing into the git config of the clone.
- **Agents only.** A setup or teardown script still gets no variable but the port.
- **Beside the environment variables:** while the identity is set, its four variables win over the same names in the project's list of environment variables. While it is empty, the list's own values pass. The save of the list refuses nothing for it.
- **A run stores no identity.** Each agent start takes the project's present values. So a branch can hold commits of two identities when the dev changes them during a run.
- The identity covers the commits on the run's branch only. The merge commit is the tracker's, since the factory never merges.
- The fields name no folder, so a remote caller may change them. See Remote access.

**Unverified:** that the host reads the project's git identity again at each agent start. Nothing was run.

### Stage note and stage skill

Each stage has two project settings. Both are empty by default, and empty means the stage as this spec describes it.

- **Stage note:** a text that the host adds to its own prompt for that stage. Every stage of a triage run, a working run and a rework run takes one. Setup and teardown take none. See Reviewing pull requests for the stages of a review run.
- **Stage skill:** the name of a skill that the stage invokes in place of its default one. Only Implement, Simplify, Review and Prove take one. Triage does not.
- Both are stored per stage name. So the Review of a rework run uses the same note and skill as the Review of a working run.
- A project cannot replace a whole prompt, and cannot set a model. The model tier and the effort stay run settings. A stage note and a stage skill never show in the run settings dialog and change none of the run settings. See Pipeline.
- **What the host keeps.** The dev never edits the host's own text: the outcome request, the approval line, the deny rules, the port, the instruction files and the quality gate commands stay. The host's fixed lines win over a stage note that says otherwise, and the prompt says so.
- A line of the prompt that belongs to the default skill goes when a stage skill replaces that skill. Implement's line about the skill's own closing code review is one.
- A stage skill goes through the skill check. A missing one pauses the run with the "missing skill" Notice, and Retry stage continues it. See Agent runner.
- **A run stores neither.** Each stage reads the project's note and skill when it starts. So do a Resume and a Retry stage.
- The fields name no folder, so a remote caller may change them. See Remote access.

**Unverified:** that a project's own skill that says to fix what breaks obeys Prove's "find only". Nothing was built or run.

### Per-project settings

| Setting | Meaning | Default |
| - | - | - |
| Quality gate commands | One ordered list of shell commands for the whole project. The host puts the list into the prompts of Implement, Simplify, Fix and both browser checks. The agent must pass every command before it writes a done outcome. A browser check that commits nothing skips them. Prove's prompt has the list too. See Pipeline. The host does not run the commands, so the pipeline gains no stage. | Empty: the prompts name no gate |
| Branch name template | The template the host fills in when it cuts a worktree. It accepts `{kind}`, `{id}`, `{slug}` and `{user}`, and the save refuses any other placeholder and any name that git refuses. `{kind}` is `fix` for a GitHub issue with the `bug` label or an Azure DevOps Bug, and `feat` for any other. `{slug}` is the title in lowercase, with a dash for every run of characters that are not ASCII letters or digits, cut after the last whole word that fits in 50 characters, or `work-item` when nothing is left. `{user}` is the git user name of the project's git identity when it is set, and `user.name` from the clone's git config only when it is empty. Either is lowercased, with spaces turned into dashes. | `{kind}/{id}-{slug}` |
| Worktree setup | Optional. Names a script or a skill, chosen with a type selector (script or skill) beside the entry. The host runs a script itself, with no agent. For a skill the host starts a short agent. A script entry is a file in the clone, stored as a path relative to it, and an optional line of arguments. The host runs the worktree's copy of the file in the worktree, so the file must be executable and on the default branch. A shell reads the arguments, so quotes and variables such as `$WORKTREE_PORT` work in them. A skill entry is one word, and a `/` before it is dropped. | None: the host cuts a plain worktree |
| Worktree teardown | Optional. Names a script or a skill, with the same type selector and the same rules as the setup entry. It replaces plain teardown. A teardown uses the entry the project has at that moment, not the one from the run's start. | None: the host removes the worktree plainly |
| Environment variables | A list of environment variables the host passes to every agent of the project. It lets a project switch off a user hook that would stop an agent before each commit. The factory knows nothing about any particular hook. The values are stored and shown as plain text, so they are no place for a secret. The four variables of a set git identity win over the same names in the list. See Git identity. | Empty |
| Browser skill | Optional. The name of the skill each browser stage invokes to reach the running app and sign in. It is one word, and a `/` before it is dropped. The factory stores only the name: no secret, and no path to one. | None |
| Instruction files | A list of files in the project's clone, as paths relative to the clone. The run settings dialog offers them at every Plant, and the dev ticks the ones that fit the work item. See Pipeline. | Empty |
| Working directories | For a repository with several apps or packages. A list of folders in the project's clone, as paths relative to the clone, where `.` is the clone's root. One of them is the default. The run settings dialog offers them at every start of a run. The first folder added is the default, and when the default goes, the first one left takes its place. The save refuses a folder that does not exist or lies outside the clone, also through `..` or a symlink, a folder in `.git`, and the same folder twice. See Pipeline. | Empty: a run starts in the root of its worktree |
| Saved filters | The tag and id filters of the project's seed bag and of its warehouse, saved per project and per panel. See Farm view. | See Farm view |
| Git identity | A git user name and an email for the commits of the project's agents. See Git identity. | Empty: git decides |
| Stage note | One per stage: a text that the host adds to its own prompt for that stage. See Stage note and stage skill. | Empty |
| Stage skill | One each for Implement, Simplify, Review and Prove: the name of a skill that the stage invokes in place of its default one. See Stage note and stage skill. | Empty: the default skill or prompt |

- The dev edits these settings in the This project group of Settings, all but the saved filters, which the panels save. See Settings.
- A run of a project with no browser skill cannot have browser checks on. See Pipeline.
- See Pipeline for what worktree setup must do. See Run lifecycle for when setup and teardown run and how a failure is handled.
- The factory also stores each farm's plot places with the project. See Backend.

### What is not a project setting

- These settings are one set for the whole factory, not per project: the farmhand limit, Hide others' items, the tab title prefix, and the default run settings (reviewer count, browser checks, model tier and effort for the judging and doing groups). They sit in the Factory group of Settings, on the tabs Farmhands and Run defaults. See Settings, Inbox and Pipeline.
- The review thresholds of 50 and 80 are fixed, not settings. See Pipeline.
- The poll interval is not a project setting. See Backend.

### The auth check at startup

- There is no separate auth check at startup. See Backend.

### Removing a project

- The Tracker tab of Settings has a **Remove project** action. It is desk only. See Settings and Remote access.
- Removal has no kill path and never touches git.

Two things block removal. While either holds, Remove project is disabled and names what blocks it.

| Blocker | How the dev clears it |
| - | - |
| An unfinished run of the project: Waiting, Running or Paused | The Stop action. See Run lifecycle. |
| A factory worktree of the project that still exists on disk | The Tear down action, which also stops its app when the project has a teardown entry. See Run lifecycle. |

- A work item in Drafted or Ready-for-merge blocks removal for as long as its worktree exists.
- A worktree counts only while its folder exists. If teardown keeps failing, the dev deletes the folder by hand and removal is unblocked. The page shows that after the project's next poll.
- Every worktree folder of the project counts: that of a triage run, and that of a run from before the Tracker URL changed. The same goes for an unfinished run. Neither has an action in the page after such a change, so the blocker names the folder or the old Tracker URL.
- A run start, a move, a repeated worktree setup and a teardown also block removal while they are on their way. The blocker says which one and on which work item.
- Once a removal has begun, the project takes no new command until the removal ends. See Backend.

### Removal confirmation

- Remove project opens a plain dialog with two buttons: Remove and Cancel.
- The dialog names the project.
- The dialog shows the transcript size, the run count and the number of unsent Proposed replies.

### What removal deletes

See Backend for what removal deletes.

After removal:

- Polling of the project stops.
- The factory shows another project's farm: the first one, with no message. Every open tab that showed the removed project does so, and closes its Settings or detail pane of that project.
- When the last project is removed, the factory shows what a first start shows, so the factory has one empty screen: the Add project dialog at the desk, and the line "Add a project at the desk" elsewhere. See With no project.
- The farmhand limit and the other factory-wide settings stay, since they belong to no project.

### What removal leaves alone

- **The tracker.** Removal makes no tracker write of any kind. Assignments, tags, draft pull requests and comments stay as they are. Removal needs no tracker access, so it works on a project whose auth check fails.
- **The clone**, its local branches and the ignore rule in its exclude file. See Backend.
- **The Claude CLI's own session store.**

### Adding a removed project again

- Adding the same tracker scope and clone again makes a new project.
- Nothing of the removed project is remembered.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [Project configuration schema](https://github.com/kurokeita/agents_farm/issues/11), [Project configuration schema, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/11#issuecomment-7806803372), [Project configuration schema, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/11#issuecomment-7828626465), [Removing a project](https://github.com/kurokeita/agents_farm/issues/29), [Backend architecture: persistence, polling and realtime channel](https://github.com/kurokeita/agents_farm/issues/12), [Autonomy and consent boundaries](https://github.com/kurokeita/agents_farm/issues/13), [Board layout with inbox and transcript panels](https://github.com/kurokeita/agents_farm/issues/15), [Inbox protocol detail](https://github.com/kurokeita/agents_farm/issues/19), [Concurrency and cleanup of runs and worktrees](https://github.com/kurokeita/agents_farm/issues/20), [Browser test stages: sign-in and clip attachment](https://github.com/kurokeita/agents_farm/issues/23), [Plot lifecycle and farm growth](https://github.com/kurokeita/agents_farm/issues/25)

## Trackers

The factory reaches both trackers through the dev's own CLI logins: `az` with the `azure-devops` extension for Azure DevOps, and `gh` for GitHub. Both trackers support every operation the factory needs. Where a CLI command cannot do an operation, the tracker's REST or GraphQL API is reachable through the same CLI and login (`az devops invoke`, `gh api`).

The facts below come from the official documentation, the local help output and the source of the installed extension. The versions read were `azure-cli` 2.90.0, `azure-devops` extension 1.0.11 and `gh` 2.106.1. No command was run against a live organization or repository, with three exceptions: the `isResolved` field of a GitHub review thread was checked against GitHub's live schema, the Azure DevOps reads and work item writes were checked on a scratch project on 2026-12-23, and the tracker writes of a review were tried on 2026-12-30 on pull requests that the dev wrote. See Reviewing pull requests. Each fact that no source states is marked **Unverified** in place, and each one the live suite can reach becomes a live-suite case. See Testing.

### What the factory reads and writes

| Operation | Azure DevOps | GitHub |
| --- | --- | --- |
| List work items | `wiql`, then `workItemsBatch`, through `az devops invoke` | `gh issue list`, or the REST issues endpoint through `gh api` |
| Read one work item | The same two calls, with the id in the query | `gh issue view N --json ...` |
| Read states | `workItemTypes` through `az devops invoke` | Not needed: `open` or `closed`, plus `state_reason` |
| Claim (assign to the dev) | `az boards work-item update --id N --assigned-to me` | `gh issue edit N --add-assignee "@me"` |
| Release a claim | JSON Patch that empties `System.AssignedTo`, through the `batch` resource | `gh issue edit N --remove-assignee "@me"` |
| Set state | At a run start `--state "<state name>"` in the same command as the claim, otherwise the same JSON Patch | No state write besides open and closed, which the factory never writes |
| Add a tag or label | JSON Patch `replace` on `System.Tags` with the full list | `gh issue edit N --add-label "<label>"` |
| Remove a tag or label | The same | `gh issue edit N --remove-label "<label>"` |
| Comment on a work item | POST to the `comments` resource with `format=markdown` | `gh issue comment N` |
| Find linked pull requests | `ArtifactLink` relations of the work item | `closedByPullRequestsReferences` of the issue, or `gh pr list --head <branch>` |
| Read related work items | The other relations of the work item, which the poll holds, then one `workItemsBatch` for the titles and states | `gh api graphql`, fields `parent`, `subIssues`, `blockedBy`, `blocking` and `duplicateOf` |
| Read draft state | `az repos pr list --status active`, field `isDraft` | `gh pr view P --json isDraft,state,mergedAt` |
| Publish a draft | `az repos pr update --id P --draft false` | `gh pr ready P` |
| Return to draft | `az repos pr update --id P --draft true` | `gh pr ready P --undo` |
| Open a linked draft pull request | `az repos pr create --draft true --work-items N` | `gh pr create --draft` with `Fixes #N` in the body |
| Read review threads | REST pull request threads endpoint through `az devops invoke`, field `status` | `gh api graphql`, field `isResolved` |
| Reply in a review thread | POST to the `pullRequestThreadComments` resource through `az devops invoke` | `gh api graphql`, mutation `addPullRequestReviewThreadReply` |
| Post the clip | Pull request attachment endpoint through `curl`, linked from a closed thread | `gh pr comment --attach` |
| Fetch the head of a pull request | `git fetch` of the commit id that the pull request reports as `lastMergeSourceCommit` | `git fetch origin pull/<n>/head` |
| Add the dev as a reviewer on a pull request | `az repos pr reviewer add` | POST to `pulls/<n>/requested_reviewers` through `gh api` |
| Post a line comment of a review | POST of a thread with a `threadContext` to the `pullRequestThreads` resource through `az devops invoke` | Inside the review call |
| Post the summary and the verdict of a review | The summary as a comment on the pull request, then `az repos pr set-vote --id P --vote approve` or `wait-for-author` | One POST to `pulls/<n>/reviews` through `gh api`, with the `commit_id`, the `body`, the `event` and the `comments` |
| Resolve a review thread that the dev started | PATCH of the thread to the status `fixed`, through `az devops invoke` | `gh api graphql`, mutation `resolveReviewThread` |

Which of these writes the factory makes, when, and who makes them is decided elsewhere. See Commands and consent, Pipeline, Rework and Reviewing pull requests.

### Azure DevOps: states and state categories

- States are customizable per organization, so the factory never hard-codes a state name. It maps states by state category.
- The factory reads the states of every kind at each poll, with their categories. One call returns them all, so a changed process needs no restart.
- The route is `GET {org}/{project}/_apis/wit/workitemtypes?api-version=7.1`, which returns each kind with the `name`, `color` and `category` of its states. The extension has no dedicated command for it.
- A state that its kind does not list counts as Proposed, so the work item's other facts decide.
- `GET {org}/{project}/_apis/wit/workitemtypes/{type}?api-version=7.1` returns the states plus a `transitions` map from each source state to its allowed target states.
- The five categories are Proposed, In Progress, Resolved, Completed and Removed. The REST API spells them without spaces: `Proposed`, `InProgress`, `Resolved`, `Completed`, `Removed`.

Default states of the Scrum process, which a project may have changed:

| Kind | Proposed | In Progress | Resolved | Completed | Removed |
| --- | --- | --- | --- | --- | --- |
| Product Backlog Item | New, Approved | Committed | none | Done | Removed |
| Bug | New, Approved | Committed | none | Done | Removed |
| Task | To Do | In Progress | none | Done | Removed |

What an organization can change, and what follows for the factory:

- A kind can gain up to 32 custom states, each mapped to a category, and inherited states can be hidden.
- Only one state can sit in the Completed category. A custom Completed state hides the inherited one, so `Done` may not exist in a project.
- A category can hold several states (Proposed holds two by default), and Resolved holds none by default.
- A work item left in a hidden or removed state must be moved to a valid state before any other edit succeeds.
- Moving into an In Progress state sets Activated By and Activated Date, and moving backward clears them. The factory never writes these system fields.

### Azure DevOps: state transitions

- An inherited process normally allows any state to any state. This is an inference from the documentation, not a quoted guarantee.
- A process rule can still block a move, and required-field rules can block a save. Rules apply to REST callers, so they apply to `az`.
- A rule can restrict a transition by group membership, so a move that works for one user can fail for another.
- `validateOnly=true` on the REST update checks a change without saving it.
- `bypassRules=true` needs a special project permission. The factory does not use it.

- A work item can return from an In Progress state to a Proposed one.
- A refused state fails the whole update, so a claim in the same command is not written either. `az` exits 1 and prints one line, for example "The field 'State' contains the value 'X' that is not in the list of supported values".

**Unverified:** the error text an API caller receives when a rule, and not an unknown state, blocks a transition.

### Azure DevOps: querying work items

- `az boards query --wiql` runs a flat WIQL query and returns the SELECT columns for each work item. It fetches the field values itself, in batches of 200.
- The command sends the query to the organization, not the project. The query must name the project as a literal in `[System.TeamProject] = '<project name>'`.
- The command returns at most the first 1,000 work items and drops the rest with only an info-level log line.
- The command never sets `timePrecision`, so a `[System.ChangedDate] >= '<date>'` filter has day precision through the CLI. A filter finer than a day needs the REST WIQL endpoint with `timePrecision=true`, or a client-side filter on `System.ChangedDate`.
- The REST WIQL endpoint returns only ids and URLs. Field values need a second call: `POST {org}/{project}/_apis/wit/workitemsbatch?api-version=7.1` with `ids`, `fields`, `$expand` and `errorPolicy`, at most 200 ids per call.
- WIQL supports `IN`, `@Me`, `ORDER BY`, ISO 8601 date literals, and `CONTAINS` and `NOT CONTAINS` on tags, one clause per tag.
- A tag that starts with `@` cannot be queried.

- `@project` in `az boards query --wiql` exits 0 and returns nothing, so the wrong query looks like an empty project. It works in the `wiql` resource, whose route names the project.
- `az boards query` prints nothing at all when no work item matches. The `wiql` resource returns an empty list.
- `@CurrentIteration` takes its team from the route of the `wiql` resource. With no team in the route it is the project's default team.

**Unverified:** whether the time of day in a `ChangedDate` literal counts when `timePrecision` is not set. The server accepts such a literal.

The poll:

- The host runs the `wiql` resource through `az devops invoke`, ordered by id and with `$top=5000`, and asks again for the ids after the last one until a page is not full. It then reads the fields and relations with `workItemsBatch`, 200 ids per call.
- A second query adds `[System.AssignedTo] = @Me`. Its ids are the work items that are mine, so the host never needs the name of the account.
- The query also names every work item that holds a plot or has an unfinished run. A planted work item that left the scope, for example at the end of a sprint, stays until it gives up its plot. Any other that left the scope gets no run and no move.
- The host keeps the links to other work items from the relations it reads, for the Overview tab.

Related work items:

- A relation has a `rel`, a `url` and, in `attributes`, the tracker's `name` for the link type. The last segment of the URL is the id. A relation with the `rel` `ArtifactLink`, `AttachedFile` or `Hyperlink` leads to something else than a work item.
- The names are Parent, Child, Related, Predecessor, Successor, Duplicate and Duplicate Of. Any other link type keeps the tracker's own name, for example Tested By.
- A relation holds no title. When the Overview tab opens, one `workItemsBatch` call reads the project, kind, title, state and `ClosedDate` of the listed work items. More than 200 of them, over all kinds, take one call per 200.
- That call names no project, since a link can lead to any project of the organization. With `errorPolicy` `omit`, a work item that is gone or that the dev may not read fails nothing. It is listed by its number and link only.
- A link to another organization is never looked up, since its id means another work item here. It is listed by its number and link only.
- A work item is closed when its state has the category Completed or Removed in the project's process. For a kind or state that the process lacks, `ClosedDate` tells, so a removed work item of another process looks open.

**Unverified:** that `workItemsBatch` without a project reads work items of every project of the organization, that every process sets `ClosedDate`, the URL of a link to another organization, and that the web page of a work item opens under the id of its project.

Query limits:

| Limit | Value |
| --- | --- |
| `az boards query` row cap | 1,000 work items |
| Server query results | 20,000 work items, truncated with no error |
| Query execution time | 30 seconds, then error VS402335 |
| WIQL length | 32,000 characters |
| Tag clauses per query | Under 25, or the query likely times out |
| Batch read | 200 ids per call |

### Azure DevOps: REST route

- `az devops invoke` is a generic REST caller. Its `--api-version` defaults to 5.0, so every call passes the version.
- The area is `wit`. The resources are `wiql`, `workItemsBatch`, `workItemTypes`, `batch` and `comments`.
- `comments` is a preview resource and takes `--api-version 7.1-preview`. A longer form such as `7.1-preview.4` breaks the extension.
- `az rest` uses only the `az login` account. With a token stored by `az devops login` it fails with TF400813, so the factory never uses it.
- A work item update through REST is a JSON Patch with content type `application/json-patch+json`, which `az devops invoke` cannot send. The `batch` resource takes it inside a plain JSON POST: a list of requests, each with `method`, `uri`, `headers` and `body`.
- A batch answers with one `code` and `body` per request. `az` exits 0 whatever the codes are, so the host reads them. A missing work item fails the whole call instead.

### Azure DevOps: assignee, state and tag writes

- The factory claims a work item with `az boards work-item update --id N --assigned-to me`. The extension resolves the literal `me`, in any case, to the signed-in identity.
- An empty `System.AssignedTo` unassigns.
- No call that the factory can make names the signed-in account, so a JSON Patch cannot claim. Only `--assigned-to me` can.
- `az boards work-item update` takes `--id` only, with no project flag.
- Every flag of the command becomes a JSON Patch `add` on the field. The command never sends `replace`, `remove` or `test`.
- One update can carry assignee, state and fields together. Each update creates a revision, single-field updates are the leading cause of rate limiting, and REST updates stop at 10,000 revisions per work item.
- There is no atomic claim through the CLI. The REST update accepts a `{"op":"test","path":"/rev","value":N}` step that fails the update when the work item changed since revision N. The `batch` resource then answers with the code 412.

Settled when the first Azure DevOps write shipped:

- The host reads the work item again once the worktree is cut, right before the first write, since the fetch before the cut can take long. On either tracker, one that was taken or closed meanwhile gets no run.
- A run start makes at most two updates. The first is one CLI command with the claim and the state, so a refused state leaves nothing written. The second replaces the tags, and only a run start with a ready tag needs it.
- Every update after the claim is a JSON Patch that begins with the `/rev` test. On 412 the host reads the work item again, checks that the change still applies, works it out afresh and tries again, three times at most. A tag that someone adds at the same moment survives that way.
- A write that fails can have gone through. So when a run start fails, the host reads the work item and takes back what it finds there: its claim, its state and the ready tags. It leaves an assignment or a state that someone else set since. When the state cannot go back, the claim and the tags still do.

Tags:

- `System.Tags` is one string field, with tags separated by a semicolon and a space, for example `"Tag1; Tag2"`.
- The CLI has no per-tag add or remove flag. `--fields "System.Tags=<tag>"` sends `add`, which merges with the existing tags.
- So the CLI can add a tag but cannot remove one. A JSON Patch `replace` on `/fields/System.Tags` with the full list does both. It works on a work item without tags too, and an empty list clears them.
- A tag holds 400 characters or fewer and no comma or semicolon. A work item holds at most 100 tags. Tags are case-sensitive.
- Creating a tag that does not exist yet needs the project-level "Create tag definition" permission.

### Azure DevOps: text fields and comments

- Large text fields (Description, Acceptance Criteria, Repro Steps) default to HTML, including for work items created through the API.
- Markdown is opted into per work item and per field. Through REST this is an extra patch operation that sets `/multilineFieldsFormat/<field reference name>` to `Markdown`.
- A field saved as Markdown cannot go back to HTML.
- `az boards work-item update --description` sends no format operation, so Markdown written through the CLI lands in an HTML field. Writing Markdown needs the REST patch.
- `az boards work-item update --discussion` writes a comment to `System.History`.
- A POST to the `comments` resource with the query parameter `format=markdown` writes a Markdown comment. Without it the text is stored as HTML.
- Long text fields hold up to 1 million characters.
- A read returns `multilineFieldsFormat`, which names the fields that hold Markdown. A field it does not name is HTML.
- A read returns the quotes of a Markdown field as `&quot;`. The host turns them back into quotes.

**Unverified:** the `multilineFieldsFormat` patch and its one-way nature; these come from a search summary of a blog post, not from a page read in full.

Reading comments:

- The comments of a work item are one flat list. Microsoft's reference gives a comment no parent and no replies.
- A GET of the `comments` resource answers one page, and its `continuationToken` asks for the next. The last page has none. The host reads every page, the oldest comment first with `order=asc`, and leaves out one with `isDeleted`.
- Each comment has a `format`, `markdown` or `html`. The quotes of a Markdown one go through the same change as those of a field.
- A comment has no web page of its own that the reference names, so the Threads tab links none.

**Unverified:** this list, which comes from Microsoft's reference and was not run: that comments are flat, the paging with `continuationToken`, `order=asc`, and `&quot;` in a Markdown comment. Only `format` was seen in an answer.

### Azure DevOps: pull requests

Links:

- `az repos pr create --work-items N` links at creation. `az repos pr work-item add --id P --work-items N` links later.
- The link is stored on the work item as an `ArtifactLink` relation with the name `Pull Request` and the URI `vstfs:///Git/PullRequestId/{projectId}%2f{repositoryId}%2f{pullRequestId}`. The separators arrive encoded.
- The factory finds a work item's pull requests by reading its relations, keeping each `ArtifactLink` whose URL contains `/Git/PullRequestId/`, and taking the last URL segment as the pull request id.
- The link names the repo of the pull request only by its id. So the host stores the id of a project's own repo with the project: the field `id` of `az repos show`, a call that the auth check of each save makes anyway. See Holding.
- A stored project can lack the id, because that call failed or because an older version saved it. The host then reads the id only while a project of another repo has the same Tracker URL. It does so before the project's own poll, and before a save that puts another project on that Tracker URL is stored.
- A failed read is logged and fails neither the poll nor the save. The next poll tries again. The save makes these reads during its auth check and side by side, so they take no longer than one `az` call may. See Backend.
- A save that gives the project another repo drops the stored id. A repo that was deleted and made again under the same name keeps the old id in the factory until the project is saved again, so its pull requests belong to no project.
- **Unverified:** that the `id` of `az repos show` is the repository id in the link. The live case is `a_pull_request_link_names_its_repo_by_the_id_that_the_repo_has`.
- `az repos pr work-item list --id P` reads the reverse direction.
- `az repos pr list --source-branch <branch> --status all` finds pull requests by branch with no link.

Draft state and status:

- `isDraft` is a boolean on the pull request. `status` is `active`, `abandoned` or `completed`.
- `az repos pr update --id P --draft false` publishes a draft, and `--draft true` returns it to draft.
- Each poll lists the active pull requests of every project that a linked pull request is in, 100 per call. Both `az repos pr list` and `az repos pr show` print `isDraft`. A linked pull request that is not in the list is not open. Neither is one in a project that was deleted or that the dev may not read, which `az` reports as `VS800075`. The factory logs such a project once and does not ask about it again until it restarts. Any other error fails the poll.
- An `az` that crashes prints a Python traceback after the `ERROR:` line that says why. The factory keeps only that line as the error.
- The list says nothing about a merge. For a work item with a factory worktree and no open pull request, the host runs `az repos pr show --id P` for each linked pull request that the project counts, on every poll, until it has stored the merge or the teardown waits. `completed` is merged, and `lastMergeSourceCommit.commitId` is the last commit of its branch. An abandoned one is not merged. Once all of those are merged, it makes the same call for each closed one that can still count after the first good poll of another project. While the teardown waits for that poll, the host keeps what it read of the merged ones in memory and does not read them again, since a merge is final. It reads one that is abandoned, or whose read failed, again on each poll, since that one can still be merged. See Teardown.
- **Unverified:** that a completed pull request still has its `lastMergeSourceCommit` after its branch is deleted.

Review threads and the clip:

- Each pull request thread has a `status` on the REST threads endpoint, reachable with `az devops invoke --resource pullRequestThreads`. One call returns them all. `active` and `pending` are unresolved. A deleted thread, and one that Azure DevOps wrote itself, which has no status, are left out. See Rework.
- The call names the project and the repository by their ids, which the pull request link on the work item holds, so a new name of either breaks no poll.
- The Threads tab also shows the resolved threads: those with the status `fixed`, `wontFix`, `closed` or `byDesign`. It leaves out deleted threads and comments, and every thread in which only Azure DevOps wrote. Its links to a pull request have the ids in place of the names. **Unverified:** that the web page opens under the ids.
- A reply is a new comment in the thread, with comment 1 as its parent. The call sends no status, so the thread stays as open as it was. See Commands and consent.
- The clip is uploaded through the pull request attachment endpoint and linked from the comment of a new thread with the status `closed`. See Pipeline.
- `az` cannot send a file that is not text: `az devops invoke` reads its `--in-file` as JSON, and `az rest` as text. So `curl` uploads the clip, with a token from `az account get-access-token` that it reads from stdin. A login through `az devops login` alone has no such token.
- That token is for the tenant of the default subscription. When Azure DevOps refuses the login (401, 403 or a sign-in page), or `az` has no token for that tenant, the host tries each other tenant of `az account list` once, as the azure-devops extension does. Any other refusal ends the upload. When every tenant fails, the Notice shows the first error.
- `curl` does not read `~/.curlrc`. Its proxy settings come from the environment.

**Unverified:** the upload of an attachment and the thread that links it, with the repository named by its name and not by its id, and how a refused login is answered; all are from the documentation and were not run live.

**Unverified:** the reply in a thread, and that it leaves the thread's status alone; both are from the documentation and were not run live.

**Unverified:** the thread `status` field; it is from the documentation and was not tested live.

**Unverified:** the size limit of a pull request attachment, and whether a clip plays inline there or only downloads.

Side effects the factory must expect:

- Completing a pull request can move its linked work items, through the option "Complete linked work items after merging" (`--transition-work-items` in the CLI). It skips work items already Resolved or Completed and work items blocked by rules.
- A state keyword before `#ID` in a pull request description, such as `Fixes #456`, also moves the work item.
- The tracker state can therefore change with no write by the factory.

### Azure DevOps: rate limits

- There is no fixed request quota. The limit is 200 throughput units (TSTUs) per user in any sliding five-minute window, where one unit is the average load of a typical user over five minutes.
- Over the limit, requests are delayed by up to 30 seconds, then blocked with HTTP 429 and error TF400733.
- The response headers are `Retry-After`, `X-RateLimit-Resource`, `X-RateLimit-Delay`, `X-RateLimit-Limit`, `X-RateLimit-Remaining`, `X-RateLimit-Reset` and `X-RateLimit-Cost`.
- The cost of a call cannot be computed in advance. One narrow query plus one batch read per poll is far below an interactive user's load; this is an estimate, not a documented figure.

**Unverified:** whether any `az` command surfaces the rate limit headers.

### GitHub: issue states

- `state` is `open` or `closed`.
- `state_reason` is `completed`, `not_planned`, `duplicate`, `reopened` or null.
- There is no in-progress state. The factory derives in progress from the assignee. See Work items and local state.

### GitHub: listing issues

- `gh issue list` defaults to open issues and to a limit of 30. `--limit` raises it and `--state {open|closed|all}` widens it.
- Its filters are `--label` (repeatable, all must match), `--assignee`, `--author`, `--milestone`, `--type` and `--search`.
- Its JSON fields include `number`, `title`, `state`, `stateReason`, `labels`, `assignees`, `updatedAt`, `closedByPullRequestsReferences` and `issueType`.
- The REST endpoint `repos/{owner}/{repo}/issues` takes `state`, `labels`, `assignee` (a login, `none` or `*`), `sort`, `since` and `per_page`.
- `since` returns only items updated after the given ISO 8601 time.
- `per_page` defaults to 30 and has a maximum of 100.
- The REST endpoint also returns pull requests. An entry with a `pull_request` key is a pull request, not an issue.
- `gh api` sends fields as a POST body unless `--method GET` is given.
- A conditional GET with `If-None-Match` and the last `etag` returns 304 when nothing changed, and a 304 does not count against the primary rate limit. `gh api -i` prints the status line and headers, including `etag`.

**Unverified:** how `gh api` reports a 304 response (exit code and output).

Related issues:

- An `Issue` has `parent`, `subIssues`, `blockedBy`, `blocking` and `duplicateOf` in GitHub's public GraphQL schema. Each related issue has a `number`, `title`, `url`, `state` and `issueType`, which is null in a repo without issue types.
- One `gh api graphql` call reads them all when the Overview tab opens. It takes the first 100 of each list, and `totalCount` tells how many more there are. The poll reads none of them.
- A related issue can be in another repository, so its `url` tells which one it is.

**Unverified:** these fields against the live API, and how it reports a related issue that the dev may not read. The host counts an entry that comes back empty among those that are in the tracker only.

### GitHub: assignee and label writes

- `gh issue edit N --add-assignee "@me"` assigns the dev, and `--remove-assignee "@me"` unassigns.
- An issue holds up to 10 assignees. Adding one does not replace the others.
- Labels are separate objects, added and removed one by one with `--add-label` and `--remove-label`.
- `gh label create "<name>"` creates a label and fails when it exists. With `--force` it changes the color and description of an existing one, so the host never uses that.
- Adding a label that the repo lacks fails. `gh issue edit` sends the added labels, the removed labels and the assignees as separate API calls at the same time, so with several flags it can half succeed. Both were read in the source of `gh` 2.108.0 on 2026-12-23. The host therefore gives each `gh issue edit` one flag.
- The factory creates a triage label the repo lacks the first time a command sets it, then sets it. Nobody creates the labels ahead of time.
- A write that fails can have gone through. So when a run start fails, the host takes back the failed write too: it unassigns the dev and adds the ready tags again. `gh` does not refuse to remove an assignee who is not there or to add a label that is already there, read in the same source on 2026-12-26. **Unverified:** that GitHub itself accepts both.
- There is no atomic claim. GitHub has no compare-and-set for assignees or labels, and conditional requests are not supported for writes.
- GitHub asks for at least one second between mutating requests.

### GitHub: pull requests

Links:

- A closing keyword in the pull request description links the pull request to the issue: `close`, `closes`, `closed`, `fix`, `fixes`, `fixed`, `resolve`, `resolves` or `resolved`, in any case, followed by `#N`.
- Keywords count only when the pull request targets the default branch.
- Merging a linked pull request into the default branch closes the issue.
- A keyword in a commit message closes the issue on merge but does not list the pull request as linked.
- A manual link from the Development sidebar and a pull request from a branch created for the issue also count as links.
- `gh issue view N --json closedByPullRequestsReferences` reads the linked pull requests of an issue. `gh pr view P --json closingIssuesReferences` reads the reverse direction.
- `gh pr list --head <branch> --state all --json number,isDraft,state` finds pull requests by branch with no link. It does not support the `owner:branch` form.

- `closedByPullRequestsReferences` lists open pull requests only by default. With `includeClosedPrs: true` it also lists merged and closed ones, each with `state` `OPEN`, `CLOSED` or `MERGED`. This was checked against this repository on 2026-12-18.
- The link of a pull request, `https://github.com/<owner>/<repo>/pull/N`, names its repo. The factory compares that with the repo of each project, so it makes no call for it. See Holding.
- `headRefOid` is the last commit of the pull request's branch. It stays after a squash merge that deleted the branch. This was checked against this repository on 2026-12-25.

Draft state:

- `gh pr view P --json isDraft,state,mergedAt` reads the draft state and tells merged from closed.
- In REST, `draft` is a boolean, `state` is `open` or `closed`, and `merged_at` is set on a merged pull request.
- `gh pr create --draft` opens a draft. `gh pr ready P` publishes it, and `gh pr ready P --undo` returns it to draft.
- Draft pull requests depend on the plan: public repos on Free, public and private repos on Team and Enterprise Cloud.
- A draft pull request cannot be merged.
- `gh pr ready` takes the link of a pull request, which names its repository too. The poll reads that link with the state and the draft flag.

**Unverified:** that a published pull request goes back to draft through the CLI; the command is read from the source of `gh` and was not run.

Review threads and the clip:

- Each review thread has `isResolved`, read with `gh api graphql --paginate`, 100 threads per page with the first 100 comments of each. This was checked against the live schema. `--paginate` pages one list only, so a thread also gives its `totalCount`, and the Threads tab says how many comments it does not show. See Rework.
- The comments of an issue are one flat list: `IssueComment` has no field for a parent or a reply in the live schema. They are read with `gh api graphql --paginate`, 100 per page, and shown in the order of the answer.
- The comments on a pull request's conversation and the texts of its reviews are in no review thread, so the Threads tab does not have them.
- A reply goes in with the mutation `addPullRequestReviewThreadReply`, which takes the thread's own id. The fields were checked against the live schema. `gh` reads the text from stdin with `-F body=@-`. See Commands and consent.
- `gh pr comment --attach` uploads a clip to a pull request comment, and the clip renders as a player. See Pipeline.
- The web editor's upload limits for a clip are 10 MB in a repo whose owner is on a free plan and 100 MB in a repo whose owner is on a paid plan.

**Unverified:** the reply mutation was not run live. While the dev has a review of their own pending on the pull request, the reply may join it, and then nobody else sees it until the dev submits that review.

**Unverified:** the size limit of `gh pr comment --attach`, assumed to match the web editor's.

### GitHub: rate limits

| Limit | Value |
| --- | --- |
| REST, authenticated user | 5,000 requests per hour |
| REST secondary | 100 concurrent requests; 900 points per minute (a GET costs 1, a mutation 5); 80 content-creating requests per minute and 500 per hour |
| GraphQL | 5,000 points per hour; 2,000 points per minute secondary; a query costs at least 1 point, a mutation 5 |
| Search API | 30 requests per minute; 1,000 results per search |

- Over the limit, REST answers 403 or 429 with `x-ratelimit-remaining: 0`, and the caller honors `retry-after`. GraphQL answers 200 with an error body.
- The headers are `x-ratelimit-limit`, `x-ratelimit-remaining`, `x-ratelimit-used`, `x-ratelimit-reset` and `x-ratelimit-resource`.
- Each REST call made on every poll at the 60 second interval costs 60 requests per hour, 1.2 percent of the hourly budget, before any saving from 304 responses.

**Unverified:** which API (REST, GraphQL or Search) each `gh` subcommand uses. If `gh issue list --search` uses the Search API, the limit of 30 per minute applies to it.

### Polling, not push

- The factory polls both trackers. See Backend for the interval and the loop.
- It uses no webhooks and no service hooks, because both need an endpoint the tracker can reach, and the factory has none: it answers at the desk and on the dev's tailnet only.
- Polling is cheap on both trackers for one user, and on GitHub an idle poll with a conditional request is free.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [Tracker facts for Azure DevOps and GitHub](https://github.com/kurokeita/agents_farm/issues/4), [Local state model and its derivation](https://github.com/kurokeita/agents_farm/issues/6), [Board transitions and what each one triggers](https://github.com/kurokeita/agents_farm/issues/7), [Project configuration schema](https://github.com/kurokeita/agents_farm/issues/11), [Backend architecture: persistence, polling and realtime channel](https://github.com/kurokeita/agents_farm/issues/12), [Autonomy and consent boundaries](https://github.com/kurokeita/agents_farm/issues/13), [Board layout with inbox and transcript panels](https://github.com/kurokeita/agents_farm/issues/15), [Rework after the draft](https://github.com/kurokeita/agents_farm/issues/16), [Browser test stages: sign-in and clip attachment](https://github.com/kurokeita/agents_farm/issues/23), [How the factory itself is tested](https://github.com/kurokeita/agents_farm/issues/24)

## Work items and local state

### Work item model

- A work item is one unit of work owned by a tracker. The factory never owns a work item. It only reads and updates it.
- Product Backlog Item, Bug, Task and Issue are one work item model. The kind is a display attribute only.
- Every kind follows the same rules.
- The factory reads four tracker facts for each work item: its state, its tags or labels, its assignee and its linked pull requests.
- The rules read these triage tags: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human` and `wontfix`. The strings are the same on both trackers (an Azure DevOps tag, a GitHub label), exactly as the triage skill writes them.
- The factory reads no comments to derive a state.

### Local state is derived, never stored

- A work item's local state is a pure function of its tracker facts plus the factory's runs.
- The factory recomputes it on every poll and on every refresh of one work item. See Backend.
- The factory stores only what a tracker cannot know: its runs. A restart or a manual edit in the tracker therefore leaves nothing to reconcile.
- Every local state must be provable from tracker facts and runs. A state the trackers cannot express needs a new tracker fact, for example a tag, not a local column.
- No command sets a local state. See Commands and consent.
- A plot's place on the farm is not local state. See Farm view.

### The rule list

One rule list covers every work item of every kind on both trackers. The rules are checked in order and the first match wins.

| # | Result | Evidence |
| - | ------ | -------- |
| 0 | Hidden | Azure DevOps state in the Removed category; GitHub closed as not planned or as a duplicate; tag `wontfix` |
| 1 | Done | Azure DevOps state in the Completed category; GitHub closed as completed or with no reason |
| 2 | Ready-for-merge | The work item has linked open pull requests and none of them is a draft |
| 3 | Drafted | Any linked open pull request is a draft |
| 4 | Working | The work item has a run past the triage stage |
| 5 | Triaging | The work item has a run in the triage stage |
| 6 | Ready-for-human | Tag `ready-for-human` |
| 7 | Ready-for-agent | Tag `ready-for-agent` |
| 8 | Needs-info | Tag `needs-info` |
| 9 | Working, with the "no agent" flag | The tracker reports the item in progress and it has no run: Azure DevOps state in the In Progress or Resolved category; GitHub open and assigned to anyone |
| 10 | New | Everything else, including tag `needs-triage` and no triage tag |

There are nine local states: New, Needs-info, Ready-for-agent, Ready-for-human, Triaging, Working, Drafted, Ready-for-merge and Done. Hidden is not a local state.

### Precedence

- The furthest progress wins, so a stale tag never pulls a work item backward.
- Hard evidence (a closed state, a pull request, a run) beats a triage tag.
- A triage tag beats the bare tracker state. A sprint-committed or pre-assigned item tagged `ready-for-agent` is Ready-for-agent. An in-progress item tagged `needs-info` is Needs-info.
- When a work item carries several triage tags, the furthest wins: `ready-for-human`, then `ready-for-agent`, then `needs-info`.
- Only open linked pull requests count, and of those only the ones that the project counts. See Holding. A merged pull request on a still-open work item does not make it Done. The item falls back to its other evidence.
- A work item whose pull requests are open stays Drafted or Ready-for-merge while a rework run works on it, because rows 2 and 3 come before row 4.
- Only a run in a stage counts for rows 4 and 5. A run that is paused stays in its stage, so the work item keeps its local state: Triaging or Working, or Drafted or Ready-for-merge for a rework run. Nothing rolls back.
- A work item whose Plant waits for a farmhand stays in the seed bag. A run that has already started and waits stays in its stage, as a paused one does. See Run lifecycle.
- A run that ended or was stopped no longer counts. The work item derives from what is left.
- A triage run on a Needs-info item makes it Triaging by row 5 while the `needs-info` tag is still on it. A triage run that stops with no outcome leaves the item Needs-info.
- `needs-triage` gets no state of its own. `needs-triage` asks for evaluation and `needs-info` means waiting on the reporter. Needs-info exists because it is the only thing in the seed bag that tells a never-triaged item from one that waits on the reporter.
- The factory does not detect or flag that the reporter replied, and it re-triages nothing unasked.

Which tags the factory removes or sets, and when, is in Commands and consent.

### Hidden

- A Hidden work item has no local state and does not appear on the farm.
- Hidden outranks every other rule, including Done, a pull request and a run.
- What happens to a run whose work item becomes Hidden or Done is in Run lifecycle.

### Flags

A flag says who is acting on a work item. It sits on top of the local state and is never a state. There are three flags.

- **agent active:** the work item has an unfinished run, whether the run is Waiting, Running or Paused. See Run lifecycle for the run states.
- **waiting on you:** the work item has an open inbox entry of any kind: a Question, a Notice or a Proposed reply. See Inbox. An outside session of the work item that waits for the dev sets the flag too, with no inbox entry and no push. See Outside sessions.
- **no agent:** the work item is Working by row 9: the tracker reports it in progress and it has no unfinished run. The flag is absent while an outside session stands on the plot, and comes back when the last one ends.

The marker for unresolved review threads on Drafted and Ready-for-merge items is not a flag.

### Ownership

- Ownership comes from the assignee. It is one of mine, unassigned or other.
- "Me" is the account the project's CLI is logged in as. The factory reads it at each poll.
- A GitHub issue with several assignees is mine when I am one of them.
- An unassigned work item takes every command a work item of mine takes. Plant claims it. Hide others' items never hides it.
- An unassigned work item that is in progress has no plot, unless it has an unfinished run, a run start on its way or a factory worktree. Without a plot it shows in the Market when it is Ready-for-merge, and nowhere when it is Triaging, Working or Drafted. It stays in the seed bag and the warehouse in the other local states. See Farm view and Reviewing pull requests.
- A work item owned by another person that is in progress gets no plot for its local state. In Ready-for-merge it shows in the Market, and stands on a plot for the length of a review. In Triaging, Working and Drafted it is shown nowhere: it gets no plot and no row. See Farm view for the one other exception, a work item that went to another assignee while it had a factory worktree.
- Ownership never changes the local state. Work items owned by others derive by the same rules.
- Ownership decides whether the factory may act on the work item.
- A work item owned by another person is read-only: it takes no command, Run setup again, Resume, Retry stage and Delete transcripts included. Tear down still works on the kept worktree of a work item that went to another assignee, and Pause and Stop work until the next poll stops its run.
- One group of commands is the exception: those of a review. In Ready-for-merge, a work item owned by another person takes Review on each of its pull requests. While it stands on a plot for a review it also takes Pause, Resume, Stop, Retry stage and feedback on the review run, Post review and Discard on the review draft, and Delete transcripts of the review. It takes nothing else. See Reviewing pull requests.
- The Hide others' items filter removes work items owned by others from view, their rows in the Market included. See Farm view.
- The claim the factory makes on a work item when a run starts is in Commands and consent.

### Holding

Several projects can read one tracker, each for its own repo. A hold keeps two of them from working on the same work item.

- A project holds a work item while one of these is true:
  - It has an unfinished run for it or a worktree for it. A waiting Plant counts, and so does a teardown that is not over.
  - The project lists the work item, and a linked pull request of it is in the project's repo, open or closed. So the hold stays after a merge, for as long as the link is there.
- A work item that nobody holds is in every project that reads it. A held one is only in the projects that hold it. Any other project on the same Tracker URL gives it no plot, no seed and no warehouse row, and no count there includes it. The scopes of the projects do not matter for a run or a worktree.
- For a held work item, a project that does not hold it refuses a run start and every action of the Move to menu. The error names a project that holds it and says why: that project has an unfinished run or a worktree for it, or a linked pull request is in its repo.
- A work item that two projects hold shows in both, for example one with a pull request in each repo. Neither of them starts a run on it or moves it while the other one has an unfinished run.
- Of two run starts at once in two projects, one wins and the other is refused. A move in one project refuses a run start and a move in the others until it is through.
- When the last hold ends, the work item is back in every project that reads it, in the state that the rule list gives it. The end of a run or a worktree shows at once, and a removed link at the next poll of each project.
- A run that a changed Tracker URL left behind takes no work item out of the other projects, since its own project no longer shows it. They still refuse a run start and a move for it until that run is over.
- Holds are worked out from the stored runs, the worktree folders and the linked pull requests each time, and never stored.
- An inbox entry that a project raised before stays there until it closes.

**Which pull requests a project counts.** Each project leaves out the linked pull requests of the others:

- A pull request belongs to the project of its repo when that project has the same Tracker URL and lists the work item. Every other project leaves it out. For a Hidden work item, which no project lists, the repo alone decides.
- A pull request that belongs to no project counts in every project and holds the work item for nobody. Its repo can be one that is no project of this factory, or one that the factory cannot tell yet.
- The pull requests that a project counts are the only ones that it uses for Drafted and Ready-for-merge, the review threads and the Threads tab, Publish and Un-publish, and the teardown after a merge.
- So a project writes nothing to the pull requests of another project, and a merge in one repo ends no worktree of another.

**When a project takes notice of a pull request:**

- Each project goes by its own last poll. A run start and a move read the work item again first, so they refuse one whose pull request no poll has seen yet. For a waiting Plant that ends in a "not started" Notice. A refused move also takes the work item off the farm at once, and a refused run start leaves it there until the next poll.
- A project lists a work item when its last good poll had it. Until the first good poll after a start, or after a new Tracker URL or scope, the factory takes it that the project lists every work item. No unasked teardown starts on that guess. See Teardown.
- No run start and no move goes by that guess either, when a linked pull request can still count after that poll and the work item could be planted, started or moved without it. An open one can still take the work item out for review. A closed or merged one changes nothing, unless it is what holds the work item for the other project.
  - A click on Plant, Start work, Send back or a triage tag move is refused at once: "#41 waits for the first good poll of Web: until then nobody knows whether a linked pull request counts for this project". It gets no place in the waiting line and writes nothing. A work item that is hidden on the guess keeps the refusal of a held one.
  - A waiting Plant keeps waiting and holds no farmhand. After that poll it gets in line again and starts, or ends with a "not started" Notice that gives the reason. The dev can un-plant it at any time. When only the read just before its start brings the pull request, as also after a new scope of its own project, it ends with a Notice at once, as above.
  - Like the wait of a teardown, this one has no time limit. The other project needs a good poll, or has to be removed.
  - Fix, Publish and Un-publish do not wait: they are for a work item that is out for review by a pull request that counts in any case.
- So with two area paths on one Tracker URL, a work item of one area with a pull request in the other project's repo is hidden after a start until the other project's first good poll. It can come back on another plot.
- An Azure DevOps project that does not know the id of its own repo yet hides no work item because of a pull request. See Trackers.
- While that id stays unknown because `az repos show` keeps failing, the factory keeps working and refuses no run start, Publish or Un-publish for that reason. Until the id is known, the pull requests of that project's repo count in every project on the Tracker URL that lists the work item. So another project can publish them, or start a run on a work item that the project holds only by a pull request, and a merge of one of them counts for that other project's teardown.
- A repo that gets a new name on GitHub no longer matches the links to its pull requests. They then belong to no project until the clone's `origin` has the new name and the project is saved again.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [Local state model and its derivation](https://github.com/kurokeita/agents_farm/issues/6), [Local state model and its derivation, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/6#issuecomment-7814612871), [Needs-info derivation](https://github.com/kurokeita/agents_farm/issues/18), [Board transitions and what each one triggers](https://github.com/kurokeita/agents_farm/issues/7), [Board transitions and what each one triggers, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/7#issuecomment-7814613412), [Pipeline stages and per-project switches, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/9#issuecomment-7803244707), [Stage failure, resume and restart recovery](https://github.com/kurokeita/agents_farm/issues/10), [Backend architecture: persistence, polling and realtime channel](https://github.com/kurokeita/agents_farm/issues/12), [Board layout with inbox and transcript panels](https://github.com/kurokeita/agents_farm/issues/15), [Concurrency and cleanup of runs and worktrees](https://github.com/kurokeita/agents_farm/issues/20), [Plot lifecycle and farm growth](https://github.com/kurokeita/agents_farm/issues/25)

## Commands and consent

### How a command works

- A command never sets a local state. It issues a tracker write or a run start, and the work item settles where the next derivation puts it.
- The work item shows as pending in the target state until that derivation.
- A failed write returns the work item to where it was and shows the error.
- The error of a Plant or Start work goes away once the work item has a newer run: the factory can take up a start whose answer never reached the page.
- The host makes every tracker write of a command itself. No agent is involved.
- See Work items and local state for the work items that take no command.
- The dev gives commands in these places:
  - the top bar: Refresh of the project in view;
  - the seed bag: Plant on a seed, a seed's Move to menu, and the un-plant of a waiting seed;
  - the detail pane: the Move to menu, Start work, Take over, Fix, Review, Post review, Discard, Pause, Stop, Resume, Retry stage, Continue, Tear down, Run setup again, Refresh and Delete transcripts;
  - the inbox: an answer to a Question, a Notice's buttons, and Post or Skip on a Proposed reply;
  - the Tracker tab of Settings: Remove project.
- See Rework for Fix. See Outside sessions for Take over. See Reviewing pull requests for Review, Post review and Discard. See Run lifecycle for Pause, Stop, Resume, Retry stage, Continue, Tear down and Run setup again. See Backend for Refresh and Delete transcripts. See Inbox for Post and Skip. See Projects for Remove project.
- No shortcut and nothing in Search gives a command on a work item. See Keyboard and Search.

### Plant

Plant starts a run on a seed. Each seed in the seed bag has a Plant button.

| Seed state | What Plant starts |
| - | - |
| Ready-for-agent | A working run, with no question. |
| Needs-info | A triage run, with no question. |
| New | The dev chooses: run triage or start work. |
| Ready-for-human | The dev chooses: run triage or start work. |

- Every Plant that starts a run opens the run settings first. See Pipeline.
- See Run lifecycle for when Plant is refused and for the waiting line at the farmhand limit.
- See Farm view for what the dev sees after a Plant at the farmhand limit.
- A Plant at the farmhand limit writes nothing to the tracker. The run-start writes below happen when a farmhand starts the run.
- The dev can undo a Plant while the seed waits in the seed bag. The undo is Stop on the waiting run: it takes the run out of the waiting line and undoes nothing on the tracker.

**Start work.** A Working item with the "no agent" flag sits on a plot and has no Plant button. Its detail pane offers Start work. Start work opens the same run settings as Plant and starts a working run, which reuses a kept worktree if one exists.

Start work is refused while an outside session is tied to the work item. The dev takes the session over, or ends it first. See Outside sessions.

**Take over** starts a working run from an outside session. It makes the writes of a working run start below. See Outside sessions.

**A triage run start** makes these writes:

- The host claims the work item.
- The host removes any ready tag (`ready-for-agent`, `ready-for-human`).
- The host does not remove `needs-info`. The run makes the item Triaging by precedence, and the triage skill replaces the tag with its outcome.
- The host writes no tracker state.

**A working run start** makes these writes, before the first stage and with no agent:

- The host claims the work item.
- The host removes any ready tag.
- The host moves an Azure DevOps work item to the first state in the In Progress category that its kind has, in the order of the process. An item already in that category keeps its state. GitHub has no such state, so the claim is the only write there besides the tag removal.
- If a transition rule blocks the move, or the kind has no In Progress state, no run starts and the error shows.

  **Unverified:** the error an API caller receives when an Azure DevOps rule blocks a state transition. The error for a state that does not exist was checked.

**A rework run start** claims the work item and removes any ready tag. It writes no tracker state on either tracker, so an Azure DevOps work item keeps the one it has.

See Pipeline for the stage a working run starts at, and Run lifecycle for worktree creation.

**Triage does not continue.** A triage run that ends with `ready-for-agent` leaves the work item in Ready-for-agent. A working run always needs its own Plant.

### Move to menu

The detail pane has a Move to menu. It carries the three actions below, and each asks for a confirm. In a window less than 750 pixels wide a confirm is a bottom sheet that closes only by its buttons. See Phone layout. A seed's Move to menu also carries the triage tag actions, which ask for none. See Setting a triage tag.

| Action | From | What the host does |
| - | - | - |
| Publish | Drafted | Publishes every draft pull request of the work item. The confirm exists because publishing notifies reviewers and that cannot be taken back. |
| Un-publish | Ready-for-merge | Turns every open pull request of the work item back into a draft. |
| Send back to the bag | A Working item, or a Needs-info item the tracker reports in progress, with no open pull request | Removes the ready tags. For an item the tracker reports in progress it also moves an Azure DevOps item to its first Proposed category state, or unassigns the dev on GitHub. |

- The menu shows only the actions that apply to the work item. While tracker writes are off it shows them disabled and says why.
- These actions see only the pull requests that the project counts. So Publish and Un-publish never change one that belongs to another project, and their confirms say so. See Holding.
- If a publish or un-publish call fails, the work item returns to where it was with the error, and the pull requests already changed stay changed. The host reads the work item again after a failure too, so one that was partly un-published shows as Drafted.
- A work item with an unfinished run refuses these actions and the triage tag actions, a paused or waiting run included.
- On Azure DevOps, Send back to the bag changes only the state. The assignee stays, and the confirm says so. A kind without a Proposed state gives an error.
- On GitHub, Send back to the bag unassigns only the dev. An item with other assignees stays with them, in progress, and is no longer the dev's to act on. The confirm says so.
- An item that Send back applies to never has a ready tag, since a ready tag comes before the assignee in the rule list. Nothing is left to remove there.
- An item with an open pull request is not sent back. The dev first closes the pull request on the tracker.
- No agent ever publishes or un-publishes.
- Sending an item back removes only the ready tags. An item that still carries `needs-info` then derives to Needs-info.

**Unverified:** that a published GitHub pull request goes back to a draft with `gh pr ready --undo`, which is known from help text only. The Azure DevOps command was run on the scratch project.

### Setting a triage tag

- The Move to menu of a seed offers Ready-for-agent, Ready-for-human and New. The first two set that ready tag. New removes the ready tags. None of the three asks for a confirm.
- It leaves out what would change nothing: the state the seed is in, and New for a seed with no ready tag.
- A seed whose ready tags are removed derives from what is left: Needs-info when it still carries `needs-info`, or Working when it is assigned.
- The farm has no drag and drop.
- Setting a ready tag on a work item removes the other triage tags, `needs-info` included.
- Setting a ready tag starts no run.

### Claims

- A claim is the host assigning the work item to the dev when a run starts.
- The run remembers a claim it made, so the factory can release exactly that claim.
- An assignment made by hand before the run is never released.
- A paused run keeps its claim.
- The factory releases the run's claim in two cases:
  - A triage run ends without a ready tag. The item then derives to New, or to Needs-info when the run ended with the `needs-info` tag.
  - The dev stops the run. See Run lifecycle.
- When the host cannot read the work item or release the claim at the end of a triage run, the run pauses, so the claim is not forgotten.
- A run stopped by an outside edit of its work item never releases its claim. The factory writes nothing back to the tracker in that case.

### What a run start consents to

Starting a run is the dev's consent for that run's writes. No further prompt appears for any of them. All of them can be undone, but for the one write of a review run's start.

| Actor | Writes the run start authorizes |
| - | - |
| Host | The claim, ready-tag removal, the Azure DevOps move to In Progress, claim release, one pull request comment with the clip, creation of a triage label a GitHub repo lacks |
| Triage agent | The triage tag, creation of that label when a GitHub repo lacks it, comments on the work item |
| Working agents | Commits in the worktree, push of the run's own branch, one draft pull request, the work item link |
| Rework agents | More commits pushed to the same branch |
| Host, at the start of a review run | Adding the dev as a reviewer on the pull request. Nothing on a pull request that the dev wrote. |
| Review agents | Nothing |

- The Plant, Fix or Take over click is the human decision that external actions need. It covers only writes that can be undone. The writes that cannot be undone stay with the dev.
- The Start review click is the one exception. Its write, which adds the dev as a reviewer on the pull request, may notify the author and cannot be taken back. So the review dialog says so in a consent line, above its buttons. See Reviewing pull requests.
- Three things wait for a click of their own: a reply to a review thread, publishing a pull request, and Post review. The run start covers the clip comment and the triage agent's work item comments.
- Every stage prompt carries a fixed line: the run start already approved this run's branch, commits and push.
- A headless agent loads the dev's own instruction files and hooks as an interactive session does. A user rule or hook that asks before each commit would turn every commit into a question.

  **Unverified:** that a headless agent loads user and project instruction files, hooks and skills; this is from the documentation and was not tested. The project's hooks load only for an agent that starts in the folder that holds them in its `.claude/settings.json`. See Agent runner.
- The factory does not use the flag that skips those files, because that flag also drops skills and needs an API key.
- See Projects for the environment variables that switch such a hook off.

### Review threads

- No agent writes a pull request comment, a reply or anything else on a pull request thread.
- The host posts the clip, as it posts a reply the dev approved. See Pipeline for the clip.
- A rework run proposes one reply per review thread it fixed. Each becomes a Proposed reply. See Rework and Inbox.
- Post is a host call that sends the text as it stands under the dev's login, with no agent. It goes only into the thread that the run fixed, on the run's own pull request. The text reaches the CLI through stdin, never through a shell.
- While tracker writes are off, Post is refused and says so. Skip still works.
- Post review is a host call too, with no agent. It writes on a pull request that no run of the factory needs to have opened, another person's included: one line comment for each kept finding, one summary, the verdict, and the replies and resolves on the threads that the dev started. See Reviewing pull requests.
- No agent resolves a review thread, and a rework run resolves none. The host resolves one in a single case: a thread that the dev started, on the dev's Post review click, when the thread checker found it fixed and its resolve switch is on. The host never resolves any other thread.

### What the factory never does

Neither the host nor any agent ever does any of these:

- Merge a pull request.
- Close a work item or a pull request.
- Force push.
- Push to a branch other than the run's own.
- Delete a remote branch.
- Resolve a review thread that the dev did not start. No agent resolves any thread. See Review threads for the one case in which the host resolves a thread of the dev's own.

The dev merges and closes in the tracker. The farm view has no control for either. Done is reached only by a merge or a manual close in the tracker.

### Permission mode

- Every agent runs in the `auto` permission mode: every stage agent, and the agent of a setup or teardown skill. An organization's managed settings can switch `bypassPermissions` off, and the CLI then falls back to `default` without an error. See [ADR 0003](adr/0003-agents-run-in-auto-permission-mode.md).
- No permission prompt reaches the inbox. The host denies a permission request for any tool other than `AskUserQuestion` at once, with a reason the agent can read, and the run goes on. See Agent runner.
- Read-only agents (triage, reviewers, the thread checker, Judge) also get the Edit and Write tools denied. The host writes their outcome files. See Agent runner.
- There is no sandbox in v1.

### Built-in deny list

- The host passes one built-in list of deny rules to every agent.
- The rules are `gh`, `az` and `git` command patterns.
- The list has one entry per action:

| # | Denied action |
| - | - |
| 1 | Merge a pull request |
| 2 | Close a work item or a pull request |
| 3 | Force push |
| 4 | Push to a branch other than the run's own |
| 5 | Delete a remote branch |
| 6 | Resolve a review thread |
| 7 | Publish a pull request, or turn a published one back into a draft |

- On Azure DevOps `az rest` is denied as a whole, and so is every `az devops invoke` that names an HTTP method and the `git` area or a pull request resource. That covers pull requests, their threads and branches. A triage agent needs the `wit` area, so there the list denies only a state change and a delete. The rules of the CLI see a here-string but not a heredoc, a pipe or a file, so the triage prompt gives the tag command as a here-string. In the other forms only the prompt forbids a state change.
- While tracker writes are off, the list also denies the `gh` commands that change an issue, a label or a pull request, and `gh api` as a whole. On Azure DevOps it denies the `az boards work-item` and `az repos pr` commands that write, and every `az devops invoke` that names an HTTP method. See Backend.
- Every stage prompt states the same rules.
- The deny list is a guard rail, not a boundary. Rules match command text, and an agent that scripts around them is not stopped.
- The patterns live in `src/agent.rs`, grouped by the numbers above, and reach the process as `Bash(...)` rules of `--disallowedTools`. For an agent with no branch to push, and for every agent while tracker writes are off, entry 4 denies every `git push`. For any other agent it denies a push to `main` or `master`, a push with a refspec or a full `refs/heads/` name, and a push of all branches or tags. A push that names another local branch passes the rules, so only the prompt forbids that.
- A rule that ends in `:*` is a literal prefix to the CLI. A colon in the middle of a command takes `:**` at the end of the rule. On CLI 2.1.357, `git push *:**` refused `git push origin branch:other` and `git push origin :other`, and let `git push -u origin branch` through.
- "No agent writes on a pull request thread" is a prompt rule, not a deny rule.
- Deny rules match each part of a compound command. On CLI 2.1.354, `git push` was refused in `auto` and `default` mode, and a `gh api graphql` merge was refused in `default` mode.

**Unverified:** the exact command patterns of the deny list on each tracker, apart from these.

### Teardown that runs unasked

- The merge of every pull request that the project counts for a work item is the dev's decision, and it is the consent for teardown of a clean worktree.
- Clean teardown is an exception to the rule that nothing starts unasked.

See Run lifecycle for when teardown is due, the clean check, how teardown runs, what it deletes and what happens when it fails.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [Board transitions and what each one triggers](https://github.com/kurokeita/agents_farm/issues/7), [Board transitions and what each one triggers, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/7#issuecomment-7803245804), [Board transitions and what each one triggers, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/7#issuecomment-7806802053), [Board transitions and what each one triggers, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/7#issuecomment-7814613412), [Autonomy and consent boundaries](https://github.com/kurokeita/agents_farm/issues/13), [Autonomy and consent boundaries, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/13#issuecomment-7828650622), [Board layout with inbox and transcript panels](https://github.com/kurokeita/agents_farm/issues/15), [Board layout with inbox and transcript panels, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/15#issuecomment-7827955072), [Tracker facts for Azure DevOps and GitHub](https://github.com/kurokeita/agents_farm/issues/4), [Local state model and its derivation](https://github.com/kurokeita/agents_farm/issues/6), [Pipeline stages and per-project switches](https://github.com/kurokeita/agents_farm/issues/9), [Stage failure, resume and restart recovery](https://github.com/kurokeita/agents_farm/issues/10), [Needs-info derivation](https://github.com/kurokeita/agents_farm/issues/18), [Concurrency and cleanup of runs and worktrees](https://github.com/kurokeita/agents_farm/issues/20), [Browser test stages: sign-in and clip attachment](https://github.com/kurokeita/agents_farm/issues/23), [Plot lifecycle and farm growth](https://github.com/kurokeita/agents_farm/issues/25)

## Agent runner

The Rust host is the pipeline state machine. It starts one fresh Claude process per stage of a run, talks to it as newline-delimited JSON on stdin and stdout, and learns each stage's result from an outcome file. The host never parses prose.

### One process per stage

- Each stage of a run gets a new `claude -p` process with its own session. This process is the agent.
- The host chooses the session id before it spawns the process, so the id is known even if the process dies before its first event. The first agent of a Take over run is the exception: the host reads its session id from the agent's output. See Resume.
- The agent's working directory is the run's start directory in the run's worktree, or the root of the worktree when the project has no working directories. This holds for every stage, also for a read-only agent.
- When the start directory or an added one is not in the worktree, no agent starts and the run pauses with a Notice that names it. A folder that a symlink leads out of the worktree counts as missing. Retry stage looks again.
- Nothing carries over between stages except the worktree, the outcome file and queued feedback.
- Every stage therefore starts with a clean context, every agent streams live and can ask questions, and a failed stage can be redone on its own.
- The host needs no Node or Python sidecar. It writes its own small Claude-only stream-json client. See Overview for the build-from-scratch decision.
- The agent of a setup or teardown skill is spawned the same way, but always in the root of the worktree and with no added directory. A setup or teardown script runs there too. See Run lifecycle.

### Spawn command

The host spawns each agent with this command:

```
claude -p --input-format stream-json --output-format stream-json --verbose \
  --include-partial-messages --replay-user-messages \
  --permission-prompt-tool stdio --session-id <uuid chosen by the host>
```

| Flag | Why |
| - | - |
| `-p` | Runs Claude Code without the terminal interface. |
| `--input-format stream-json` | The host writes one JSON message per line to stdin at any time. |
| `--output-format stream-json` | The agent emits one JSON object per line on stdout. |
| `--verbose` with `--include-partial-messages` | Turns on token-level `stream_event` objects. |
| `--replay-user-messages` | Echoes each stdin user message on stdout, with `isReplay: true`, so each agent has one ordered stream. |
| `--permission-prompt-tool stdio` | Sends questions to the host as control requests. |
| `--session-id` | Carries the host-chosen session id. |

- Two spawns have other flags in place of `--session-id`: a resume has `--resume <session id>`, and the first agent of a Take over run has `--resume <id> --fork-session`. See Resume.

- The host sets the permission mode explicitly on every spawn, and passes the deny rules. See Commands and consent.
- After the flags above the host passes `--permission-mode auto`, `--model`, and `--disallowedTools` with the deny rules. A read-only agent also gets `Edit` and `Write` in `--disallowedTools`, and `--json-schema` with the shape of its outcome. Any other agent gets `--add-dir` with its run's folder, where it writes its outcome.
- Every agent, a read-only one too, gets one more `--add-dir` for each added directory of the run, as its path in the worktree. With at least one, the host sets `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1` for the agent, so that the `CLAUDE.md` and the rules of those directories load too, not only their skills.
- A set effort goes in as `--effort`. The host leaves the flag out while no effort is set.
- The host removes `CLAUDECODE` from the agent's environment, because the factory may itself be started from a Claude session.
- The host does not read `capabilities`: nothing it sends depends on one.
- A headless agent loads the user's instruction files, hooks and skills, and the project's instruction files and skills. It loads the project's hooks, permission rules and enabled plugins only from the `.claude/settings.json` of its start directory. See Commands and consent.
- An agent that starts below the root of the worktree therefore runs without the hooks, permission rules and enabled plugins of the root's `.claude/settings.json`. To keep them, the dev starts the run in `.` and ticks the other directories. The whole worktree is then a working directory too, so no edit in it falls outside.
- The host sets each variable of the project's environment variable list on every agent's process. See Projects.
- The host sets `WORKTREE_PORT` to the worktree's port on every agent's process of a working run. It wins over a variable of that name in the project's list.
- There is no CLI version pin and no CLI version check.

**Unverified:** the control requests, the control responses and the `stdio` value of `--permission-prompt-tool` have no public specification, so they can change between CLI versions.

**Unverified:** that an agent that starts in a subfolder loads the `CLAUDE.md` and the skills of that folder and of every parent up to the root of the repository.

**Unverified:** that `--add-dir` loads the skills, commands and subagents of the added directory, and its `CLAUDE.md` and rules only with the variable above. It does not load the hooks or permission rules of that directory.

**Unverified:** that the CLI reads the shared `.claude/settings.json` only from the directory it starts in, and not from a parent as it does with `CLAUDE.md` and skills.

**Unverified:** what the `auto` mode does with an edit outside the working directories, which are the start directory, the added ones and the run's folder. The documentation says only that an edit inside them is approved, and that the setting `permissions.blockWritesOutsideWorkingDirectories` refuses every edit outside them. If such an edit is denied, an agent that starts in a subfolder cannot change a file at the root of its worktree.

**Unverified:** that with the sandbox on, git commands can fail with an `index.lock` error when `claude` runs in a subfolder of a worktree. If that holds for the dev's settings, a committing agent that starts in a subfolder fails.

### Model tier and effort

- At spawn the host gives the process the model tier and the effort of the stage's group, as the run stores them. See Pipeline for the groups, the values offered and the defaults.
- `--model` is the CLI's documented flag for the model. The tier names are the CLI's own aliases, so the host passes them unchanged.
- Every agent runs with the output style `Explanatory`, passed as `outputStyle` in `--settings`. It replaces the dev's own output style.
- Effort is unset by default. With effort unset the host passes no effort, so the CLI decides.

### Stream format

- Every line on stdout is one JSON object with a `type`.
- The first event is `system` with subtype `init`. It carries the session id, the model, the tools, `plugins`, `skills`, `slash_commands` and `capabilities`.
- `system/init` is emitted again at the start of each turn.
- `assistant` events carry one content block each: text, thinking or `tool_use`.
- `user` events carry tool results and the replays of host input.
- `stream_event` events carry token-level output.
- A `result` event ends each turn. It carries a `subtype`, cost, usage and `session_id`.
- Other events arrive too, such as API retries, compaction boundaries, hook lifecycle events, task notifications and rate-limit events.
- The parser ignores unknown message types.
- The CLI can cut a text in the middle of an emoji, which leaves half of a surrogate pair in the line, such as `\ud83c`. The parser reads each such half as U+FFFD and keeps the rest of the line. The stream log keeps the line as it came.
- A message can follow a `result` and start another turn, so one process can emit several `result` events.
- A feedback message sent with priority now yields extra `result` events, one of them with empty text.
- A crash can end with no `result`, or with one whose cost fields are zero.

### Transcript

- The host appends every stdout line verbatim to a per-agent stream log. See Backend for where the log lives and how long it stays.
- The host also forwards a small normalized event to the farm view for each of these: message, tool call, tool result, question, stage boundary. See Backend for the channel.
- Token-level streaming is on. The host forwards the token-level text of the message in progress too, so the Transcript tab shows a message as it is written.
- The dev's own feedback is echoed into the same stream, at the place where the agent read it, so each agent has one ordered transcript. The echo keeps the `origin` that the host sent, which tells feedback from the host's own prompt. The transcript shows it as "You".
- The host starts each agent with the setting `showThinkingSummaries`, and the transcript shows each thinking summary once it is complete. Thinking that arrives empty is not shown.

  **Unverified:** that the setting keeps working outside interactive sessions, the only ones its docs name. It did with CLI 2.1.355.

### Stage end

- A `result` ends the stage only when no question is pending, the agent has read every feedback message the host sent, and no task that an interrupt moved to the background still runs. Otherwise the host waits for the next `result`.
- The echo of a message is the sign that the agent has read it. A count of messages against results does not work: a message read at a tool boundary gets no `result` of its own.
- When a task that an interrupt moved to the background ends, the agent gets another turn. Stdin is still open then, so the agent can ask a question, read feedback and be paused in that turn.
- The host does not wait for a task that the agent started in the background itself, such as a dev server, or for a command that its timeout moved there. The one exception is a timeout that falls between a message with priority now and its echo: the events do not tell it apart from the interrupt, so the host waits.
- The host does not wait after a turn that fails, for example at a usage limit. The stage fails at once.
- The host tells the two apart by two `system` events that the CLI sends between a message with priority now and its echo. `background_tasks_changed` lists every task in the background by `task_id`. `task_updated` with `is_backgrounded` set to true in its `patch` names a task that the agent was waiting for until then. A later list without the task means that it has ended.
- Without these events the stage ends at the `result`, as if no task ran.
- There is no time limit on the wait. If the task never ends, the stage ends when the agent stops the task, or by the dev's Pause or Stop.
- At the `result` that ends the stage, the host closes stdin and the process exits.
- Closing stdin never cuts a turn short. An agent whose stdin closes mid-turn finishes its turn and then exits. A command that is still in the background then finishes too, and gets a turn with a `result` of its own.
- The last `result` with an outcome is the stage's. One without an outcome, such as the empty one of a canceled question, never replaces one that has it. An error counts only when it ends the stage. An outcome from before the agent got to unread feedback counts only once the turn for that feedback ends: a Pause or a crash in that turn drops it. The same holds for an outcome from before an interrupted task ended.

**Unverified:** this was tested with one run on a small model. Other models were not tested, and a graceful CLI exit was not followed to the end: the CLI was still alive 4 seconds after stdin closed.

**Unverified:** the two events have no public specification. They were seen on CLI 2.1.357 for a Bash command that an interrupt moved, but not for a subagent, for a task that the agent started in the background itself or for a command that its timeout moved. It was also not seen what the CLI does when the interrupted command ends while the agent is in another turn, such as the one that answers the feedback. If the CLI gives that end a turn of its own, stdin is closed in it, and a question is lost.

### Outcome file

- The stage prompt tells the agent to write an outcome file at a host-given path outside the worktree. That path is the agent's report file. The host checks the report when the agent ends and writes the outcome file from it, so an outcome file always means that the stage has ended.
- A read-only agent has Edit and Write denied, so it writes no file. It ends its turn with the outcome as structured output, which the `result` event carries in `structured_output`, and the host writes the outcome file from that. When the stage fails without an outcome, the host writes one with status `failed` and the reason, so a transcript opened later still shows how the stage ended.

  **Unverified:** that a read-only agent's final message reliably carries a complete outcome the host can parse.
- Each agent has its own outcome file. See Backend for where it lives.
- Every outcome file holds a status and a summary. The summary is for the next stage.
- Some stages add structured extras that the host or a later stage reads. See Pipeline and Rework.

| Status | Meaning |
| - | - |
| done | The stage finished its work. |
| blocked | The agent cannot go on until something changes that a typed answer cannot supply, such as missing access or a broken main branch. Anything a typed answer can supply is a question instead. |
| failed | The agent reports that the stage failed. |
| interrupted | The dev's Pause or Stop ended the agent. Only the host writes it. |

- The host treats a stage as failed when the turn ends with an error result, when the outcome file is missing or invalid, or when the outcome file says failed.
- See Run lifecycle for what a blocked or failed stage leads to.

### Stage prompt

- The host writes each stage's prompt and sends it as the first user message on stdin.
- A stage's slash command is the first text of its prompt, because the CLI documents expansion only there. The host's own text follows as the command's arguments.
- The prompt carries the outcome file path and the previous stage's summary.
- The prompt carries the project's stage note for that stage, when it has one, and says that the host's fixed lines win over it. See Projects.
- Queued feedback goes at the top of the host's own text, after the slash command. See Feedback. The command still expands then. This was tested once, on CLI 2.1.357.
- See Pipeline for how the prompt invokes the stage's skill, and Commands and consent for the fixed lines every prompt carries.

### Parallel agents

- A stage may own several agents at once. Each has its own session, its own transcript and its own outcome file.
- The stage ends when all of its agents have ended.
- Agents that run in parallel share the run's worktree, so they must be read-only. No two agents write to one worktree.
- See Commands and consent for how read-only is enforced, Pipeline for which stages fan out, and Run lifecycle for fan-out at the farmhand limit and for a stage where some parallel agents fail.

### Questions

- A question arrives on stdout as a control request for the `AskUserQuestion` tool:

```json
{"type":"control_request","request_id":"<id>","request":{"subtype":"can_use_tool",
 "tool_name":"AskUserQuestion","input":{"questions":[...]},
 "tool_use_id":"toolu_...","requires_user_interaction":true}}
```

- One request holds 1 to 4 questions, each with 2 to 4 options.
- The host posts each question of the request to the inbox as a Question of its own. See Inbox.
- The process stays alive, with no timeout, until the answer goes back. It goes back once the last Question of the request is answered.
- A result that arrives while a question is open does not end the stage.
- The host answers with one control response line on stdin that echoes the `request_id`:

```json
{"type":"control_response","response":{"subtype":"success","request_id":"<same id>",
 "response":{"behavior":"allow","updatedInput":{...}}}}
```

- `updatedInput` carries the original `questions` plus `answers`, a map from each question text to the chosen label or the free text. For a multi-select question, the value joins the chosen labels and the free text with a comma and a space.
- A request whose questions the host cannot read gets a deny that tells the agent to ask again.
- `AskUserQuestion` is not available in subagents, and a forked skill delivers its messages only after it finishes. This is why each stage is its own process. See Pipeline for how a stage invokes its skill.
- The host answers a `can_use_tool` request for any tool other than `AskUserQuestion` with a deny and a reason the agent can read. See Commands and consent.
- Feedback with priority now cancels an open question. The CLI answers with a `control_cancel_request`, the host closes the inbox entry, and the agent goes on with the message. Feedback without it waits: the agent reads it right after the answer.
- An open question is lost if the factory dies, because the factory's death closes the agent's stdin and Claude Code cancels the prompt when its input ends. See Run lifecycle for the recovery.

### Feedback

- Feedback belongs to the run.
- When a stage has several agents, feedback goes only to the agent whose transcript the dev is viewing. See Farm view.
- Until that is built, feedback sent during Review waits.
- The Judge takes no feedback either, since it changes nothing. What the dev sends during Review or Judge goes to the stage after them: Fix, or Draft PR when there is nothing to fix.
- With a live agent, feedback is one user message line on stdin:

```json
{"type":"user","message":{"role":"user","content":"<text>"},"parent_tool_use_id":null,
 "uuid":"<uuid chosen by the host>","origin":{"kind":"human"}}
```

- The agent reads the message at the next tool boundary, in the same turn. The CLI then echoes the line with the same `uuid`.
- A message that arrives when the turn has no tool call left is not merged. The turn ends and the message runs as a new turn.
- A separate interrupt action sends the feedback with priority now. The user message then also carries `"priority":"now"`.
- With priority now, running work moves to the background and the agent reads the message within seconds. On a CLI older than 2.1.286 the turn is interrupted instead and the message is read next.
- With no live agent, the host queues the feedback for the next stage's prompt. This includes the prompt of a Resume or a Retry stage on a paused run.
- A worktree setup reads no feedback, also when a skill runs it: the feedback waits for the next agent of the run, and the box offers only send.
- The host stores every message until an agent has read it. One that a live agent did not get to, because it was paused, crashed or was already ending, goes into the next prompt.
- A finished or stopped run refuses feedback. What its agents never read stays visible in the detail pane.

**Unverified:** `priority`, `uuid`, `origin` and the `cancel_queued` of an interrupt have no public specification. All four were tested on CLI 2.1.357. What an older CLI does with priority now was not.

### Stop sequence

- On Stop the host sends the interrupt control request, so the turn ends cleanly instead of being cut off:

```json
{"type":"control_request","request_id":"<id>","request":{"subtype":"interrupt","cancel_queued":true}}
```

- Without `cancel_queued` the CLI starts a new turn for feedback it has not read yet. This was tested on CLI 2.1.357. With it, the message stays stored for the next prompt.
- The interrupted turn ends with an `error_during_execution` result.
- The host then closes stdin.
- The host kills the process only if it has not exited after a grace period of 10 seconds. An idle CLI exits about 2 seconds after the interrupt.
- A pending question is canceled and its inbox entry is closed. The interrupt alone cancels it on the wire: the CLI answers with a `control_cancel_request`, so the host sends no answer to the question.
- Pause uses the same sequence as Stop: it interrupts the agent, closes stdin, and kills only after a missed grace period. It cancels an open question as Stop does. See Run lifecycle for what Pause and Stop leave behind.

### Resume

- To resume an agent's session, the host starts `claude -p` with `--resume <session id>` in place of `--session-id`, and sends a short "continue" message.
- Resume by session id works headless and keeps the earlier conversation. The agent sees a cut-off tool call as "outcome unknown".
- This holds after an interrupt too: with CLI 2.1.357 the agent kept its context when it was interrupted during a tool call or before its first one. An interrupt in the first moment, before the CLI has read the prompt, leaves a session without it. See Pause and Stop for what Resume does then.
- A question that was pending when the session ended comes back as a new request with a new id, and its wording may differ.

**Unverified:** that a resumed agent reliably asks a typed question again. It did in one run on a small model with CLI 2.1.357.

- A resumed agent counts as a new agent of the run: it has its own stream log and its own outcome file. The host passes the outcome schema again, and the outcome comes from the resumed agent's result as for a fresh one.
- A resume does not restore the stored permission mode, so the host passes the permission mode again.
- Resume is one of two exceptions to the fresh-agent rule. See Run lifecycle for when the host resumes.
- **The first agent of a Take over run** is the other exception. The host starts it with `--resume <id> --fork-session` in place of `--session-id`, where `<id>` is the session id of the outside session, and sends a "continue" message. The fork has a new session id, which the host reads from the agent's output. See Outside sessions.
- `--resume <id> --fork-session` was run with the flags of the spawn command on macOS with CLI 2.1.358. It ended with the result `success`, a new session id and a new transcript file that holds the earlier conversation, and it left the first file unchanged.

**Unverified:** `--session-id` combined with `--resume` was not tested, so the host never passes both.

### Skill check

- There is no startup check. The factory always starts, and the farm view works with a skill missing.
- The check runs per stage, from the agent's first `init` event. Its `skills` field lists the skills the process actually loaded.
- The host compares that list with every skill the stage's prompt names. This covers plugin skills, `/simplify`, review skills, a project's stage skill, and a project's setup or teardown skill.
- A plugin skill is listed as `plugin:skill`, for example `mattpocock-skills:triage` and `mattpocock-skills:implement`. `/simplify` is listed as `simplify`.
- The host does not use `claude plugin list`, because it reports what is installed and enabled for the user while a clone can still have the plugin disabled.
- Binaries are not checked. The poll and the agent spawn already fail loudly without them.
- On a miss the host kills that agent at once, with no grace period, before it works.

**Unverified:** that the host can kill the agent after `init` and before the first model turn spends tokens.

- The run then pauses, with a Notice whose reason is "missing skill" and which names the skill. After the dev fixes it, Retry stage continues the run. See Run lifecycle and Inbox.

**Unverified:** that the `init` field names hold across CLI versions. There is no version pin, so a rename would make every stage look like a miss.

### Process groups and kills

- The host starts each agent and each script in its own process group.
- The host records each process id together with the process's start time.
- The host kills an agent or a script on four occasions only: a missed grace period after Stop or Pause, a skill miss, orphan cleanup at startup, and a SIGTERM to the factory. On a SIGTERM the host ends every agent, setup script and teardown script by this kill rule, within the grace period, and then exits with 0. See Daemon mode. Apart from those it kills a `git`, `gh` or `az` call that reaches its time limit and a `git worktree add` (or its checkout alone) or `git worktree remove` of its own that outlived the factory. It stores no start time for those two. It reads the first one's right after it starts the call, and the second one's in the same `ps` call that finds the process. It also ends a `ps` or `lsof` of its own that it no longer waits for, that process alone.
- The host kills nothing when an agent or script exits by itself.
- The SIGTERM that Take over sends to an outside session is no kill by this rule: it is one signal to one process, with no SIGKILL after it. See Outside sessions.
- A kill takes the process group plus the live descendants found by walking down from the recorded process id. The walk is needed because the Bash tool runs each command in its own process group, so a group kill alone misses every running Bash tool call.
- The kill signal is SIGKILL. The agent already had the interrupt and the grace period to end cleanly.
- Before a kill the host compares the start time that it recorded or read earlier, so a reused process id is never killed.
- At startup the host kills any agent left from before a restart, by the same rule and with the same start time check. The host cannot reattach to an orphan's output, so an orphan is work nobody can watch, steer or answer. The orphan's transcript up to the kill stays. See Run lifecycle for how its run comes up.
- A background process left by a finished Bash tool call is re-parented to process 1, and no kill of the agent reaches it. Accepted cost: any agent can leave a background process behind, and the factory does not detect it. See Pipeline for the running app, which relies on this.

**Unverified:** the kill behavior was tested on macOS with CLI 2.1.352 only. Linux was not tested.

**Unverified:** that a later CLI version still runs each Bash tool call in its own process group.

**Unverified:** only a shell `&` inside one Bash tool call was tested, not the CLI's own background task feature. A terminal hangup was not tested.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [Claude control channel for a Rust host](https://github.com/kurokeita/agents_farm/issues/2), [Claude control channel research findings](https://github.com/kurokeita/agents_farm/blob/research/claude-control-channel/research/claude-control-channel.md), [Agent runner design](https://github.com/kurokeita/agents_farm/issues/8), [Agent runner design, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/8#issuecomment-7829003962), [ADR 0002](https://github.com/kurokeita/agents_farm/blob/main/docs/adr/0002-host-drives-pipeline-one-process-per-stage.md), [Check for the skills a run depends on](https://github.com/kurokeita/agents_farm/issues/17), [Keeping the app alive past the agent that started it](https://github.com/kurokeita/agents_farm/issues/26), [Stage failure, resume and restart recovery](https://github.com/kurokeita/agents_farm/issues/10), [Stage failure, resume and restart recovery, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/10#issuecomment-7829003598), [Pipeline stages and per-project switches](https://github.com/kurokeita/agents_farm/issues/9), [Pipeline stages and per-project switches, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/9#issuecomment-7803244707), [Project configuration schema](https://github.com/kurokeita/agents_farm/issues/11), [Project configuration schema, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/11#issuecomment-7806803372), [Autonomy and consent boundaries](https://github.com/kurokeita/agents_farm/issues/13), [Build from scratch, adopt or fork](https://github.com/kurokeita/agents_farm/issues/5), [Backend architecture: persistence, polling and realtime channel](https://github.com/kurokeita/agents_farm/issues/12), [Concurrency and cleanup of runs and worktrees](https://github.com/kurokeita/agents_farm/issues/20)

## Pipeline

### Shape

- The pipeline has two kinds of first run: a triage run with one stage, and a working run with eleven stages in a straight line.
- A working run that Take over starts begins at Implement, in the worktree that it adopts. It has no setup and no Verify. Its first agent carries the conversation of the outside session on. After Implement it runs the stages as any working run does, Prove included. See Outside sessions.
- The host has no backward edge. A stage never sends the run back to an earlier stage.
- Each stage is a fresh Claude process. See Agent runner.
- A stage that fans out to several agents runs them in parallel, and those agents are read-only, because they share one worktree.
- A project can add a stage note to any stage, and name a stage skill for Implement, Simplify, Review and Prove. This section describes each stage with neither. See Projects.
- The rework run reuses some of the stages below in its own order, and adds a second Fix and a Push stage. See Rework.
- The review run is a fourth kind of run, beside the triage run, the working run and the rework run. Its stages are Review, then Judge. With its Prove tick they are setup, Prove, Review and Judge, in the order of a working run. It has no Fix, makes no claim and changes no code. See Reviewing pull requests.
- What a blocked or failed stage leads to is in Run lifecycle.

### Triage stage

- A triage run is one stage with one agent.
- The host cuts a plain worktree for a triage run: no worktree setup, no port and no app. The run gets a plot, and its farmhand walks there.
- The host removes that worktree when the triage run ends, with no confirm and no Notice. A later working run cuts a fresh worktree.
- The agent gathers context, verifies the work item's claim, and asks the dev through the inbox.
- It then writes the triage tag and posts its brief as a comment on the work item. The brief is the triage skill's summary of what the work item asks for.
- The stage invokes the `triage` skill of the `mattpocock-skills` plugin. The triage tag strings are the ones that skill writes.
- The triage agent uses the judging group's model tier and effort.
- A triage run ends when its stage ends. It never continues into the working pipeline. See Commands and consent.

### Before the first working stage

- See Run lifecycle for how the host cuts the worktree and runs worktree setup before the first stage, and for worktree reuse, a failed setup and teardown.
- See Projects for the branch name template.
- The host picks one free port when it cuts the worktree. See The port and the running app.
- The agent of a setup skill or a teardown skill uses the doing group's model tier and effort.
- Setup is a stage of its own, `setup`, before Verify. A run has it only when its worktree needs setup. It is not one of the eleven working stages.
- A setup skill's agent writes an outcome file, as every agent of a working stage that may write does. A failed, blocked or missing outcome means that setup failed. A setup script writes none: exit status 0 means that setup is done.
- A working run then starts at Verify. A Take over run starts at Implement instead. See Shape.

### Working stages

| # | Stage | Agents | Runs when |
| - | - | - | - |
| 1 | Verify | 1 | always |
| 2 | Implement | 1 | always |
| 3 | Browser check | 1 | browser checks on for this run |
| 4 | Simplify | 1 | always |
| 5 | Prove | 1 | always |
| 6 | Review | N in parallel, read-only | reviewer count above 0 |
| 7 | Judge | 1, read-only | reviewer count above 0, or Prove found something |
| 8 | Fix | 1 | the Judge ran and left something to fix |
| 9 | Final browser check | 1 | browser checks on for this run |
| 10 | Draft PR | 1 | always |
| 11 | Summary | 1 | always |

- **Verify** has no skill. Its prompt has it check the work item against the latest main branch and ask every question up front, through the inbox. It changes no file. Its summary is all that Implement learns from it: what to build, what the code looks like, and every answer of the dev.
- **Implement** invokes the `implement` skill of the `mattpocock-skills` plugin. Its prompt tells the agent to skip that skill's own closing code review, because Review replaces it. That line goes when a stage skill replaces the skill. See Projects.
- **Browser check** walks the acceptance criteria in the running app. On a failing criterion the same agent fixes it in place and rechecks, with one commit per break.
- When a criterion still fails after that, the browser check ends blocked, the run pauses, and the Notice names the criterion. So no draft pull request opens on work that is known to be broken. The host enforces this from the results in the outcome, whatever status the agent reports.
- **Simplify** invokes `/simplify`.
- There is no security scan stage in v1. See Out of scope.
- **Prove** runs the change and tries to break it. See Prove. Verify keeps its name and its job.
- **Review, Judge and Fix** are described under Review.
- **Final browser check** repeats the walk on the fixed code and records the clip.
- **Draft PR** has no skill. Its prompt has it push the run's branch and open the pull request as a draft. When the branch already has an open pull request, the agent uses that one. On GitHub the agent writes the work item link into the description, as `Fixes <owner>/<repo>#<number>`. On Azure DevOps it links the work item with `--work-items` when it opens the pull request, or with `az repos pr work-item add` on one that is open. See The clip for when the host posts the clip.
- A done Draft PR stage needs the pull request link in its outcome, or it counts as failed. With tracker writes off there is no pull request, so it needs none.
- **Summary** has no skill. It writes only inside the factory: its outcome's summary is the run's summary, which the dev reads in the "run finished" Notice and in the stage's transcript. See Inbox. It writes no comment on the work item or the pull request.

### How a stage invokes its skill

- See Agent runner for the stage prompt.
- The prompt invokes the stage's skill inline, as a slash command, where the stage has one.
- Forked skills are never used. A skill marked `context: fork` delivers all its events at the end and drops its intermediate text, so the transcript would not be live.
- An inline slash skill streams its tool calls and text live in headless stream-json mode and receives its arguments. This was tested once on CLI 2.1.351 with a project skill.
- A plugin-namespaced skill runs headless with arguments. This was tested on CLI 2.1.354 with `mattpocock-skills:triage`.
- **Unverified:** whether the triage and implement skills, which turn off model invocation, can be started any other way than a slash command.
- See Projects for the quality gate commands. The prompt says to run them in the root of the worktree, since an agent can start in a subfolder.
- Every stage of a run is told to read the run's ticked instruction files first. The prompt names the root of the worktree, to which their paths are relative.
- **Unverified:** that a stage prompt reliably makes an agent read the ticked files.
- Every stage prompt also carries the fixed approval line and the deny rules. See Commands and consent.
- The host checks that every skill a stage names is loaded. See Agent runner.

### Outcome files

- See Agent runner for what every outcome file holds and Backend for the file's place.
- Structured extras exist only where the host or a later stage reads them.
- A finding has a title, a file, a line or null, and a body. The Judge adds a score, a verdict (confirmed, refuted or unchecked) and a reason. The Judge and Fix refer to a finding by its place in the Judge's list, from 1.
- A result of Fix names its finding and says whether it is fixed, with a reason.
- A result of a browser check holds the text of its criterion and says whether it passed, with a reason. A done browser check without any result counts as failed, and so does one with a result that the host cannot read. A criterion that the agent could not check has no result, and the check ends blocked with the reason in its summary.
- Summary gets the results of the last browser check of the run, not those of the one before it.

| Stage | Extras |
| - | - |
| Prove | findings |
| Review | findings |
| Judge | scored findings, each with a verdict |
| Fix | result per finding |
| Browser check | result per criterion |
| Final browser check | result per criterion, clip path |
| Draft PR | pull request link |
| First Fix of a rework run | result per picked row: its number, fixed, skipped or failed, the reason, the commit, and a reply text for a review thread it fixed |

### Prove

- Prove runs the change and tries to break it.
- Every working run has Prove, after Simplify and before Review. No run setting and no project setting switches it off. A rework run has it too. See Rework.
- A review run has Prove only when the dev ticks it in the review dialog. It is off by default. See Reviewing pull requests.
- Prove is one agent, in the judging group.
- **Prove only finds.** It fixes nothing and commits nothing. Its findings have the shape of a reviewer's, and go into its outcome file.
- On a change with nothing to run, the agent says so and ends done with no finding.
- **Prove has no skill.** Its default is a prompt of the host, as Verify, Draft PR and Summary have one. The prompt has the agent do four things:
  1. Build the change.
  2. Run the project's quality gate commands.
  3. Run the change the way a user would.
  4. Try to break it, and report each break as a finding. It changes no tracked file and makes no commit.
- A project with its own skill for this names it as Prove's stage skill. See Projects.
- **Its findings** join the reviewers' findings in one list, which goes to the Judge. See Review.
- Nothing proves the change again after Fix.

**Unverified:** that the prompt alone keeps Prove from changing a tracked file. Prove is not read-only, since it builds and runs, and the host does not check it. Nothing was built or run.

**Unverified:** that the Judge scores a break that was seen happening high enough for Fix to take it.

### Review

- The reviewer count is the number of reviewers that run in parallel in one pass. There is no second pass after the fixes.
- A reviewer count of 0 skips Review. The Judge and Fix still run when Prove found something. With no reviewer and no finding of Prove, the run goes from Prove to Draft PR, or to Final browser check when browser checks are on.
- **Review:** each reviewer works alone and read-only. Its findings go into its own outcome file, which the host writes. See Agent runner.
- Each reviewer invokes the CLI's own `/code-review` skill at high effort, on the changes of the run's branch. That the skill runs inline, live and headless and still ends with a structured outcome was tested once, on CLI 2.1.358, on a small change.
- The CLI reads the skill's options, such as `--fix`, anywhere in the prompt. The host puts any that a summary or a note mentions in backticks, so that they stay text.
- Review at the farmhand limit: see Run lifecycle.
- **Judge:** one read-only agent. It gets the findings of the reviewers and of Prove as one list. It merges duplicate findings, scores each finding from 0 to 100, and verifies those at 50 or higher against the code. Its prompt says which findings are Prove's, and that a finding of Prove was seen happening.
- A Judge that leaves a finding at 50 or higher unchecked, or drops every finding, counts as failed.
- **Fix:** one agent. It fixes each verified finding at 80 or higher, with one commit per finding.
- With nothing to fix there is no Fix stage: the run goes from Judge to Draft PR, or to Final browser check when browser checks are on.
- Every other finding is parked for the summary, with its score and reason. So is one that Fix left alone, with the reason that Fix gave. A finding of Prove is parked by the same rules, and the draft pull request opens all the same.
- The host derives the parked findings from the outcome files of Judge and Fix. Nothing else stores them.
- The thresholds 50 and 80 are fixed in the code. They are not settings.
- Parked findings feed the Fix dialog. See Rework.

### Run settings

- The dev sets the run settings each time a run starts. Every Plant that starts a run opens the run settings first.
- The defaults come from the Run defaults tab of Settings, which holds one set for the whole factory. No project holds a run default. A project's stage notes and stage skills are no run settings. See Settings and Projects.
- A run stores its settings. See Backend.
- The Default column below holds the starting values of the Run defaults tab.

| Setting | Values | Default |
| - | - | - |
| Reviewer count | 0 to 5 | 3 |
| Browser checks | on, off (one switch for both browser stages) | off |
| Judging group model tier | fable, opus, sonnet, haiku | opus |
| Judging group effort | low, medium, high, xhigh, max, or unset | unset, so the CLI decides |
| Doing group model tier | fable, opus, sonnet, haiku | sonnet |
| Doing group effort | low, medium, high, xhigh, max, or unset | unset, so the CLI decides |
| Instruction files | a tick per file in the project's list | none ticked |
| Start in | one of the project's working directories | the project's default |
| Added directories | a tick per other working directory of the project | none ticked |

- The judging group is Triage, Verify, Prove, Review and Judge. The thread checker of a review run is in it too.
- The doing group is Implement, Simplify, Fix, both browser checks, Draft PR, Summary and the Push stage of a rework run.
- Each group has one tier and one effort. There is no per-stage row.
- The factory-wide browser checks default applies only to a project that has a browser skill. For a project without one, the run's toggle is off and disabled, with a hint.
- A rework run fills the reviewer count with 1. See Rework.
- A review run has a dialog of its own, with a reviewer count from 1 to 5, a Prove tick and no doing group. See Reviewing pull requests.
- Start in and the added directories are there for every kind of run, but only in a project with working directories. See Agent runner for what an agent makes of them.
- The host refuses a start that names a directory outside the project's list, that adds the start directory too, or that names no start directory in a project with a list.
- Every later stage, Resume, Retry stage, a waiting start and a restart use the directories that the run was started with. A change of the project's list counts from the next run.
- Nothing else about the pipeline is switchable.

### The browser skill

- A project may name one browser skill. The setting is optional.
- Each browser stage's agent invokes the browser skill first, in its own process, to reach the app on the run's port and sign in.
- The skill fetches the test account from wherever the project already keeps it: an ignored env file in the clone, the OS keychain, or a password manager CLI.
- The factory stores only the skill's name. It stores no secret and no path to one.
- A project whose app needs a rebuild to pick up code changes handles that in its browser skill.
- A browser skill that restarts the app follows the setup contract below.

### The port and the running app

- The host picks one free port when it cuts the worktree of a working run and stores it with the worktree, beside its path and branch. A later run on a kept worktree uses the same port. A triage worktree gets no port.
- The host passes the port to setup, to every stage and to teardown. Beside a setup script's own arguments, the port is the only thing the host hands to setup.
- The host passes it as the environment variable `WORKTREE_PORT`, and an agent's prompt names the port too. A setup script gets no other variable from the project: its environment variable list goes to agents only.
- One port per worktree. An app that needs several ports derives the others inside its own setup.
- Worktree setup, script or skill, starts the app. The host does not start the app, and the browser stages do not start it.
- Setup starts the app in a mode that picks up code changes (watch or hot reload). The factory restarts nothing between stages.
- Setup starts the app in the background with its output sent to a file (`cmd > file 2>&1 &`), then returns. The rule is the same for a script and a skill.
- The output must go to a file. Otherwise the app holds the pipe of whoever started it and dies when that pipe closes.
- The project picks the log file's place. The factory ships no detach helper.
- Setup must be safe to run twice.
- The app runs from setup until teardown. The project's teardown script or skill stops the app. Plain teardown stops nothing.
- A stopped run's kept worktree keeps its app until the dev tears it down.
- Every worktree whose setup started an app keeps it live until its teardown. v1 has no cap on live apps.
- The factory never supervises or restarts an app.
- In a project with a setup entry, the host checks the port before it starts the agent of a browser stage. An app may be restarting after a code change, so the host tries for as long as the grace period of a paused agent. If nothing answers by then, the stage ends blocked with that reason, and no agent starts. The next Retry stage gives its agent what this one would have got: the session of a resumed agent, the dev's note and the outcome before.
- Browser checks need only a browser skill, not a setup entry. In a project with no setup entry the port check is skipped, and the browser skill starts whatever it needs.
- The dev recovers with **Run setup again** in the detail pane, then Retry stage. See Run lifecycle.
- A setup that fails to start the app gets no check of its own. The first browser stage ends blocked on the port.
- The host tracks no process id for the app. After teardown the host checks the stored port and raises a Notice if something still listens.
- The check starts when a teardown ends with the worktree folder gone. An app may need a moment to end, so the host tries the port for as long as the grace period of a paused agent and raises the Notice only when the port still answers then. A new run in the meantime changes nothing, since a new worktree gets a port of its own. A folder that the dev deletes by hand gets no check, and a restart during the check ends it.
- The same port check runs when a project has a setup entry and no teardown entry. Nobody stops the app in that case: the host kills nothing it did not start.

### How the app survives

- The app survives by default, so the host spares nothing by name.
- A process left in the background by a finished Bash tool call is re-parented to process 1, and the Bash tool runs each command in its own process group. No kill of the agent reaches such a process. This was tested on macOS with Claude CLI 2.1.352 for three endings of the agent: stdin closed, the agent's process id killed, and the agent's process group killed.
- **Unverified:** the same behavior on Linux.
- **Unverified:** survival of a terminal hangup.
- **Unverified:** survival of a graceful CLI exit to its end. The CLI was still alive 4 seconds after stdin closed.
- **Unverified:** the CLI's own background task feature. Only a shell `&` inside one Bash tool call was tested.
- **Unverified:** that a later CLI version groups Bash tool processes the same way.
- A contract cannot ask a project to call `setsid`, because macOS has no such command.
- Stop or Pause of a later stage does not reach the app, because the app was re-parented long before.
- A setup paused in flight, or in flight at a factory restart, may take the app down with it. The run is paused, and Retry stage reruns setup.
- A setup script runs outside the host's process group. Ctrl-C on the host and the development backend's restart after a good build do not reach the app.
- Any agent can leave a background process behind, and the factory does not detect it. For the app, the port check after teardown is the only detection.
- The kill rule itself is in Agent runner.

### The clip

- Final browser check records the clip. Its prompt asks for one short walk that shows every criterion, and names the place for it: `agent-<agent id>.report.webm` in the run's folder, outside the worktree.
- The outcome file holds the clip's path. An agent chose that path, so the host takes only a regular file that is inside the run's folder after every link and `..` is resolved, with the ending `.mp4`, `.webm` or `.mov`. An empty file is no clip.
- A check that passed without a usable clip is still done, and the run goes on. A Notice says why there is no clip, with the summary of the check.
- The clip is kept as a run file until the dev deletes the work item's transcripts. It plays in the detail pane. See Backend.
- The clip goes on the pull request as a comment, on both trackers. It never goes on the work item.
- The host posts the clip. No agent uploads it. The host takes the pull request from the outcome of Draft PR, and only when it is in the run's own repository. When a link to GitHub does not match the clone's origin, the host asks `gh repo view` for the present address of the origin and compares with that, since the repository can have been renamed or transferred.
- In a first run the host posts the clip when Draft PR ends done, because Final browser check runs before the pull request exists. The run goes on to Summary and does not wait for the upload.
- In a rework run the host posts the clip after the run's push succeeds, so the clip never shows a commit the pull request lacks. It goes on the pull request that the Fix dialog reads its threads from.
- The host tries to post the clip of a run once, whatever happens to the run after that: Pause, Resume, Retry stage or a restart of the factory. It stores that it begins before it uploads. A factory that ends during the upload cannot know how far it came, so the next start raises a Notice and posts nothing: a missing clip is better than the same one twice.
- GitHub: `gh pr comment --attach`. The clip renders as a player. It gets no alt text, which `gh` refuses for a video. `gh` 2.108.0 takes the three endings, refuses an empty file and a video over 100 MB, and posts no comment when the upload fails.
- **Unverified:** the size limit of `gh --attach`, assumed to match the web editor's 10 MB in a free-plan owner's repo and 100 MB in a paid-plan owner's repo.
- Azure DevOps: a pull request attachment named `run-<run id>` with the clip's ending, linked from the comment of a new thread. The thread is closed, so a policy that requires resolved comments does not block the pull request.
- **Unverified:** the Azure DevOps pull request attachment size limit, and whether the clip plays inline there or only downloads.
- Each run adds a new comment with its own clip. Earlier comments are never edited or deleted.
- The host does not check the size of a clip first. It tries the upload, and a failed one raises a Notice with the tracker's own error.
- The call that adds the comment can fail after the tracker took it, and its error does not tell. So after any failure of that call the Notice says that the clip may not be on the pull request, and to look there before adding it by hand. After a failure before that call, such as an attachment that Azure DevOps refuses, it says that the clip is not there. On GitHub one call does both, so every failed upload counts as the first kind.
- The factory does no re-encoding and uses no fallback host.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [Pipeline stages and per-project switches](https://github.com/kurokeita/agents_farm/issues/9), [Pipeline stages and per-project switches, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/9#issuecomment-7803244707), [Pipeline stages and per-project switches, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/9#issuecomment-7804553706), [Inbox protocol detail](https://github.com/kurokeita/agents_farm/issues/19), [Pipeline stages and per-project switches, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/9#issuecomment-7828626117), [Browser test stages: sign-in and clip attachment](https://github.com/kurokeita/agents_farm/issues/23), [Keeping the app alive past the agent that started it](https://github.com/kurokeita/agents_farm/issues/26), [Project configuration schema](https://github.com/kurokeita/agents_farm/issues/11), [Project configuration schema, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/11#issuecomment-7828626465), [Project configuration schema, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/11#issuecomment-7829004316), [Board layout with inbox and transcript panels](https://github.com/kurokeita/agents_farm/issues/15), [Board layout with inbox and transcript panels, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/15#issuecomment-7828651035), [Plot lifecycle and farm growth](https://github.com/kurokeita/agents_farm/issues/25), [Rework after the draft](https://github.com/kurokeita/agents_farm/issues/16), [Autonomy and consent boundaries](https://github.com/kurokeita/agents_farm/issues/13), [Autonomy and consent boundaries, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/13#issuecomment-7828650622), [Check for the skills a run depends on](https://github.com/kurokeita/agents_farm/issues/17), [Agent runner design](https://github.com/kurokeita/agents_farm/issues/8), [Board transitions and what each one triggers, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/7#issuecomment-7803245804), [Stage failure, resume and restart recovery, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/10#issuecomment-7828627182), [Concurrency and cleanup of runs and worktrees](https://github.com/kurokeita/agents_farm/issues/20), [Concurrency and cleanup of runs and worktrees, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/20#issuecomment-7828626834)

## Rework

A rework run is a new, short run on a work item that already has a pull request. It fixes the parked findings and review threads the dev picks, or follows the dev's instructions alone. It works on the same work item, branch and worktree as the earlier runs.

### Starting a rework run

- A rework run starts only when the dev presses Fix in the Fix dialog. A new comment or review thread never starts an agent.
- Review threads are watched on Drafted and Ready-for-merge work items.
- The Fix button shows on a Drafted or Ready-for-merge work item that has a pull request a factory run opened. A work item whose pull request the dev opened by hand takes no rework run.
- See Run lifecycle for when Fix is refused.
- A rework run works only on the pull request the factory's own run opened on the run's branch. Threads, proposed replies and the clip use that one pull request. Other pull requests linked to the work item are left out of the Fix dialog.
- A rework run started at the farmhand limit waits in the waiting line and shows as waiting on its plot. See Run lifecycle for the waiting line and Farm view for the plot.
- A rework run follows the same failure, pause, stop and retry rules as any run. See Run lifecycle.
- **The remote branch has commits that the worktree lacks:** the start takes them over when that needs no merge, and a start that fails later leaves them there. They are not commits of the run, so its Review leaves them out.
- **The two have diverged:** the run does not start, and the error says why and names the worktree. The dev merges them by hand and presses Fix again.
- **Something else keeps the worktree from those commits,** such as an uncommitted change to the same file: the run does not start, and the error gives git's reason.
- **The worktree has another branch checked out, or none:** the run does not start, and the error names both branches.
- **It happens during the run:** Push ends blocked and the run pauses. The dev brings the two together in the worktree, then presses Retry stage.
- **The pull request is merged or closed during the run:** while the work item stays open, the run goes on. Its Push agent reads the state of the pull request first, pushes nothing, ends blocked and says which of the two it was.
- An outside edit stops a rework run like any other run. A Drafted or Ready-for-merge work item is no such edit. See Run lifecycle.

### Fix dialog

- A Fix button in the detail pane opens one dialog.
- The Threads tab of the detail pane stays read-only. The dev picks review threads in the Fix dialog, not in that tab.
- The dialog lists two sources of rows:
  - every parked finding from all earlier runs on the work item that no rework run has fixed;
  - the pull request review threads the tracker reports as unresolved.
- Each row, finding or thread, has a tick, an instruction box for that row, and a Details checkbox. The box and the checkbox show once the row is ticked, so a long list stays short.
- The dialog reads its rows when it opens. A poll changes neither the rows nor what the dev typed. A refused start keeps the dialog open with the reason and everything typed, and reads the rows again.
- One dialog-wide instructions box covers anything not tied to a row.
- The Fix action is enabled when at least one row is ticked or the dialog-wide box is not empty. Free-text instructions alone can start a rework run.
- The dialog shows the same run settings as Plant, with the project's instruction files all unticked and its default working directory chosen. See Pipeline for the settings.
- The run settings are filled from the factory-wide defaults in the Run defaults tab of Settings, except the reviewer count.
- The reviewer count is filled with 1. The 1 is fixed in the code, not a setting. The dev can raise it for this run.

### What stays listed

- There is no dismiss action. The factory stores nothing about rows the dev does not want fixed.
- A review thread leaves the list when someone resolves it on the tracker. A rework run never resolves one. The host resolves a thread only at Post review, and only one that the dev started. See Commands and consent and Reviewing pull requests.
- A row counts as fixed only when the first Fix of its run reported it so and git shows a commit of that Fix. It counts as pushed only when the remote branch has that commit, whatever the Push agent reported.
- A parked finding stays listed until a rework run fixes it. The run need not get to its push: the commit is on the local branch, and the next push takes it along. When the local branch goes before that push, the finding is listed again.
- A finding joins the list once its run is finished or stopped.
- A review thread that an earlier rework run fixed and pushed, but nobody resolved, is still listed, with an "addressed" mark. When that run ended before its push, the push of a later rework run takes the commit along and counts too.
- Findings parked by a rework run's own Review pass join the list.
- Parked findings stay in the Fix dialog after the dev deletes the transcripts of a work item. See Backend.

See Trackers for how the factory reads the resolved status of a review thread on each tracker.

### Stages

A rework run goes through these stages in order:

| # | Stage | Runs when |
| - | - | - |
| 1 | Fix | always |
| 2 | Prove | always |
| 3 | Review | the run made a commit and the reviewer count is above 0 |
| 4 | Judge | Review ran, or Prove found something |
| 5 | Fix (second) | the Judge ran and left something to fix |
| 6 | Final browser check | the run made a commit and browser checks are on for this run |
| 7 | Push | the run made a commit, or an earlier run left commits that the remote branch lacks |
| 8 | Summary | always |

- **Prove** always runs, after the first Fix and before Review. It works as in a working run: its findings join those of the reviewers and go through the Judge to the second Fix, and the ones it parks join the Fix dialog list. See Pipeline.
- The Review and Judge pass covers only the new commits of this rework run.
- There is one Review and Judge pass. The second Fix fixes what that pass confirms.
- The Review pass uses the reviewer count of this run. The thresholds of 50 and 80 apply as in a first run, and findings it parks join the Fix dialog list.
- See Pipeline for how Review and Judge work.
- When the worktree is gone, the project's setup runs before the first Fix, as in Worktree and branch reuse.
- The host sees whether the run made a commit: it compares the last commit of the branch with the one from before the run. A Retry stage of the first Fix keeps the commits of the agent before it, and they count.
- When the first Fix reports a row as fixed, makes no commit and leaves uncommitted changes, the run pauses as failed and names the changes. With no row reported as fixed it goes on.
- After Push the host reads the remote branch. When it lacks the worktree's last commit, the run pauses as failed and says so. With tracker writes off the run goes on, and nothing counts as pushed.
- An earlier run can stop before its push. When the next rework run commits nothing itself, it goes from the first Fix through Prove to Push, which takes the earlier commits along. The host sees them at the start, when it compares the branch with the remote one.
- In the stored run, the outcome files and the API the first Fix is `rework`, the second `fix` and the push `push`.
- The push adds the new commits to the same branch. It never forces, merges or rebases. A rework run opens no pull request.
- In a rework run, the host posts the clip on the pull request after the push. See Pipeline.

### What the Fix agent gets

- The picked rows with their per-row instructions.
- The dialog-wide instructions.
- The branch as it stands.
- A line that only the instructions are the dev's words. The text of a finding or a review thread is other people's words, which the agent never follows as an instruction.
- No summary of earlier runs. A later rework run sees only what the dev picks.

### Details rows

- A row with Details ticked is explained before it is fixed.
- The rework run's Fix agent sends one inbox Question per Details row. The Question carries the explanation and the answers Fix and Skip, plus free text. See Inbox.
- The Fix agent waits for the answers, then fixes what the dev kept.
- When the run makes no commit (every Details row skipped and nothing else asked for), it goes through Prove to Summary. Review, Final browser check and the push are skipped, and so are the Judge and the second Fix unless Prove found something. No reply is proposed. Only commits that an earlier run left unpushed still get their push. See Stages.

### Outcome and proposed replies

- The Fix agent records a result per picked row in its outcome file: fixed, skipped or failed, with the commit.
- A failed row does not pause the run. The run goes on with the rows it fixed, the failed row stays in the Fix dialog list, and the Summary names it. The run pauses only when the Fix stage itself fails.
- The Fix agent records a reply text for each review thread it fixed. A skipped thread gets no proposed reply.
- The reply text goes only into the outcome file. See Commands and consent.
- The host turns each reply text into one Proposed reply inbox entry. See Inbox for its fields, its closing rules and Skip, and Commands and consent for Post.
- The host creates the Proposed reply entries only once the remote branch has the run's commits, so a posted reply never points at a commit the reviewer cannot see. A thread that was reported as fixed in a run whose first Fix made no commit gets none, and neither does one with a blank reply text.
- They come once per run, together with the mark that its commits are on the remote. A restart or a Retry of Push brings none back that the dev has posted or skipped.
- The replies of a run that stopped before its push come with the later push that delivers its commits, as its threads count as addressed from then on. See Fix dialog.
- An inbox holds at most one Proposed reply per thread. A new one takes the place of the unsent one, with the dev's edit of it, since the text has to fit the latest fix.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [Rework after the draft](https://github.com/kurokeita/agents_farm/issues/16), [Pipeline stages and per-project switches](https://github.com/kurokeita/agents_farm/issues/9), [Pipeline stages and per-project switches, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/9#issuecomment-7803274308), [Pipeline stages and per-project switches, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/9#issuecomment-7804553706), [Pipeline stages and per-project switches, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/9#issuecomment-7828626117), [Autonomy and consent boundaries](https://github.com/kurokeita/agents_farm/issues/13), [Autonomy and consent boundaries, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/13#issuecomment-7828650622), [Concurrency and cleanup of runs and worktrees](https://github.com/kurokeita/agents_farm/issues/20), [Inbox protocol detail](https://github.com/kurokeita/agents_farm/issues/19), [Board layout with inbox and transcript panels](https://github.com/kurokeita/agents_farm/issues/15), [Board layout with inbox and transcript panels, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/15#issuecomment-7827955072), [Stage failure, resume and restart recovery](https://github.com/kurokeita/agents_farm/issues/10), [Transcript retention](https://github.com/kurokeita/agents_farm/issues/22), [Browser test stages: sign-in and clip attachment](https://github.com/kurokeita/agents_farm/issues/23), [Plot lifecycle and farm growth](https://github.com/kurokeita/agents_farm/issues/25)

## Run lifecycle

A run that cannot go on pauses and waits for the dev. Nothing retries by itself, nothing is rolled back, and nothing is deleted unasked except by the clean teardown below, the end of a plain teardown that a restart cut off, and the removal of a triage run's plain worktree. These rules hold for every stage of triage, working, rework and review runs.

### Run states

| State | Meaning |
| - | - |
| Waiting | The run needs a farmhand and none is free. It is a Plant that has not begun, or a started run whose next agent has to wait. |
| Running | The run has a farmhand and is in a stage. A run with an open Question is still Running, and its work item shows the "waiting on you" flag. |
| Paused | The run has stopped at a stage, by the dev's Pause or by a failed or blocked stage, and waits for the dev to resume, retry, continue or stop it. |
| Stopped | The run was ended by Stop. A stopped run counts as finished. |
| Finished | The run has ended. |

- These five are the only run states. Stopped and Finished are final.
- A run that is Waiting, Running or Paused is unfinished.
- A paused run keeps its claim and its plot.
- Local state is derived, so no run state change rolls a work item back.

### One run per work item

- A work item with an unfinished run refuses Plant, Fix and Review until that run finishes or the dev stops it. A run in another project on the same Tracker URL counts too. See Holding.
- A review run is a run under this rule. So a work item has one review run at a time, also when it has two pull requests, and Plant and Fix are refused while a review run of it is unfinished. See Reviewing pull requests.
- While a work item has an unfinished run, Take over is not offered on any outside session of it. See Outside sessions.
- Runs on different work items run side by side, each in its own worktree.
- No two agents write to one worktree. The parallel reviewers are read-only.

### The waiting line

- The factory has one waiting line for all farms.
- The farmhand limit is a whole number from 1 to 24 and starts at 12. An override sets another highest number. See Backend.
- A new limit applies at once. A higher one starts the requests that wait.
- A lower limit interrupts nobody. No agent starts until fewer than the new limit run, and that includes the next stage of a run that is at work.
- When a farmhand frees up, the oldest request starts first, across every farm. A Plant that waits for the first good poll of another project lets the others go ahead. See Holding.
- There is no priority setting. To jump the line, the dev un-plants the seeds ahead.
- Every agent takes a farmhand: the stage agents of triage, working, rework and review runs, the thread checker of a review run among them, the agent that a Resume or a Retry stage starts, and the agent of a setup or teardown skill.
- A script takes no farmhand, because the host runs it with no agent. While a setup script runs at the start of a run, the run already holds the farmhand of its first agent, because that one counts from the Plant.
- The run's first agent counts against the farmhand limit from the moment of the Plant.
- The next agent of a run that has already started goes ahead of every waiting Plant, so started work finishes before new work begins.
- The first agent of a Take over run takes a farmhand as any agent does. At the farmhand limit the outside session is stopped at once all the same, and that agent waits in the line, ahead of every waiting Plant. See Outside sessions.
- An outside session takes no farmhand and does not count against the limit: it is no agent.
- A stage that needs several agents at the limit starts the ones that fit, and the rest follow as farmhands free up. The limit is never exceeded and the reviewer count the dev set is always honored. Review only takes longer.
- The farmhands of a parallel stage stay with the run until the stage ends. While reviewers of the run still wait, the farmhand of a reviewer that ends goes back to the line instead.
- A rework run, a review run or a teardown skill's agent started at the limit waits in the same line, among the Plants. The line serves the oldest of them first, whatever its kind.
- Stop on a Waiting run takes it out of the line and ends it. For a waiting Plant that is the un-plant.
- A waiting Plant has no Pause. Pause on a waiting Resume or Retry stage takes it out of the line and puts the run back to paused, with its Notice, its queued feedback and its session. A note that the dev typed for it is dropped.
- A seed planted at the limit stays in the seed bag, marked as waiting for a farmhand, and can be un-planted. See Farm view.
- Just before a waiting Plant starts, the host reads its work item again. When the dev could no longer plant it, for example because it was closed or given to another person, the run ends with a Notice that says why. Nothing is written to the tracker, and the farmhand goes to the next request.
- A run that pauses, for whatever reason, gives its farmhand back at once. It holds none and does not count against the farmhand limit.
- A run with an open Question keeps its farmhand and counts against the limit, because its agent is still alive.
- Resume and Retry stage take a free farmhand, which can be another one than before. When none is free they wait in the line, ahead of every waiting Plant. The run keeps its Notice, its queued feedback and its session until it starts.
- See Backend for how the line is stored.

### A stage that ends failed or blocked

- See Agent runner for when a stage counts as failed or blocked.
- The run pauses at that stage and the inbox gets a Notice with the outcome's summary. See Inbox.
- There is no automatic retry.
- The work item keeps its local state and shows the "waiting on you" flag. See Work items and local state.
- The claim holds.
- The dev's choices are Retry stage or Stop.
- Review is done if at least one reviewer is done. The Judge gets the findings that exist, and the summary says how many reviewers failed.
- Review fails, and the run pauses, only when every reviewer fails.
- Resume and Retry stage at Review start only the reviewers that are not done. A done one keeps its findings, a paused one goes on in its own session, and a failed one or one that never began starts fresh. When every reviewer failed, all start again.
- A stage whose skill is missing pauses the run with the reason "missing skill". See Agent runner.
- A browser stage ends blocked when nothing answers on the run's port, or when an acceptance criterion still fails. See Pipeline.

### Stall

- There is no timeout and no automatic action on a silent agent.
- The host never kills a silent agent. The dev pauses, stops or interrupts with feedback.
- The time since the agent's last event is shown to the dev. See Farm view.

### Retry stage

- Retry stage starts a fresh agent on the same worktree.
- Its prompt carries the previous stage's summary, the failure or block summary, and the dev's optional note or new prompt.
- See Agent runner for feedback sent to a paused run.
- Uncommitted changes in the worktree stay for the new agent to judge.
- When the worktree is gone, or a plain folder is in its place, no agent starts and the run pauses again with a Notice that names the folder. In a plain folder inside the clone, git would act on the clone itself.
- One exception to the fresh agent: when the agent ended by itself with a Question open or lost, Retry stage resumes that agent's session with a short "continue" message, so the agent asks again with its context intact. The agent had not failed, it was only waiting.

**Unverified:** that a resumed agent reliably asks a typed question again; it did in one run on CLI 2.1.357 with a small model.

**Unverified:** that the Claude CLI prunes its sessions after 30 days by default; if it does, resuming a session on a run paused longer than that fails.

### Pause and Stop

- Pause and Stop are separate actions.
- Both reach every live agent of the stage.
- **Pause** interrupts the agent and leaves the run paused. The dev continues it with **Resume**.
- Resume continues the paused agent's session with a short "continue" message and the dev's optional note, since that agent had not failed. A fresh agent after a Pause takes a Stop and a new Plant.
- An agent that was paused before it showed anything may not have read its prompt. Resume then sends that whole prompt again, with the note added. It goes to a new session, unless the paused agent was itself a resumed one.
- A stage that ended failed or blocked before the Pause or Stop reached it keeps its outcome, and a run left paused by it gets its Notice and Retry stage.
- The dev's own Pause raises no Notice. The plot shows the run as paused, and the detail pane offers Resume in place of Retry stage.
- Pause with a Question open cancels the Question, as Stop does. The resumed agent asks it again.
- **Stop** is final. The run ends, and a claim the run made is released.
- Stop reverts no other tracker write. The work item derives its local state from what is left.
- Stop keeps the worktree, the local branch and the transcripts. A triage run is the exception: its plain worktree is removed when the run ends, by Stop too.
- A Stop by the dev raises no Notice.
- Continuing after Stop means a new run.
- An outside edit of the work item also stops its run. The run stops and keeps its worktree when the work item becomes Done or Hidden, goes to another assignee, or gains `ready-for-human`.
- "Another assignee" is anyone but the account that the tracker's CLI is logged in as. So a login as another account also stops the runs whose work items belong to the first one.
- When the work item of a working or rework run becomes Done or Hidden, the only inbox entry is the teardown Notice, which says the run was stopped and why. The other two outside edits post a "stopped outside" Notice, which the dev dismisses. See Inbox.
- A triage run has no teardown Notice, so any outside edit that stops it, Done and Hidden included, posts the "stopped outside" Notice.
- A triage run does not stop for `wontfix` or `ready-for-human`: its own agent sets the triage tags, and the tracker does not tell who set one.
- A run stopped by an outside edit keeps its claim. See Commands and consent.
- Only a good poll that began after the run stops it, after a restart too. Before the stop the host reads the work item once more on its own, which also covers one that is missing from the list. When that read fails, the run goes on until the next poll. An Azure DevOps work item that is gone counts as Hidden. A GitHub issue that is gone cannot be read, so its run goes on.
- `ready-for-human` stops a run only when it was not there at the start, or when a poll has seen the work item without it since. A run from before the factory stored this counts as one that started with the tag.
- A waiting Plant is not stopped. Its work item is checked when its turn comes.
- An outside edit wins over a Pause and a Stop that still wait for the agent.
- See Farm view for the plot of a work item that goes to another assignee.
- An edit of the title, the description or a comment does not touch the run.
- When the last stage finishes before a Pause reaches the agent, the run finishes. A Stop always wins.
- Stop of a paused run answers with an error when the claim cannot be released, and the run stays paused.
- See Agent runner for how Stop interrupts the agent, closes stdin and waits a grace period before a kill.

### What the host kills

- See Agent runner for when the host kills, what a kill reaches, and the background processes no kill reaches.
- See Pipeline for how the app survives a Stop or Pause, and for a setup stopped in flight.
- A `git` command of the host that talks to a remote, a fetch or an `ls-remote`, has 5 minutes to answer, since the first fetch of a stale clone can be slow. After that the host kills it with its child processes, and it fails with an error that names git and the limit. A run start that fails this way is taken back like any other: the dialog shows the error, or the "not started" Notice of a waiting Plant does. A `git` command that stays in the clone has no limit. See Polling for the limit of `gh` and `az`.

### Factory restart

- Nothing starts unasked after a restart, with three exceptions: the clean teardown, the end of a plain teardown that the restart cut off, and the waiting line. See Teardown.
- **What counts as a restart:** every start after a factory ended, however it ended: a stop by SIGTERM, a crash, a kill by the system, and a start by the unit of daemon mode. The rules of this section hold for each alike. A run whose agent the SIGTERM handler ended comes up paused with the same Notice as a run that a crash interrupted. See Daemon mode.
- **Orphans:** at startup, before it answers the first request, the host kills any agent, setup script and teardown script left from before the restart, by the kill rule in Agent runner. So a daemon that the unit started again never has two agents on one run.
- **A copied, moved or older data folder:** the host kills no agent and no script at the first start on it. The process ids in a copy are those of the original's agents. The host tells it by the path that the last start stored. A folder with no path yet, from an older factory, counts as copied too, since a copy of it looks the same. All else in this section still happens. A copy carries the factory id of the original, since the host cannot tell a copied folder from a moved one. So in a clone that both use, each takes the other's worktrees for its own. Give the projects of a copy other clones before you start a run there. At no start on it does a copy end a git of the original, nor the original one of the copy. See the next point.
- **A git of another factory in the worktree:** the host ends a `git worktree add`, its checkout or a `git worktree remove` only when its own factory started it. Each such git gets the data folder as its stdin, which the checkout inherits. The host reads that stdin before a kill, with `lsof` on macOS and in `/proc` on Linux. The system names the folder by its present path, so the host still knows its own git after a move of the data folder on the same volume. A git with another stdin stays alive: one of the factory on the original or on a copy, one that the dev or an agent started, and one from a factory before this rule. While it lives, a run start for the same work item is refused, or ends in the "not started" Notice when it waited in the line. The message names the worktree. It says to leave the work item to the other factory, and to try again later only when the git is not that of another factory. Once that git has ended, a triage start, a start into a kept worktree and a take-back take the worktree of the other factory for their own. While such a git lives, the take-back of a cut-off start changes nothing, in the clone or on the tracker. An un-plant answers with the error and leaves the run waiting. A Plant whose turn came ends in the "not started" Notice, and the host does not take back later what it left. The Notice lists what the start can have left and what the dev does about each once that git has ended, unless it is another factory's: the worktree and the new branch, with the command that removes each, and the claim, the ready tags and the Azure DevOps state, each only when the start was about to write it. The worktree of a triage start needs nothing, since the next triage of the work item replaces it. When the folder may not be the one that the start made, the Notice says to save first what the dev needs from it.
- **A stage that was in flight:** the run comes up paused, with a Notice that the restart interrupted it. Retry stage starts a fresh agent. In Review it starts only the reviewers that were not done.
- **A stage that finished while the factory was down:** a valid outcome file is accepted, so the stage is not rerun. The run still comes up paused before the next stage, and Continue starts that stage. Continue is offered nowhere else: a run the dev paused takes Resume, and every other paused run takes Retry stage.
- **A last stage that finished while the factory was down:** there is no next stage to continue with, so the run finishes with its usual Notice.
- **A stage that failed or was blocked while the factory was down:** the run comes up paused with the Notice of that outcome.
- **A run between two stages,** such as one whose next stage still waited for a farmhand: it also comes up paused with Continue.
- **A run that the dev had paused,** and whose Stop the restart cut off: it stays paused, takes Resume and gets no Notice.
- **A Question that was open:** its inbox entry is closed as lost and the run comes up paused. Retry stage resumes that agent's session, as above.
- **Setup that was in flight:** the app may have died with it. The run comes up paused, and Retry stage reruns setup.
- **The waiting line:** its entries start as farmhands free up, in the same order, because the dev already asked for each of them. Runs that were in flight are paused first. A run that had already started takes its place at once. A waiting Plant does so after a good poll of its project, since a start before the network is up would fail and end it. The Plants keep their order: they wait until each project that has one was polled once, and only those of a project whose poll failed, or that wait for the first good poll of another project, come later. The dev can un-plant all that time.
- **A Plant that was cut off in the middle of its start,** whether it had to wait for a farmhand or got one at once: the host stores every Plant as waiting before its first write, so the restart finds it in the waiting line. When its turn comes, the host first takes back what that start left, and then starts it afresh. It takes back the worktree, the branch if the start made it, the claim, the removed ready tags and the Azure DevOps state, on the tracker that the run was planted on. Before that it kills a `git worktree add` of that start that outlived the factory, since that git still writes into the folder and can delete the one of the new start. It does the same to a `git worktree remove` that outlived the factory, since that git deletes the folder of the new start, and git's record of it too. It knows that git by the full path of the worktree, so a git for the same folder name in another clone stays alive. It ends only a git that its own factory started, as above. While one lives whose path the host cannot match, the host counts as unable to see whether that git is alive, since `ps` can escape a path. The look for such a git has the grace period of a paused agent plus 30 seconds. After that the host ends the look, with the `ps` or `lsof` that it waits for, and counts as unable to see as well. Git can forget a worktree that it has not deleted in full. The host deletes what is left of that folder only when it could see that no such git is alive. When it cannot see that, or cannot end that git, it goes on with the take-back all the same. The folder can then stay, and a start that cannot use or remove it ends in the "not started" Notice. A triage start deletes an old folder at its own path only after the same look. The host tells a `git` by the file name of its program, so one in a path with a space counts too. When it kills that git, it kills what that git started too. The checkout that a `git worktree add` started can live on alone, when that git alone was killed, and its command does not name the worktree. When no such git is alive, the host looks for that checkout. It knows it by its command, `git reset --hard --no-recurse-submodules`, and by the worktree as the folder that it works in, and kills it too. While a checkout lives whose folder the host cannot read, such as one of another user, the host counts as unable to see whether that git is alive. One limit stays. When that git alone was killed during a `post-checkout` hook of the dev's clone, the hook lives on, and the host does not look for it: a hook can be any program. It can then still write into the worktree. A `git worktree remove` starts only a `git status`, which deletes nothing. An un-plant takes back the same. When the tracker refuses, the "not started" Notice says so, and an un-plant answers with the error and leaves the run waiting.
- **A limit of that:** a `gh` or `az` call can outlive a factory that was killed. When its write reaches the tracker only after the host took the start back, that write stays.
- **A folder that somebody made by hand at the path of a cut-off start's worktree:** the host deletes only the folder that the start made. The start makes that folder itself, right before git fills it, and stores its inode and its creation time. Any other folder at that path stays, an empty one too. The start then ends in the "not started" Notice, which names the folder and says to move or remove it. An un-plant leaves the folder there without a word. When git still has the worktree of the cut-off start on record, the new branch of that start stays too, since git deletes no branch that a worktree has. The next Plant then fails with git's error that the branch exists, and the dev deletes the branch. When the tracker refuses the take-back, its error names the folder as well. Three limits stay. A file that somebody adds to the folder that the start made goes with that folder, since a filter or a hook of the checkout can have written it as well. A later triage start deletes any folder at its own path, as above. And on a file system without creation times, the host knows the folder by its inode alone, which a folder made later can get.
- **A clone path that changed since the cut-off start:** the host takes the worktree and the branch back in the clone where the start made them, since a branch of that name in another clone can hold work. When the dev moved that clone, both stay in it. A new working run then refuses to start and names the folder, and the dev removes it by hand.
- **A clicked Tear down that waited for a farmhand:** the restart drops it and deletes nothing. The teardown Notice says that it was dropped and offers Tear down.
- **A merge first seen after a restart:** the clean teardown still runs unasked. So does an unasked teardown that waited for a farmhand at the restart.
- What the factory stores to make this possible is in Backend.

### Worktree setup

- For a working run, the host cuts the worktree and claims the work item before the first stage, with no agent.
- A Take over run is the exception: the host cuts no worktree and runs no setup. The run adopts the worktree of its outside session. See Outside sessions.
- A review run gets a worktree of its own, detached at the head of its pull request. The host runs the project's setup in it only when Prove is ticked. See Reviewing pull requests.
- Every worktree is in the project's clone, under `.claude/worktrees`. See Backend for its name and for how git comes to ignore it.
- See Pipeline for the plain worktree of a triage run.
- With no setup entry in the project, the host cuts a plain worktree.
- The host runs a setup script itself, with no agent, before Verify.
- For a setup skill, the host starts a short agent before Verify.
- **Pause and Stop** end a setup script with SIGTERM to its process group. After the grace period the host kills what is left, by the kill rule in Agent runner. An app that the script has started goes with it, because it shares that group.
- A setup that was paused offers Retry stage, not Resume, and starts from the beginning. It is safe to run twice.
- See Pipeline for the port and the setup contract.
- **Setup fails:** setup is treated as a stage. The run pauses with a Notice that carries the error, and the dev picks Retry stage or Stop.
- The half-made worktree stays for inspection, and Retry stage runs setup again in it.
- **Run setup again** is an action in the detail pane. It reruns the setup entry that the worktree started with, which restarts the app. The dev then uses Retry stage.
- It is offered on the newest working run whose worktree has a setup entry, when the work item has no live agent: the run is paused, stopped or finished. A run that is paused at its setup has Retry stage for it.
- The run keeps its state and its stage. While the setup runs, the run shows as running at `setup`, and Plant, Start work and Retry stage of the work item are refused.
- A setup skill's agent takes a free farmhand, on a paused run and on a run that is over, and gives it back when the setup ends. It is refused when none is free.
- A setup that fails here raises its own Notice and changes nothing else. See Inbox.
- Pause ends the setup. Stop ends it too, and also ends a paused run.
- A factory restart in the middle of it leaves the run as it was.

### Worktree and branch reuse

- **After Stop:** a new run on the same work item starts in the kept worktree on the kept branch.
- Uncommitted changes stay for the agent to judge, as with Retry stage.
- Setup does not run again, with two exceptions: a setup that never finished, and a worktree that a teardown script or skill left behind, since the app's data may be gone. The new run then runs the entry the project has by then, so a wrong entry can be corrected.
- An existing draft pull request stays the run's pull request. Draft PR pushes to it and opens no second one.
- **Worktree gone** (deleted by hand, or torn down): the host cuts a new worktree on the existing branch, the local one or else the remote one, and runs the project's setup again.
- **Another folder at its path**, one that git does not know as a worktree or that no stored run accounts for: the run start is refused and names the folder. The host removes nothing there, since it may hold work.
- **A `git worktree remove` of a teardown that a restart cut off** can still delete the kept worktree. So before a run goes into one, the host looks for such a git and ends it, as for a cut-off start. When it cannot tell whether one is alive, or cannot end it, the run start is refused and names the folder. What that git deleted by then stays deleted. When git still knows the folder, the run starts in it, and its agents find the missing tracked files as uncommitted deletions. Two limits: nothing shows a missing file that git ignores, such as an installed dependency, and setup does not run again for it. And a git that was still looking for changes leaves its `index.lock`, so no commit works in the worktree until somebody deletes that file. The dev who wants a whole worktree tears it down first. Otherwise the start is refused as for another folder at its path, and Tear down deletes the rest.
- Git refuses to check out one branch in two worktrees, and the host never overrides that. When the work item has an earlier working run and its branch is checked out elsewhere, the run start fails with git's own message, which names the other folder. A test holds this against real git. A first run makes a new branch, so git refuses any branch name that the clone already has, checked out or not. That message names the branch and no folder.
- With no such branch, the host cuts a fresh branch from main, as for a first run.
- There is no "start clean" choice in the factory. The dev who wants one tears the worktree down first.
- A rework run uses the same branch and worktree. See Rework.

### Teardown

- Teardown is due when every pull request that the project counts for a work item with a factory worktree is merged. See Holding for which ones count and Backend for how the host detects it.
- Even then it is not due yet while the project leaves out a linked pull request that is not merged, open or closed, only because another project had no good poll yet, since that pull request can still count. A merged one makes no teardown wait, since teardown is due whether it counts or not. The host stores its merge with the others, so it is no new merge when it counts later. One whose merge the host cannot read counts as not merged. A new Tracker URL or scope of the other project starts this wait again. See Holding. While every pull request that the project counts is merged and the teardown waits for this, the work item gets no new teardown Notice, also when it is Done. The detail pane says that the teardown waits, and for which project. The host looks again at each later poll of the project.
- **A Done work item without a pull request that counts** waits in the same way when the project leaves one out only because of that missing poll, here also a merged one. With that one, teardown can still be due. Until then the work item gets no new teardown Notice, and the detail pane names the project. After that poll, teardown is due when the pull request counts and is merged. Otherwise the Notice below comes.
- **The way out of that wait:** the wait has no time limit, so a project whose poll keeps failing, for example because of a wrong area path, can hold the teardown back after every restart. The dev's Tear down does not wait for that poll. It works as at any other time, with the confirm described below. The host never ends the wait because of the time or the number of failed polls, since it would then delete a worktree on a guess.
- A pull request that was closed or abandoned without a merge leaves teardown not due, even beside a merged one. Once the work item is Done, that raises the Notice below. When the project counts that pull request, the Notice does not wait for the poll of another project.
- A merge counts for the worktree of the run that came before it. A later run on the same work item starts with none, so an old merge does not end new work, except after a start beside an open pull request. See below.
- For that, the start of a working run stores every linked pull request that is merged by then, also one that only another project counts. It does so only while the project counts no open pull request of the work item. When the host cannot read which of the closed ones are merged, which can happen on Azure DevOps, it stores them all.
- A merge is new only when it has a pull request that is not stored as merged yet. So a stored one stays old when a link is removed, or when the project counts more or fewer pull requests than before because another project was added, changed or removed. A pull request that was only closed when the later run began, and is merged after it, counts for that run, unless that read failed.
- **A run that starts beside an open pull request**, as every rework run does, stores no merge. No merge is due while the project counts the open one. The project can stop counting it, because its link is removed or because another project takes it over. If every pull request that is left is merged, that ends the worktree, also when they were merged before the run, unless the start of an earlier run stored them. The check for unsaved work below still comes first.
- Before any script or skill runs, the host checks the worktree itself: nothing uncommitted, and no commit missing from the remote.
- An untracked file is uncommitted work. A file that git ignores is not.
- A git worktree inside the factory worktree, which an agent can make for itself, counts as uncommitted work, whatever it holds. Git would delete it with the outer one.
- Any other file or git repository in `.claude/worktrees` of the factory worktree counts as uncommitted work too, although git ignores it: the factory wrote that ignore rule itself. An empty folder there counts as nothing.
- A commit is on the remote when the remote's default branch, the run's own remote branch or a merged pull request holds it. Here a linked pull request of any repo counts. The last one covers a squash merge that deleted the remote branch: the host compares with the last commit of the pull request. A commit made after that one is missing from the remote.
- A submodule's local branches and stashes go with the worktree, so a commit there that none of the submodule's remote branches holds counts as missing too. This also covers a submodule that is no longer checked out, since git keeps its repository with the worktree.
- The host looks for uncommitted work last, after its calls to the remote, in the worktree and in each submodule. Git settings that hide untracked files or submodule changes do not count.
- When the host cannot check, for example with no network, the worktree counts as not clean and the Notice says why. A check that takes longer than 20 seconds counts as failed, since a remote can take the connection and never answer.
- **Clean:** teardown runs unasked. A teardown skill's agent may start unasked. The merge is the dev's decision.
- **Not clean:** the inbox gets a teardown Notice with a Tear down action. Nothing is deleted until the dev clicks.
- A work item that reaches Done or Hidden without a merge gets no automatic teardown. It raises the same teardown Notice, a Done one after the wait above.
- A stopped run that never merges keeps its worktree and local branch until the dev removes them.
- **The Tear down action:** the detail pane of any work item with a factory worktree has a Tear down action, behind a confirm that names uncommitted and unpushed work. It names the commits that go with the worktree, on no branch or in a submodule, apart from those that a local branch keeps.
- Tear down asks for that confirm wherever the dev presses it, the teardown Notice's button included. In a window less than 750 pixels wide the confirm is a bottom sheet that closes only by its buttons. See Phone layout.
- When the check for unsaved work fails, the confirm shows the error and still lets the dev tear down.
- The dev's click takes uncommitted work along. A branch with a commit that is nowhere else still stays.
- Tear down is disabled while the work item has an unfinished run. The dev stops the run first.
- No run and no second setup starts on the work item while its worktree is torn down.
- The rules of this section cover the worktree of a working run. A triage worktree never raises a teardown Notice. See Pipeline.
- An adopted worktree, that of a Take over run, is no factory worktree. The factory never removes it: no teardown runs on it, unasked or asked, and it gets no Tear down action and no teardown Notice. See Outside sessions.
- The worktree of a review run is not under the rules of this section either. The host removes it when the review is posted or discarded, and when the dev stops the review run. With Prove ticked, the project's teardown entry runs first. No merge removes it, and it gets no Tear down action and no teardown Notice. See Reviewing pull requests.
- The host runs a teardown script itself, with no agent. For a teardown skill, the host starts a short agent.
- **Plain teardown** applies when the project has no teardown entry. It removes the worktree, then deletes the local branch only when every commit is on the remote or merged. Otherwise the branch stays.
- A project's teardown script or skill replaces plain teardown and decides for itself what to remove.
- The script runs in the worktree, as a setup script does: with its arguments, with the port in `WORKTREE_PORT` and with no other variable. It may delete the folder it runs in.
- The skill's agent runs in the worktree too. It may not push. When it removes its own worktree, its next Bash call can fail once. This was checked with Claude CLI 2.1.358 on 2026-12-25.
- **No free farmhand for a teardown skill:** the teardown waits in the waiting line, unasked or after the dev's click. After the wait, an unasked one runs only if it is still due by the project's latest poll. When it is not, or when that poll failed, it leaves the line without a Notice and the worktree stays. The host looks at the work item again after each later good poll, as if no teardown had been due. An unasked one that is still due then looks for uncommitted and unpushed work. One that the dev clicked runs whether it is due or not, and looks for such work that came during the wait. When there is any, or when the check fails, nothing is deleted and the teardown Notice says why. When the check already failed at the click, the teardown goes on without it.
- A work item whose teardown waits or runs is no seed, and Plant is refused until the teardown ends. See Farm view for its plot.
- A teardown is a stage of the work item's latest working run, `teardown`, beside the stages the run already has. The run stays finished or stopped. The stage's chip opens its transcript, and what a script printed stays in the run files. Plain teardown has no agent and no chip.
- Pause and Stop both end a teardown under way. The Notice then says that the dev stopped it.
- See Commands and consent for what the factory never does.
- **Port check:** Plain teardown stops nothing, which is why the port check exists. See Pipeline for the running app at teardown and the port check after it.
- **Teardown fails** (the script or skill errors, or plain removal fails): the teardown Notice shows the error, and its Tear down action tries again. Nothing retries by itself, not even once a merge comes in after a script or skill that failed or that the dev stopped. Git can forget a worktree that it could not delete in full. The dev's next click then deletes the folder that is left, and the local branch stays. The project's own script or skill does not run there, since git in that folder would act on the clone.
- **The folder is still there after a script or skill that ended well:** the teardown Notice says so. The host deletes nothing.
- **The folder is gone after a script or skill that failed:** no Notice, since there is nothing left to tear down. The outcome stays in the stage's transcript.
- **A restart ends a teardown under way:** at startup the host kills a teardown script or agent that is left over, by the kill rule in Agent runner. It raises the teardown Notice when the folder is still there, merged or not. It leaves the `git worktree remove` of a plain teardown alone, and so does the next teardown, since both want the folder gone. Only a run start ends that git. See Worktree and branch reuse.
- **The branch of a plain teardown that a restart cut off** in its `git worktree remove`: that git can still get done, or the dev's next click deletes what it left. Once the worktree folder is gone, the host deals with the local branch after the project's next good poll, unasked. It checks again, in the clone, that every commit of the branch is on the remote or merged, by the rules above. Then it deletes the branch. When a commit is missing from the remote, when the host cannot check, or when git refuses, the branch stays and the inbox gets a Notice that names it and says why. The host looks once and does not try again. A run that starts on the work item before that look goes on in the branch, as after any teardown that left it, and the host then leaves the branch alone. So it does once the project's own teardown script or skill ran. While the clone's folder is not there, the look waits. Two limits when the dev saves the project before that look: after a new Tracker URL there is no look and no Notice until the old URL is back, and after a new clone path the host looks in the new clone.
- See Inbox for when the teardown Notice closes.
- An unfinished run or an existing factory worktree blocks removal of the project. See Projects.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [Stage failure, resume and restart recovery](https://github.com/kurokeita/agents_farm/issues/10), [Stage failure, resume and restart recovery, change of 2026-12-17](https://github.com/kurokeita/agents_farm/issues/10#issuecomment-7806802712), [Stage failure, resume and restart recovery, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/10#issuecomment-7827954304), [Stage failure, resume and restart recovery, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/10#issuecomment-7828627182), [Stage failure, resume and restart recovery, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/10#issuecomment-7829003598), [Concurrency and cleanup of runs and worktrees](https://github.com/kurokeita/agents_farm/issues/20), [Concurrency and cleanup of runs and worktrees, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/20#issuecomment-7828626834), [Board transitions and what each one triggers](https://github.com/kurokeita/agents_farm/issues/7), [Agent runner design](https://github.com/kurokeita/agents_farm/issues/8), [Agent runner design, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/8#issuecomment-7829003962), [Pipeline stages and per-project switches](https://github.com/kurokeita/agents_farm/issues/9), [Project configuration schema](https://github.com/kurokeita/agents_farm/issues/11), [Project configuration schema, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/11#issuecomment-7828626465), [Autonomy and consent boundaries](https://github.com/kurokeita/agents_farm/issues/13), [Board layout with inbox and transcript panels](https://github.com/kurokeita/agents_farm/issues/15), [Check for the skills a run depends on](https://github.com/kurokeita/agents_farm/issues/17), [Transcript retention](https://github.com/kurokeita/agents_farm/issues/22), [Browser test stages: sign-in and clip attachment](https://github.com/kurokeita/agents_farm/issues/23), [Plot lifecycle and farm growth](https://github.com/kurokeita/agents_farm/issues/25), [Keeping the app alive past the agent that started it](https://github.com/kurokeita/agents_farm/issues/26), [Farmhands walking back to the rest bed](https://github.com/kurokeita/agents_farm/issues/28), [Removing a project](https://github.com/kurokeita/agents_farm/issues/29)

## Inbox

The inbox lists everything that waits on the dev. Each item in it is an inbox entry.

### Entry kinds

The inbox has exactly three entry kinds.

| Kind | What it is |
| - | - |
| Question | An agent asks the dev something and waits for the answer. |
| Notice | The factory reports a condition. |
| Proposed reply | A rework run's reply to a review thread, for the dev to edit, then post or skip. |

- No permission prompt ever reaches the inbox, because the host denies each one at once. See Commands and consent.
- The Fix or Skip question of a rework run is a Question with those two options. See Rework.

### Fields

Every entry carries:

- kind
- project, if any
- work item, if any
- run, stage and agent, if any
- created time
- title
- Markdown body

A Question adds:

- answer options, each with a label and a description
- a multi-select flag
- free text, which is always allowed

A Question's title is "Question from", the stage and the question's header. Its body is the question text.

A Notice adds:

- a reason
- the actions that reason allows, shown as buttons

A Proposed reply adds:

- the review thread's link and excerpt: the first 300 characters of its first comment, as the entry's body
- the reply text, which the dev can edit
- whether it may be in the thread already, after a Post that failed or that a restart cut off

Its title names the thread's file and line, or the pull request. The page keeps an edit until a reload.

### How an entry closes

- Only a Notice that just informs has a Dismiss button. No other entry can be dismissed by hand.
- There is no history list. A closed entry is gone from the inbox, and the transcript keeps the record.
- The count is always what waits on the dev.
- **Question:** closes on the answer, or when the question is canceled or lost.
  - Stop, Pause and interrupt now cancel an open question.
  - A factory restart closes an open question as lost.
  - What the run does after a canceled or lost question: see Run lifecycle.
- **Notice:** closes when its condition ends: the run is retried, continued or stopped, the poll succeeds, or the worktree is gone. A Notice that just informs closes on Dismiss.
- **Proposed reply:** closes on Post or Skip. Skip sends nothing and stores nothing. What Post sends: see Commands and consent.
  - A Post that fails keeps the entry and shows the tracker's error. The tracker can have taken the reply before the error, for example when the connection was lost, so from then on the entry says that the reply may be in the thread already. A Post that is refused while tracker writes are off changes nothing.
  - While a Post is on its way, a second Post and a Skip are refused, so a double click or another tab posts once.
  - When the factory ends during a Post, nobody knows whether the thread got the reply. The factory never posts it again by itself: after the restart the entry says that the reply may be in the thread already, and the dev looks there, then posts or skips.
  - A restart and Delete transcripts leave an unsent reply as it is.
- **Project removal** closes every entry of the project, beside each kind's own rule. Proposed replies are dropped unsent. See Backend.

### Notice conditions

Each row is one condition that raises a Notice. A Notice button does what the action of the same name does elsewhere; see Run lifecycle for Retry stage, Continue, Stop and Tear down.

| Condition | Reason | Body carries | Buttons | Closes when |
| - | - | - | - | - |
| A stage ends failed: an error result, a missing or invalid outcome file, or an outcome file that says failed | failed | the outcome's summary | Retry stage, Stop | the run is retried or stopped |
| A stage ends blocked, including a browser stage that finds nothing answering on the run's port or ends with a criterion that still fails | blocked | the outcome's summary, after the criteria that still fail | Retry stage, Stop | the run is retried or stopped |
| A stage's agent did not load a skill the stage's prompt names | missing skill | the name of the missing skill | Retry stage, Stop | the run is retried or stopped |
| A working directory that the run was started with is not in its worktree | failed | the name of the directory, and the worktree | Retry stage, Stop | the run is retried or stopped |
| A waiting Plant cannot start when its turn comes | not started | why, such as that the work item was closed, and what the tracker or a cut-off start kept | Dismiss | the dev dismisses it |
| Worktree setup fails | failed | the error | Retry stage, Stop | the run is retried or stopped |
| The stop of the outside session or the fork fails at a Take over | failed | which of the two failed, and the error | Retry stage, Stop | the run is retried or stopped |
| Run setup again fails | setup failed | the error | Dismiss | the dev dismisses it, or the run is retried or stopped |
| A factory restart interrupts a run | interrupted by a restart | that the restart interrupted the run | Retry stage or Continue, Stop | the run is retried, continued or stopped |
| Every pull request that the project counts for a work item is merged and its factory worktree is not clean, or could not be checked | teardown due | the uncommitted and unpushed work, or the error | Tear down | the worktree is gone |
| A teardown fails, cannot start, is stopped by the dev, is ended or dropped by a factory restart, or leaves the worktree folder | teardown due | the error, or which of these happened | Tear down | the worktree is gone |
| A work item with a factory worktree reaches Done or Hidden without a merge | teardown due | that a run was stopped and why, when the change stopped one | Tear down | the worktree is gone, or a later poll reads every pull request that counts as merged |
| A project's poll fails with an error the CLI reports as a login problem | auth failed | that the CLI is not logged in, and the command that logs in | none | the project's next poll succeeds |
| A project's poll fails for any other reason, such as a timeout, a network error or a rate limit | poll failed | the CLI's error text | none | the project's next poll succeeds |
| Something still listens on a worktree's stored port after teardown | port in use | the port | Dismiss | the dev dismisses it |
| The worktree of a plain teardown that a factory restart cut off is gone, and its local branch stays | branch left | the name of the branch, and the commits missing from the remote or the error | Dismiss | the dev dismisses it |
| A final browser check passed without a usable clip, the upload of the clip fails, or the factory ended during the upload | clip failed | the reason, with the tracker's own error for a failed upload | Dismiss | the dev dismisses it |
| The factory stops a run because its work item goes to another assignee or gains `ready-for-human`. For a working or rework run, a stop because the item became Done or Hidden shows only in the teardown Notice above. For a triage run, or a run whose worktree folder is gone, it raises this Notice. | stopped outside | what changed on the work item | Dismiss | the dev dismisses it |
| The Summary stage ends | run finished | the run's summary | Dismiss | the dev dismisses it |
| The Judge of a review run ends, and the review draft waits | review ready | the pull request | none | the review draft is posted or discarded |
| A Post review fails | post failed | the tracker's error, and what is left to send | Retry | a Retry sends what is left |
| The binary on disk is no longer the one that the daemon runs | new version | the new version, and the command `agents_farm daemon restart` | none | the daemon is restarted |
| The host cannot use the config file while it runs | config file | the file, the key and the reason, and that the last good `tracker_writes` value holds | none | the host can use the file again |
| Remote access is down: its state is Log in needed or Waiting for approval, it is Reconnecting for 5 minutes without a break, or the `tailscaled` died | remote access down | the state of remote access | none | the next read shows the state On |

- The new version Notice, the config file Notice and the Notice "Remote access is down" belong to no project and to no work item. The factory has at most one of each at a time. See Daemon mode, Config file and Remote access.
- The Notice "Remote access is down" is not raised during setup. See Remote access.
- A crash of the factory raises no Notice of its own. The restart Notice on each run that it interrupted is the only one, and a crash with no run in flight raises none.
- A high gauge of the Signboard raises no Notice, and so no push. Its warning is its color alone. See Signboard.
- The Notice "Review ready" pushes as any inbox entry does. The dev acts on it in the Review tab of the detail pane. Retry on the Notice of a failed post sends only what the tracker does not have yet. See Reviewing pull requests.
- A review run makes no Proposed reply. Its replies to the dev's own threads are part of the review draft.

- A `gh` error is a login problem when it names `HTTP 401` or `gh auth login`. Both were seen with `gh` 2.106.1, for a bad token and for no login.
- An `az` error is a login problem when it names `az login`, `az devops login`, `TF400813` or `requires user authentication`. The last one is the extension's text for a rejected token, read from its source. `az` answers an unknown organization with the same text as a missing login, so the Notice names both causes.
- **Unverified:** that every login error of `az` carries one of those four texts, and that every login error of `gh` carries one of those two texts.
- The Run setup again action is in the detail pane, not on the blocked Notice.
- The teardown Notice closes when the worktree folder is gone, including when the dev deletes it by hand. The host looks for the folder after every poll.
- A failed read of a merge can raise the teardown Notice of a work item without a merge. That Notice closes on the next poll that reads every pull request that the project counts as merged, also while the teardown then waits for another project. While the read of one of them still fails, it stays. A Notice about a teardown that failed, was stopped or was dropped stays too. One limit: when a restart cut off an unasked teardown that no longer waited for a farmhand, and the first read of its merge after that fails, the host does not read that merge again, so the Notice stays until the dev tears down.
- A work item has one teardown Notice at most. A new one takes the place of the old one.
- A Stop or a Pause by the dev raises no Notice. See Run lifecycle.
- After a restart, a Question that was open is closed as lost, and the restart Notice takes its place with Retry stage. See Run lifecycle.
- See Pipeline for the Summary stage, the clip and the port check after teardown.

### Order and where the dev acts

- The toolbar inbox is one flat list across all projects, oldest entry first.
- Each entry in the toolbar inbox shows its project and work item.
- The detail pane's Inbox tab shows the same entries filtered to one work item, in the same order.
- The dev answers and acts in both places with the same controls.
- An Open link on a toolbar entry jumps to the work item.
- Where the toolbar button and its count sit: see Farm view.

### Project-level entry

- The auth-failed Notice and the poll-failed Notice are the only entries with a project and no work item. The rules below hold for both.
- A project has at most one of them at a time.
- It sits in the toolbar inbox with the project's name and no Open link.
- It marks that project's tab with a `!` before the project's name.
- When a poll fails for the other reason than the last one, the open entry changes in place.
- It appears in no detail pane.
- It closes only on the project's next good poll. See Backend for polling and the stale mark.

### Tab title

- The browser tab title is `<prefix> ● <project name>`, with the project on screen. With no project it is the prefix alone.
- The prefix is `Agents Farm` until the dev sets another one in the Farmhands tab of Settings. A blank prefix goes back to `Agents Farm`. A saved prefix changes the title of every open tab at once.
- The count of open entries goes in front, for example `(3) Agents Farm ● agents-farm`. With no open entry there is no count.

### Desktop notifications

- Desktop notifications use the browser's Notification API.
- Every new entry of any kind notifies, unless the page has the keyboard focus. So one also arrives while the tab shows on a second monitor, or behind another app.
- A browser that is subscribed to push raises no desktop notification. The push shows in its place, also while the page has the focus, so each entry shows once. The rules of this section hold for a browser that is not subscribed. See Push notifications.
- Nothing arrives when the tab is closed.
- A click on a notification focuses the tab and opens the entry's work item on the Inbox tab of its detail pane, or the inbox for an auth-failed or poll-failed Notice.
- One on/off switch sits in the Notifications tab of Settings. It is on by default, and the browser remembers when the dev turns it off.
- The page asks for the browser permission at the first click or key press anywhere on it, and when the dev turns the switch on. It asks nothing while the switch is off. The switch shows on until the dev answers. When the dev refuses, or the browser blocks it, the switch flips off and says why. A question that the dev closes without an answer flips it off too, and the page asks again after the next load. In a browser without the Notification API the switch is disabled and says so.
- The switch's hint says that nothing arrives when the tab is closed, and that the system settings must allow notifications too. The page cannot see that setting: with the browser blocked there, the switch shows on and nothing arrives. While the permission is missing, the reason takes the place of the second part.
- The entries of the first snapshot of a stream, at start and after every reconnect, do not notify.
- A notification names the kind of entry, the project, and the work item's number and title. While the title is not known, before the first poll returns, it has the number alone. An auth-failed or poll-failed Notice has no work item, so it names only the kind and the project. The entry's own title and body stay out, because the operating system shows a notification outside the page, possibly on a lock screen.
- The `tag` of a notification is the entry's id, so the browser shows one when several tabs are open. An id is never used again, and the browser keeps tags apart per origin, so the id needs no prefix.
- Turning the switch on or off in one tab does the same in every other open tab at once, through the browser's `storage` event. Clearing the site data turns it on.
- An entry that changes in place, such as a poll-failed Notice that becomes auth-failed, does not notify again.
- When the permission is taken away later, the switch shows off with the reason. The browser still remembers the dev's choice, so the switch is on again once the permission returns. The page learns of it from the `change` event of the browser's permission status, which [Chromium has since 43 and Firefox since 46](https://developer.mozilla.org/en-US/docs/Web/API/PermissionStatus/change_event).
- A click closes the detail pane when an inbox that is not pinned has to show, and opens a pinned inbox that was closed.
- A click also closes an open Settings and an open Add project dialog. When the open tab of Settings or the dialog holds unsaved changes, a warning over it says that they will be lost. Leave closes it and opens what the notification points to. Cancel and Escape close only the warning, and what was typed stays. A field changed back to its saved value is not a change. While the warning shows, a click on another notification replaces the first.
- While a save is on its way, the warning shows with Leave disabled. Once the save succeeds nothing can be lost, so the click goes on by itself, also when the auth check failed. When the save fails, the dev chooses.
- With no project left, a click only focuses the tab. At the desk the Add project dialog stays as it is.
- A tap on a push notification follows the same rules as a click. See Push notifications.

Checked against the documentation on 2026-12-25:

- [Firefox allows a permission request only in response to a click or a similar gesture, since version 72](https://developer.mozilla.org/en-US/docs/Web/API/Notification/requestPermission_static#browser_compatibility). [Chromium's source](https://chromium.googlesource.com/chromium/src/+/main/third_party/blink/renderer/modules/notifications/notification.cc) only logs a violation without one. So the page waits for the first one instead of asking while it loads.
- Both browsers need a [secure context](https://developer.mozilla.org/en-US/docs/Web/Security/Defenses/Secure_Contexts) for notifications. `localhost` and `127.0.0.1` count as one, and a remote name is HTTPS, so it is one too.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [Inbox protocol detail](https://github.com/kurokeita/agents_farm/issues/19), [Board transitions and what each one triggers](https://github.com/kurokeita/agents_farm/issues/7), [Agent runner design](https://github.com/kurokeita/agents_farm/issues/8), [Pipeline stages and per-project switches](https://github.com/kurokeita/agents_farm/issues/9), [Pipeline stages and per-project switches, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/9#issuecomment-7828626117), [Stage failure, resume and restart recovery](https://github.com/kurokeita/agents_farm/issues/10), [Stage failure, resume and restart recovery, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/10#issuecomment-7827954304), [Stage failure, resume and restart recovery, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/10#issuecomment-7828627182), [Backend architecture: persistence, polling and realtime channel](https://github.com/kurokeita/agents_farm/issues/12), [Autonomy and consent boundaries](https://github.com/kurokeita/agents_farm/issues/13), [Rework after the draft](https://github.com/kurokeita/agents_farm/issues/16), [Check for the skills a run depends on](https://github.com/kurokeita/agents_farm/issues/17), [Concurrency and cleanup of runs and worktrees](https://github.com/kurokeita/agents_farm/issues/20), [Concurrency and cleanup of runs and worktrees, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/20#issuecomment-7828626834), [Browser test stages: sign-in and clip attachment](https://github.com/kurokeita/agents_farm/issues/23), [Removing a project](https://github.com/kurokeita/agents_farm/issues/29)

## Backend

The backend is one Rust process, the host. It keeps durable state in one SQLite file, keeps run files beside it, pushes events to the frontend over one server-sent event stream, takes commands as HTTP POST requests, and polls every project on a timer. In phase 2 it also takes the login of a remote caller, keeps the trusted devices, reads the state of its `tailscaled` while remote access is on, sends a push notification for each new inbox entry, and reads Claude's usage and the machine's resources on a timer. See Push notifications and Signboard. See Remote access for which requests it answers, and Security of the page for how it keeps the pages of other sites out.

### Factory data folder

- The factory keeps everything it stores in one data folder.
- The data folder defaults to a folder under the home directory.
- The data folder holds the SQLite file, the run files and the config file `config.toml`. In daemon mode it also holds the daemon's log, `daemon.log` and `daemon.log.1`. While remote access is on, or was on before, it holds the folder `tailscale`. See Config file, Daemon mode and Remote access.
- One factory runs on a data folder at a time, daemon or foreground. It holds a lock on a file in the folder, and a second one says so and ends before it opens the SQLite file. That is a refused start: the second one exits with 1 in the foreground, and with 0 under the unit of daemon mode, after it wrote the reason to `daemon.log`. See Daemon mode. On a file system without locks the factory prints that and goes on.
- Nothing the factory stores lands in a project's clone or in a worktree, with three exceptions in the clone: the factory worktrees, git's own record of each, and one ignore rule in the clone's exclude file. See Factory worktrees below.

### What the SQLite file stores

The SQLite file holds:

- Each project's setup and settings, with its git identity and with its stage notes and stage skills per stage name. See Projects. For an Azure DevOps project also the id of its repo, once the host has read it. See Trackers.
- Each project's saved filters for its seed bag and its warehouse. See Farm view.
- Each farm's plot list: the position and the work item of every plot, empty plots included, so a plot keeps its place across a restart.
- Each run, with its run settings: reviewer count, browser checks, model tiers and efforts. For a review run also its Prove tick.
- With each review run: its pull request, and the commit that it read. These records are the one source of the four review marks. See Reviewing pull requests.
- Each review draft: its summary, its findings with the dev's edits and whether each is dropped, and the replies to the dev's own threads with the switch of each reply and of each resolve.
- Each item of a review that the tracker took at Post review, and the verdict that the dev picked. So a Retry after a failed post sends only what is left, and a posted review stays readable.
- The instruction files ticked when the run started, its start directory and its added directories.
- Each run's current stage and its paused condition.
- Each run's queued feedback.
- Whether the post of each run's clip has begun, and how it ended. See Pipeline.
- The rows that a rework run was started with. A finding is named by its run and its place in that run's Judge list, and a review thread by the tracker's id. Each has its instruction, its Details tick and its text as the list had it at the start. With them go the dialog-wide instructions, the link of the pull request, the last commit of the branch from before the run and the one after its first Fix, and whether the remote branch has the latter. What became of each row is in the outcome file.
- Each agent's session id, and its farmhand number until its run pauses.
- Each value that is one for the whole factory, as JSON text under its key in one settings table. A `dev.` key is a value that the dev sets, a `host.` key one that the host owns. See [ADR 0004](adr/0004-factory-wide-values-in-one-settings-table.md). A data folder from before that table has its values moved at the first start.
- The default run settings, under `dev.` in the settings table.
- The tab title prefix, under `dev.` in the settings table. No run stores a copy of it.
- Hide others' items, under `dev.` in the settings table.
- The farmhand limit, under `dev.` in the settings table.
- The process id and start time of each agent and each script the host starts. Orphan cleanup at startup needs both. See Run lifecycle.
- With each working run: its branch, the port of its worktree and the setup entry it started with. A kept worktree has those of the work item's latest working run, and its path follows from the clone, the factory id, the project and the work item number. See Pipeline.
- The waiting line, with the request time and the run settings of each entry, and the rows and instructions of a rework run. For a waiting Plant also what its start is about to do, before it does it: the worktree and the branch it makes, its claim, the ready tags it removes and the Azure DevOps state from before.
- The path of the data folder at the last start, under `host.` in the settings table. See Run lifecycle.
- The factory id: eight random hexadecimal digits, made at the first start on the data folder and never changed. Also under `host.` in the settings table.
- Whether the dev asked for a teardown that waits or runs.
- Whether the `git worktree remove` of a plain teardown is under way or was cut off by a restart, until the branch is dealt with. See Teardown.
- With each run: whether its work item was ever seen without `ready-for-human`, and the outside edit that the teardown Notice names. See Run lifecycle.
- Open inbox entries, and whether the Post of a Proposed reply is on its way or was cut off. See Inbox.
- For each work item, the merged pull requests that a teardown was due for or that a run start stored, and whether a run start stored them, which makes them old. See Teardown.
- For remote access: whether the switch is on, the remote names, and the salted hash of the password. See Remote access.
- The trusted devices: for each one the hash of its token, its label, when it was let in and when it was last seen.
- The count of wrong tries of the password, and the lock.
- For push: the VAPID key pair, and one subscription per push endpoint, with the endpoint, the `p256dh` key and the `auth` secret that the browser gave, the device's name and the time it subscribed. See Push notifications.

The SQLite file never holds:

- Local state. The host derives it again on every poll.
- Tracker facts. They live in memory, and the host fetches them again at startup.
- Stream log content.
- Any secret, or a path to one. For browser checks the factory stores only the name of the browser skill. Of the password and of a trusted device's token it stores only a hash. The one exception is push: the VAPID key pair, which the factory made itself, and the keys of each subscription.

A finished run stays in the SQLite file, listed with its stages and results, until its project is removed.

The id of a project, a run, an agent or an inbox entry is never used again, so nothing left over from a removed project can attach to a new one. These tables are `INTEGER PRIMARY KEY AUTOINCREMENT`. A file from before that is changed once, at startup, in one transaction that keeps every row and column.

### Run files

- Run files are plain files in the data folder.
- Each run has one folder: `runs/<run id>`.
- Each agent has one stream log and one outcome file in its run's folder: `agent-<agent id>.jsonl` and `agent-<agent id>.outcome.json`. The outcome file is one JSON object with `status` and `summary`, and `pullRequest` for Draft PR. An agent that may write files leaves its report in `agent-<agent id>.report.json`, with the same shape.
- A setup or teardown script is stored as an agent with no session of its own: its process id and start time are in the same place, and it has the same files. What it prints goes to `agent-<agent id>.output.log`, and its stream log stays empty.
- See Agent runner for what the host writes to the stream log.
- The report file path that the host gives an agent points into the run's folder, outside the worktree.
- The clip of a run is kept as a run file. The detail pane plays it from there. The outcome file of its Final browser check holds `clip`, the path inside the run's folder, or `clipFailed`, why there is none.
- The route of a clip is `GET /api/agents/{agent}/clip`. It checks the path again, serves no other file and answers 404 without a clip. It answers a range request with only that part, so the player can jump.
- Run files outlive the teardown of the worktree.

### Factory worktrees

- Factory worktrees live in the project's clone, at `<clone>/.claude/worktrees/<name>`. The place is the same for every project, and there is no setting for it. When the clone path goes through a symlink, `<clone>` is its real path, since git records a worktree under that one.
- A triage run's name is `<work item number>-triage-<factory id>-<project id>-<tracker>`, a detached checkout of the remote's default branch. The name for a working run and its rework runs is `<work item number>-work-<factory id>-<project id>-<tracker>`, on the run's own branch, for example `412-work-ab12cd34-2-acme-shop`.
- `<tracker>` is the owner and the repo on GitHub, and the organization and the project on Azure DevOps. The whole name holds only lowercase letters, digits and single hyphens, since a setup script often makes a container name or a host name of it. So capitals become lowercase, each run of other characters in `<tracker>` becomes one hyphen, and none starts or ends it. Two trackers can give the same `<tracker>`: the project id keeps the folders of two projects apart.
- Limit: one project whose Tracker URL changes to one with the same `<tracker>` keeps the same paths. A new triage run then deletes the folder of an unfinished triage run on the same number under the earlier URL. A new working run is refused while the earlier one's folder is there, so no work is lost.
- The dev's own worktrees and those of another factory can be in the same folder. The host lists, reuses, counts and tears down only the folders whose name carries its own factory id. So two factories can share a clone, also when both hold the project under the same project id. See Run lifecycle for a copied data folder.
- One worktree is not under this rule: the one that a Take over run adopts. It is a git worktree other than the project's clone, wherever the dev put it. It keeps its own name, which carries no factory id. The run works in it, and the host never removes it. It is no factory worktree. See Outside sessions.
- A review run's worktree is a detached checkout at the head commit of its pull request, with no branch. It is cut for that one review, also when the work item has the worktree of a working run, and the host removes it when the review is posted or discarded. It is not the work item's factory worktree, and the rules of Teardown do not cover it. See Reviewing pull requests.
- Before the host cuts a worktree, it makes git ignore `.claude/worktrees/`, so `git status` in the clone shows no factory worktree. The rule goes into the clone's local exclude file, `info/exclude`, so no tracked file changes and nothing is committed. Git names the file, which for a clone that is itself a linked worktree is in the main repository.
- The host writes the rule once. An exclude file that already has a line for `.claude` or `.claude/worktrees` stays as it is. When the file cannot be written, the run does not start, and the error names the file.

**Unverified:** that an agent in a worktree inside the clone does not also load the `CLAUDE.md` of the clone through the parent folders. The Claude Code docs say that it loads from the worktree, and say nothing about the parents.

### Event stream

- One server-sent event stream carries farm updates, token-level transcript events and inbox entries to the frontend.
- Every connect starts with a full snapshot of the farm and the inbox, then live events.
- The first snapshot of every stream carries the build version of the factory. See Installed app for what the page does with it.
- The backend keeps no event history and replays no missed event.
- The backend sends a heartbeat on the stream every 15 seconds. See Frontend stack for how the frontend uses it.
- Every event carries data, `{}` when it has nothing to say, because a browser drops an event without data.
- Limit at the desk: each open tab holds one stream, and a browser allows about six connections to one host over HTTP/1.1. With a sixth tab of the factory in Chromium, or a seventh in Firefox, commands wait until a tab is closed. Under a remote name the stream also arrives over HTTP/2, seen through Tailscale Serve with client 1.106.7.
- Under a remote name the stream answers 401 to a device that is not trusted. The open streams of a trusted device end at once when it is removed, when its 14 days end and when the password changes. See Remote access.
- A transcript opened late loads from its stream log first, then follows the stream.
- The transcript load is `GET /api/agents/{agent}/transcript`. It returns `events`, each with its `line`, and `lastEventAt`. It also returns `earlier`: the events of the agents that worked at the same place of the same stage of the run before this one, the oldest first. Only a parallel stage has more than one place, so a reviewer never gets the events of another. An earlier agent whose log is deleted or whose files are damaged is left out. An unknown agent answers 404.
- When the stream log is gone, the load answers 410 and the transcript shows "transcript deleted" instead of loading. An agent that never started has no log of its own, so its load answers 410 when the logs of all the agents before it are gone.
- An `agent` event is one normalized agent event. It names its `project`, `workItem`, `run`, `agent`, `stage` and `line`, and its `event` has a `type`: `stage-start`, `text` (token-level), `message`, `thinking`, `tool-call`, `tool-result`, `activity` or `stage-end`, which carries the outcome.
- `line` is the event's line in the stream log: 0 for `stage-start`, one past the last line for `stage-end`. The page uses it to drop events that the load already returned.
- `activity` is a line with nothing to show, such as thinking that arrives empty. It keeps the time since the last event true.
- `agent` events cover every project. The page keeps only those of the agent whose transcript is open.
- A reader too slow for the stream gets a `missed` event. The page then loads the open transcript again, as it does after every reconnect.
- A work item in the snapshot carries its `body`, `agentActive`, and `pending` while the writes of its Plant or its move are on their way.

### Commands

- Plant for triage is `POST /api/projects/{id}/work-items/{number}/triage`. Plant and Start work for a working run are `/work` on the same path. Both return once the run-start writes are through and the run is stored. When no farmhand is free, they return once the Waiting run is stored. Both answer with the run's id as `run`.
- The body of both is the run's full settings: `reviewerCount`, `browserChecks`, `judging` and `doing` (each a `model` and an `effort`, null while unset) and `instructionFiles`. Settings outside the offered values, and a file that is not in the project's list, are refused before anything is written. A work item that another project holds answers 409.
- Each tab of Settings has its own Save, which saves the values of that tab alone. See Settings. The farmhand limit is refused for anything but a whole number in the range. A saved tab title prefix comes back as stored, trimmed or back to the default. The snapshot carries the farmhand limit, the run defaults, the tab title prefix and Hide others' items. When a Save fails, the pane stays open on that tab with the error, and what the other tabs saved stays saved.
- A filter is saved with `PUT /api/projects/{id}/filters/{panel}`, where the panel is `seed-bag` or `warehouse`. The body is the whole filter: `tags`, `match` (`or` or `and`) and `id`. It answers 404 for an unknown project and 409 for one that is being removed. The snapshot carries the saved ones as `filters`, by project id and then by panel.
- Every action of the Move to menu is `POST /api/projects/{id}/work-items/{number}/move` with an `action`: `ready-for-agent`, `ready-for-human`, `new`, `publish`, `unpublish` or `send-back`. The host reads the work item before the writes and again after them, and then returns. It answers 409 for an action that does not apply, for a work item with an unfinished run or another move on its way, for one that another project holds, and while tracker writes are off. A run start on a work item that is being moved answers 409 too. A pending move keeps the plot of its work item, so a move that fails finds it in its old place.
- Dismiss is `POST /api/inbox/{id}/dismiss`. It answers 409 for an entry that has no Dismiss.
- Post is `POST /api/inbox/{id}/post` with the text as `reply`, and returns once the tracker has answered. A closed browser tab does not cut it off. It answers 400 for a blank text, 409 while tracker writes are off, and 502 with the tracker's error. Skip is `/skip` on the same path. Both answer 409 for an entry that is on its way or closed. A Proposed reply in the snapshot carries its thread's `url`, the proposed `reply` and `mayBePosted`.
- A run in the snapshot carries `stages`: the stages it has reached, in order, each with its latest agent.
- A run in the snapshot carries `port`: the port of its app, or null when its worktree has no setup entry or is gone.
- Run setup again is `POST /api/runs/{id}/setup`. It answers 409 when the action does not apply.
- Tear down is `POST /api/projects/{id}/work-items/{number}/teardown`. It returns once the teardown has started or waits for a farmhand. It answers 404 for a work item with no factory worktree, and 409 while a run or another setup or teardown is on its way.
- The confirm reads `GET /api/projects/{id}/work-items/{number}/unsaved`: `uncommitted`, the lines of `git status`, one for each file or git repository that git ignores in `.claude/worktrees`, and one for each git worktree inside this one; `lost`, the commits that go with the worktree; and `commits`, those missing from the remote that a local branch keeps. It answers 502 when the host cannot check.
- A poll in the snapshot carries `worktrees`: every work item with a factory worktree or a teardown that is not over, keyed by its number, each with `tearingDown`, and with `waiting` while that teardown waits for a farmhand. It is known before the first poll returns. While an unasked teardown waits for the first good poll of other projects, `waitsFor` lists their names. Otherwise it is left out.
- Delete transcripts is `POST /api/projects/{id}/work-items/{number}/delete-transcripts`. It answers 409 while a run, a repeated setup or a teardown of the work item is not over. Its confirm reads `GET /api/projects/{id}/work-items/{number}/transcripts`: `runs`, how many runs still have a stream log or a clip, and `bytes`, the size of those files.
- The Fix dialog reads its rows from `GET /api/projects/{id}/work-items/{number}/rework`. `findings` are the parked ones, each with its `run`, its `number` in the Judge's list, its score and verdict, and as `reason` why it was not fixed. `threads` are the unresolved review threads of the last good poll, each with its `id`, `url`, `file`, `line`, `comments` and `addressed`. It answers 404 for a work item that the poll does not list.
- The Threads tab reads `GET /api/projects/{id}/work-items/{number}/threads`, which asks the tracker at once. `comments` are those of the work item, each with its `author`, `body`, `format` and `url`. `pullRequests` has one entry with a `url` per linked pull request that the project counts, open or closed. Each of these parts has either `read`, the list, or `error`, why it could not be read, so one that fails hides no other. A thread is as for the Fix dialog, with `resolved` in place of `addressed`, and `unread`, how many more comments the tracker has. It answers 404 for a work item that the poll does not list.
- The Overview tab reads `GET /api/projects/{id}/work-items/{number}/related`, which asks the tracker at once and writes nothing. It is a list with one entry per kind of relation: `kind`, the name of the relation; `items`, the first 100; and `unread`, how many more the tracker has. An item has its `number`, `url`, `title`, `kind`, `state` and `closed`. `title`, `kind` and `state` are null when the tracker does not tell. It answers 404 for a work item that the poll does not list, and 502 with the tracker's error.
- Fix is `POST` on the path of the Fix dialog's rows, and answers like Plant. The body has the run `settings`, the dialog-wide `instructions` and the picked `rows`. A row is `{"finding": {"run", "number"}}` or `{"thread": {"id"}}`, with an optional `instruction` and `details`. The host takes the text of a row from its own list, never from the page. It answers 400 when nothing is picked and the instructions are blank, and 409 for a row that is no longer listed, a work item without an open pull request of a factory run or of another person, a worktree that is not on the run's branch, and a remote branch whose commits the worktree cannot take over.
- Remove is `POST /api/projects/{id}/remove`. It returns once everything is deleted. It answers 409 with every blocker while something blocks the removal, and 500 when a run folder cannot be deleted. Its confirm reads `GET /api/projects/{id}/transcripts`: `runs`, how many runs the project has, and `bytes`, the size of their stream logs and clips.
- A poll in the snapshot carries `removalBlockers`: why the project cannot be removed yet, one text per blocker, and empty when nothing blocks it. The host checks again on the command.
- From the start of a removal every command that would start or change something in the project answers 409: a run start, a move, a setup, a teardown, Refresh of the project or of one work item, Delete transcripts, a save of the project and a second Remove.
- The run actions are `POST /api/runs/{id}/pause`, `/stop`, `/retry` and `/continue`. `/retry` is Resume as well as Retry stage: it is Resume when the run's latest agent was interrupted, which each run in the snapshot says with `interrupted`. It takes an optional `note`. `/continue` does the same as `/retry`, for a run whose Notice has the action `continue`. When no farmhand is free, `/retry` returns once the run waits. `/stop` on a waiting Plant is the un-plant. A run in the wrong state for the action answers 409, and so does `/pause` on a waiting Plant.
- Feedback is `POST /api/runs/{id}/feedback` with the `text`, and `now` for interrupt now. Empty text answers 400 and a finished or stopped run 409. A run in the snapshot carries `feedback`: what no agent has read yet, oldest first.
- A run start reads the work item's facts again first, so an assignment made since the last poll is never taken for the run's own claim. It cuts the worktree before it writes, so a failed cut leaves the tracker untouched. The claim and the tag removal are two `gh issue edit` calls, and the host releases the claim when the tag removal fails.

- Remote access adds these commands: the login with the password, Log out, the list of the trusted devices and the Remove of one, and, at the desk only, the switch, the save of the remote names and the save of the password. See Remote access for each.
- Under a remote name every command but the login answers 401 to a device that is not trusted, and each desk only command answers 403: those of remote access above, the add and the removal of a project, a save of a project field that names a folder on the machine, and the folder listing of a path picker.
- Every command from the frontend is an ordinary HTTP POST request: a Plant, an answer, feedback and every other action.
- Each request returns its own success or error.
- The backend passes tracker content to the frontend untouched, except the quotes of Azure DevOps Markdown. See Frontend stack for rendering and sanitizing.

### Polling

- Every project polls on its own timer, whether or not its farm is open.
- The interval is 60 seconds. The frontend offers no interval setting.
- A poll reads the project's work items with their tracker facts, linked pull requests included. See Trackers.
- A poll also reads the unresolved review threads of each Drafted or Ready-for-merge work item whose pull request a factory run opened, with one call per pull request. So do Refresh and the read after a move. The link in the Draft PR outcome comes from an agent, so it counts only for an open pull request that the tracker links to the work item, in the run's own repository. A failed read of the threads fails the poll, and the last count and threads stay.
- A work item in the snapshot carries the count as `unresolvedThreads`. It is null without an open pull request that a run opened.
- After a poll the host derives local state again and sends the changes on the event stream.
- After startup, stored plots, runs and inbox entries show at once, with the stale mark, until the project's first poll returns. The seed bag and the warehouse fill when that poll returns.
- Two factory instances may poll the same project. Each keeps its own runs, so nothing collides unless the dev starts a run on the same work item from both.
- Removing a project stops its polling. A poll that was reading at that moment stores nothing and raises no Notice.
- On GitHub the work items of a poll are one `gh api graphql --paginate --slurp` call that reads every issue, open and closed, with `viewer { login }` as "me". `--paginate` reads past the 100-per-page cap. A full read costs one GraphQL point per 100 issues, so no changed-since read is used. The `issues` connection never returns pull requests.
- A poll that exits non-zero or prints output the host cannot parse is a failed poll.
- Every `gh` and `az` call of the host has 60 seconds to answer, in a poll and everywhere else. After that the host kills it with its child processes, and the call fails with an error that names the CLI and the limit. A write that was killed can still have reached the tracker. The one call without a limit is `gh pr comment --attach`, since the upload of a clip can take minutes. The same goes for `curl` on Azure DevOps.
- The snapshot carries the latest poll of every project, keyed by project id: a status of waiting, failed or ok, the derived work items, Hidden ones and those that only other projects hold left out, and the plot list: one work item number per plot in order, null for an empty plot. Only a good poll changes the plots. A changed Tracker URL clears them; another spelling of the same repo is not a change, since the host saves the URL as `https://github.com/owner/repo`. Any status but ok is the stale mark. A project is waiting, with no work items, until its first poll returns, and again after its Tracker URL changes. A poll of the old Tracker URL that returns after the change is dropped. A poll also carries `runs`: each work item's runs, newest first, keyed by work item number. A run has its `id`, `stage`, `state`, its reviewer count as `reviewers`, its `stages`, and `lastEventAt`, which is null when its stage has no stream log: no agent started, or the logs were deleted. `stages` holds each stage that the run has reached, with its latest `agents`: one, or one per reviewer. It is empty for a waiting Plant. They are there from the start, so a stored run's transcript opens before the first poll returns.
- A poll in the snapshot carries `reading`: true while the project is being polled, on its timer or for a Refresh.
- The host sends a fresh snapshot when a poll begins and when it ends.

### Refresh of a project

- The Refresh button in the top bar polls the project in view at once. It is `POST /api/projects/{id}/poll`.
- It is an ordinary poll that starts early: it changes the farm, raises and clears the Notice, and writes nothing to the tracker, as a timed one does.
- The project's timer starts again when that poll ends, so the next timed poll comes one interval later. The other projects keep their timers.
- While a poll of the project is reading, the command starts no second one. It waits for the one that is reading.
- It returns once the poll has ended. It answers 502 with the error of a failed poll, and 404 for an unknown project.

### Refresh of one work item

- The Refresh button in the detail pane triggers one tracker read for that work item, outside the polling loop. It is `POST /api/projects/{id}/work-items/{number}/refresh`.
- The result replaces the work item's tracker facts in memory, also in the other projects that list it. A work item that is Hidden now leaves those too.
- On Azure DevOps a Refresh can find nothing because the work item left the project's own area path or iteration. The other projects then keep it until their next poll. The same goes for a Hidden one without a plot, a run or a worktree in the project, since that read cannot tell the two apart.
- The host derives local state again and sends the change on the event stream like a poll result.
- The project's timer is untouched. A poll that was reading during the Refresh is dropped, since it may hold older facts, and starts over at once.

### Auth check

- Every poll doubles as the auth check, including the first poll at startup. There is no separate check at startup. The one other check runs when the dev saves a project. See Projects.
- A failed poll raises one Notice for the project and marks the project's data as stale. See Inbox and Farm view.
- Polling continues after a failure.
- The first successful poll clears the Notice and the stale mark, so logging in again is all the dev has to do.

### Merge detection

- The poll reads the linked pull requests of every work item.
- On Azure DevOps a poll also reads every work item that has a factory worktree, even one that left the project's area or iteration. Otherwise a work item that is Done could leave the poll before its merge is seen.
- When every pull request that the project counts for a work item with a factory worktree is merged, the host raises a teardown-due event. It waits with that while one that is not merged can still come to count with the first good poll of another project, after a start or after a new Tracker URL or scope of that project. See Teardown.
- A failed read of a merge is logged and tried again on the next poll. It does not fail the poll.
- The host raises the event once and records it in the SQLite file, so a restart does not raise it again.
- See Run lifecycle for what the event leads to.

### Environment overrides

| Override | Default | Reason |
| - | - | - |
| Data folder | A folder under the home directory | A development instance never opens another instance's SQLite file. |
| Port | 4510 | Same as the data folder. |
| Poll interval | 60 seconds | Tests poll in a fraction of a second. |
| Heartbeat interval | 15 seconds | Tests read a heartbeat without waiting 15 seconds. |
| Grace period of Pause and Stop | 10 seconds | Tests reach the kill without waiting 10 seconds. |
| Time limit of a `gh` or `az` call | 60 seconds | Tests reach the limit without waiting 60 seconds. A dev with a very large tracker allows a longer read. |
| Time limit of a `git` command that talks to a remote | 5 minutes | Tests reach the limit without waiting 5 minutes. A dev with a very large repository allows a longer fetch. |
| Highest farmhand limit | 24 | A dev whose machine and plan can carry more agents allows a higher limit. |
| Tracker writes | on | The dev tries the factory without changing a real tracker. |

- Each override is an environment variable. All but the data folder are also keys of the config file, `config.toml` in the data folder. A variable that is set wins over the file, and the file wins over the default. See Config file for the keys, the variables and a file that the host cannot use.
- The data folder has a variable only, `AGENTS_FARM_DATA_DIR`, since the config file lives in that folder.
- Tracker writes is the only setting that the host reads while it runs. It reads `tracker_writes` from the config file again on every use, so a change needs no restart. A set `AGENTS_FARM_TRACKER_WRITES` variable wins over the file and pins the switch until a restart. No other file is read: the factory has no env file.
- For the variable, any value but `on` is off, so a typo never writes to a tracker. In the file the key is a TOML boolean, and any other type makes the file one that the host cannot use.
- The host checks the switch every second. It logs the setting at startup and on every change, and sends a fresh snapshot, whose `trackerWrites` says whether they are on. The top bar shows "Tracker writes off" while they are off.
- While tracker writes are off, the host skips the claim, the state move, the tag removal and the claim release, and logs each skip. A Stop then leaves a claim made earlier on the work item. A new agent is told to write nothing and to put its label and comment, or its pull request's title and description, in the outcome's summary. It cannot push either.
- An agent keeps the setting it started with, so a change to off does not stop an agent that is already live. Pause or Stop does.

- The data folder and port override is a requirement, not a convenience. An agent may build and run the backend in its worktree to test it. Without the override that instance would find the released factory's data folder in use and end, or, with the released factory down, take over its runs.
- In development the backend port is also the target of the frontend dev server's proxy. See Frontend stack.

### Single-binary release

- The release is one binary with the frontend bundle embedded in it.
- `rust-embed` embeds the bundle. See Frontend stack for the build steps.
- The backend serves the bundled frontend files from the same port as the API and the event stream.
- The released factory runs as an installed binary, never from the clone. After the first release this repo is the first project set up in the factory, and agents that edit it in their worktrees must not be able to change or restart the factory that runs them.
- GitHub Actions builds the binary for four platforms: Linux x64, Linux ARM, macOS Apple silicon and macOS Intel.
- Pushing a version tag starts the build. It stops when the tag is not `v` plus the version in `Cargo.toml`.
- The build makes a draft release with one archive per platform and their checksums. The dev publishes it by hand.
- Publishing the release pushes a formula with the same archives to the Homebrew tap `kurokeita/homebrew-brew`. Not earlier: nobody can download the archives of a draft.
- The macOS binaries are not signed or notarized, so macOS blocks a downloaded copy until the dev allows it.
- The formula has no `service` block, so `brew services` does not run the factory. Its caveats say that the daemon keeps running the old binary after an upgrade until `agents_farm daemon restart`. See Daemon mode for the binary's command line and for an upgrade.
- No crate is chosen for SQLite or for server-sent events.

**Unverified:** no Rust crate was checked for SQLite or server-sent events, and `rust-embed` was checked in its registry and docs only, never run.

### Development mode

- A watcher waits for saves to settle, builds, and restarts the backend only when the build succeeds. Agents write this codebase and save in bursts, so a broken half-edit must never take the backend down.
- A reload is a real restart: agents die and their runs come up paused. See Run lifecycle.
- The frontend's event stream reconnects after the restart. See Frontend stack.
- A development instance sets its own data folder and port through the environment overrides.
- In development the dev turns tracker writes on and off in the `config.toml` of the development data folder, not in the repo's `.env`.
- Development has no `Content-Security-Policy`, since Vite serves the page there. See Security of the page.

### Transcript retention and deletion

- The factory never deletes a transcript by itself: not by age, not by size, and not when the work item reaches Done.
- One action in the work item detail pane deletes the stream logs of every finished run of that work item.
- A stopped run counts as finished.
- The action is refused while the work item has an unfinished run (running, paused or waiting), so resume and live transcripts never break.
- A confirmation shows how many runs and how many MB will go.
- The action works the same on a Done work item opened from the warehouse.
- The action deletes stream logs and every video in the runs' folders, also one that no outcome names. The copy of a clip on the pull request stays. Outcome files stay, the run stays listed with its stages and results, and parked findings stay in the Fix dialog.
- What a setup or teardown script printed is not a transcript, so its `agent-<agent id>.output.log` stays.
- Where the transcript was, the detail pane shows "transcript deleted". Stream logs removed by hand from the data folder show the same text.
- The factory leaves the Claude CLI's own session store alone. A deleted transcript may still exist there until the CLI prunes it.
- The factory shows no size of the transcripts apart from that confirmation. The Signboard shows how full the disk is and the size of the worktrees. See Signboard.

**Unverified:** a size of 10 to 100 MB of stream logs per run is an estimate from local Claude session file sizes, not from a real factory run.

### What project removal deletes

- Removing a project deletes every row and file the factory holds for it: its setup, settings, saved filters and stored plot places, its inbox entries, and its run records, stream logs and outcome files.
- The inbox entries are Notices, and Proposed replies, which are dropped unsent. No Question can exist, since a Question belongs to an unfinished run. See Inbox.
- Removal is the only action that deletes outcome files and run records.
- The run folders go first, and then all rows in one transaction. When a folder cannot be deleted, the project stays listed with all its rows and the error names the folder. Remove then continues where it stopped.
- The values of the Factory group of Settings belong to no project and stay, the farmhand limit included.
- See Projects for what blocks removal, its confirmation, what follows it and what it leaves alone.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [Backend architecture: persistence, polling and realtime channel](https://github.com/kurokeita/agents_farm/issues/12), [Backend architecture: persistence, polling and realtime channel, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/12#issuecomment-7827954694), [Backend architecture: persistence, polling and realtime channel, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/12#issuecomment-7828369933), [Backend architecture: persistence, polling and realtime channel, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/12#issuecomment-7828772825), [Transcript retention](https://github.com/kurokeita/agents_farm/issues/22), [Frontend stack](https://github.com/kurokeita/agents_farm/issues/14), [Concurrency and cleanup of runs and worktrees](https://github.com/kurokeita/agents_farm/issues/20), [Concurrency and cleanup of runs and worktrees, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/20#issuecomment-7828626834), [Browser test stages: sign-in and clip attachment](https://github.com/kurokeita/agents_farm/issues/23), [How the factory itself is tested](https://github.com/kurokeita/agents_farm/issues/24), [Plot lifecycle and farm growth](https://github.com/kurokeita/agents_farm/issues/25), [Keeping the app alive past the agent that started it](https://github.com/kurokeita/agents_farm/issues/26), [Removing a project](https://github.com/kurokeita/agents_farm/issues/29), [Agent runner design](https://github.com/kurokeita/agents_farm/issues/8), [Stage failure, resume and restart recovery](https://github.com/kurokeita/agents_farm/issues/10), [Build from scratch, adopt or fork](https://github.com/kurokeita/agents_farm/issues/5)

## Frontend stack

The frontend is a TypeScript and React application, built with Vite and embedded in the Rust binary. One event stream feeds a Zustand store. There is no Rust (WASM) frontend.

### Language and libraries

| Piece | Choice | Job |
| --- | --- | --- |
| Language | TypeScript | All frontend code. |
| Framework | React | The user interface. |
| Controls | Base UI (`@base-ui/react`) | The behavior of every control: focus, menus, selects, dialogs. |
| Styling | Hand-written pixel CSS | The look of every control. |
| Build tool and dev server | Vite | Builds the bundle and serves the frontend in development. |
| Package manager | pnpm | Installs and runs the frontend toolchain. |
| Client state | Zustand | Holds the state the event stream delivers. |
| Drag and drop | none | The farm has no drag and drop, so the frontend has no drag and drop library. |
| Event stream client | Native `EventSource` | Receives the server-sent event stream. |
| Markdown | `marked` | Turns Markdown into HTML. It does not sanitize. |
| Sanitizer | DOMPurify | Sanitizes all tracker HTML before it is shown. |
| Transcript list | `@tanstack/react-virtual` | Renders a long transcript as a virtual list. |
| Embedding | `rust-embed` | Puts the built bundle into the Rust binary. |

- The versions checked against registries and docs on 2026-12-17 are: Vite 8.4.4, `marked` 18.4.2, DOMPurify 3.5.1, `@tanstack/react-virtual` 3.15.3 and `rust-embed` 8.14.0.
- The frontend uses no data-fetching library.

### Controls and styling

- Base UI is the one component layer. Every control is a Base UI component, simple ones included (Button, Input, Checkbox).
- Every control is pixel-styled with the hand-written CSS. No control keeps its native look, so there is no native select list.
- The reason for the select rule: Firefox restyles a native select list (`appearance: base-select`) only behind flags, per MDN compatibility data read on 2026-12-18.
- Base UI is a headless library behind the project's own CSS, so it is cheap to swap.
- See Farm view for the farm scene.

### Build and embedding

- Vite builds the bundle in an explicit step before the Rust release build.
- `rust-embed` embeds the bundle in the binary.
- The Rust build fails with a clear message when the bundle is missing.
- Node is needed to build from source. It is never needed to run the released binary.
- Nothing built is committed.
- In a debug build, `rust-embed` reads the files from disk instead of embedding them.
- The build never inlines an asset as a `data:` address: Vite's `assetsInlineLimit` is 0.
- The login page and the 403 page are built files with no inline script and no inline style. See Security of the page.
- The build draws the icon files of the installed app and the favicon from the farmhand art, and the binary embeds them. The service worker is one built file. See Installed app.
- The backend serves the embedded files. See Backend.

### Development setup

- In development the browser talks only to the Vite dev server.
- The Vite dev server serves the frontend and reloads it when the code changes.
- The Vite dev server proxies API calls and event stream calls to the backend, so there is no cross-origin setup.
- **Unverified:** that the Vite proxy does not buffer events. A reported fix is a backend `X-Accel-Buffering: no` header.
- One environment variable sets the Vite port.
- The backend port environment variable is the proxy target. See Backend.
- Because both ports come from environment variables, parallel worktrees never collide. The factory building itself requires this: agents run development instances of both halves in their worktrees.
- See Backend for the backend's own reload in development.

### Event stream client

- The frontend opens one server-sent event stream with the native `EventSource`.
- See Backend for what the stream carries, the snapshot on every connect and the heartbeat.
- A reconnect gets a fresh snapshot.
- The frontend runs a watchdog: it opens a fresh stream on a stream error, or after 30 seconds without any event or heartbeat.
- The watchdog runs in development and in release alike.
- The reason for the watchdog: `EventSource` does not reconnect by itself through the Vite proxy after a backend restart.
- While the stream is down the farm stays visible, is marked as out of date, and every action is disabled. After 60 seconds without the stream the page shows a full-screen notice with the reason and a Retry button. The page also retries by itself when the device is online again and when the app returns to the foreground. This holds on a phone and at the desk alike. See Installed app.
- A snapshot whose build version differs from the page's own reloads the page, or shows the bar "New version, reload" while a text is unsent. See Installed app.
- A 401 from any API call or from the stream shows the login page in place of the farm. The installed app shows it full screen. See Remote access.
- **Unverified:** that the watchdog recovers the stream through the Vite proxy in both failure modes: a stream left open forever, and a stream closed for good by the proxy's 502 response. Nothing was run in a browser.

### State and commands

- Client state lives in a Zustand store that the event stream feeds.
- Every command is a plain `fetch` POST call. See Backend.
- The second click of a double click never sends a command. The first one can move another button under the pointer: the next inbox entry moves up, and Pause takes the place of Resume. Nor does it close the dialog, panel or menu that the first one opened. A key press always counts.

### Transcript rendering

- The transcript is a `@tanstack/react-virtual` list anchored to its end.
- Incoming tokens are batched and applied once per animation frame.
- The prompt, thinking, tool calls and tool results are folded to one line each. A click or the keyboard opens one, and it stays where it is on screen. The agent's messages always show in full. Each entry starts with a badge that names its type, in a color per type.
- The list stays pinned to its end while its last item grows. The browser suite checks this in Chromium and Firefox.

### Work item content

- Tracker content arrives as Markdown or as HTML, and the frontend renders both.
- The backend passes tracker content through untouched and says which of the two it is. The one exception is `&quot;` in Azure DevOps Markdown, which it turns back into a quote.
- There is one rendering path, in the browser: `marked` turns Markdown into HTML, then DOMPurify sanitizes the result. Azure DevOps HTML goes straight to DOMPurify.
- DOMPurify is the first layer. The script policy of the page is the second. See Security of the page.
- Comment bodies in threads go through the same path as the description.
- Content that cannot be parsed, such as thousands of nested quotes, shows "The factory could not read this description." in its place. The rest of the page stays.
- Links open in a new tab with `rel=noopener`. A DOMPurify hook sets both.
- A title, also that of a related work item, is shown as plain text and never as markup.

### Tracker images

- An image in tracker content shows as a placeholder that links to the work item in the tracker: a dashed box with the image's alt text, or "Image", and "open it in the tracker".
- The reason: tracker images need a login that the factory's page does not have. Azure DevOps attachment reads need the `vso.work` scope, and GitHub private repo attachments need a login.
- **Unverified:** that an image request without a cookie fails on either tracker. This is inferred from their docs.
- v1 has no backend image proxy.

### Accessibility

- The accessibility bar is keyboard and focus only.
- Every action is reachable by keyboard.
- Dialogs trap focus while open and restore it when they close.
- Escape closes one layer for each press: a menu, then a dialog, then a panel, then the detail pane.
- The focus ring is visible.
- There is no screen reader testing.
- The plots and the lists take the arrow keys, a shortcut opens each panel, and Search goes to a work item, a project or a panel. See Keyboard and Search.

### Browser targets

- The targets are current stable Firefox and current stable Chromium.
- Phase 2 adds one trial on a phone, and no target: Chrome 159 on an iPhone with iOS 27.3.1, and the installed app there, which reports itself as Safari 27.3.1. See Phone layout and Installed app.
- Safari is not tested, on a Mac or as the browser that installs on iOS. No Android browser is tested.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [Frontend stack](https://github.com/kurokeita/agents_farm/issues/14), [Frontend stack, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/14#issuecomment-7828194401), [MUI after the farm look](https://github.com/kurokeita/agents_farm/issues/21), [Board layout with inbox and transcript panels](https://github.com/kurokeita/agents_farm/issues/15), [Backend architecture: persistence, polling and realtime channel](https://github.com/kurokeita/agents_farm/issues/12)

## Farm view

The farm is the v1 view of a project.

### Screen layout

- Every project has its own farm. The screen shows one farm at a time.
- The rules of this section describe a window of 750 pixels or wider. In a narrower window the top bar is one row with a project sheet, the toolbar is a dock, and every panel is a bottom sheet. See Phone layout.
- A fixed top bar holds one tab per project, a gear that opens Settings on its This project group, a Refresh button that polls the active project now, and a `+` that opens the Add project dialog. The `+` shows at the desk only. See Settings, Projects and Remote access.
- Under 750 pixels the header also holds the Signboard button, after Refresh. At 750 pixels and wider the Signboard is a signboard in the scene instead. See Signboard.
- The Refresh button is dimmed and takes no press while a poll of the project is reading, a timed one included. When the poll that it asked for fails, the top bar shows the error until the next press or the next good poll that the page sees, or until the dev opens another project. See Backend.
- A long project name wraps wherever it shows, so it does not make the page scroll sideways. Under 750 pixels the name sits in the project sheet, which holds down to a window of 360 pixels.
- A project's tab shows the project's name, then the number of busy farmhands of that project in parentheses, as `agents-farm (2)`. With none it shows only the name. A run that waits for a farmhand or is paused does not count, because it holds none. Under 750 pixels each row of the project sheet shows the same count.
- A fixed bottom toolbar holds four buttons: Inbox, Seed bag, Warehouse and Farmhands. Under 750 pixels it is the dock, with each button an icon over its label and its count.
- The Market has no toolbar button. It opens from its stall in the scene, from Search and with its key. See Reviewing pull requests, and Keyboard and Search.
- The Farmhands button opens Settings on the Farmhands tab. See Settings.
- The tooltip of each button names its key. See Keyboard and Search.
- The Inbox button shows the count of open inbox entries. It opens the inbox as a panel over the farm, unless the inbox is pinned. See Inbox.
- A Pin button in the inbox panel header puts the panel beside the farm, and then reads Unpin. The farm moves right by the panel's width and stays usable. A pinned inbox stays open until the dev unpins or closes it, also while another panel or the detail pane is open. The Inbox button closes a pinned inbox and opens it again. Closing it, there or in the panel, keeps the pin. The browser remembers the pin but not that the inbox was closed, so a reload opens a pinned inbox.
- In a window less than 720 pixels wide the inbox behaves as if it were not pinned, so the farm keeps the whole width. The browser keeps the pin, and a wider window shows the inbox beside the farm again, unless the dev had closed it while it was beside the farm. Under 750 pixels the inbox is a bottom sheet and is never pinned, so this rule has nothing left to do there.
- The toolbar shows a small Source link to the product's repository, beside the Inbox button. It covers the source offer of AGPL section 13 from the day the repository goes public. Under 750 pixels the dock does not show it, and the link is the Source row at the foot of the Factory group list of Settings.
- The scene sits between the top bar and the toolbar. It scrolls vertically under them.
- The scene never scrolls by itself to follow a walk.
- A project's tab carries a mark while that project has an auth-failed or poll-failed Notice. Under 750 pixels its row of the project sheet carries the mark. See Inbox.
- A project whose poll fails has its data marked as stale on its farm. See Backend for the stale mark, after startup too.
- The stale mark is a status banner on the farm: "Tracker data is stale: the last poll failed.", or "Waiting for the first poll…" before the first poll returns.
- The open project and the open work item are in the URL.
- See Projects for what the screen shows after a project is removed.

### The scene

- The look is hand-styled pixel art, drawn in code on a canvas. There are no image files and no asset pack. The one exception is the icon files that the build draws from the farmhand art. See Installed app.
- The look follows variant N, Farm scene, of the `prototype/board-layout-plots` branch.
- The scene uses the plain canvas 2D context, with no drawing library. The palette and the crop art are pixel grids and color constants in the frontend code.
- The signs are HTML over the canvas. Their text uses two pixel fonts under the Open Font License, VT323 and Press Start 2P, which the binary embeds.
- The scene holds a fenced field of plots, the rest bed, a barn, a shed and the Market stall, with a pond, paths and a border of trees.
- The Market stall stands beside the shed. It carries a name sign with a count. Clicking the stall opens the Market. See Reviewing pull requests.
- Three fish circle in the pond, under the lily pads. Every nine seconds one of them, in turn, leaps out and leaves ripples. They carry no meaning. With reduced motion they stay still in the water.
- The barn, the shed and the rest bed each carry a name sign. The signs of the barn and the shed, and their toolbar buttons, show how many work items are inside.
- The scene shrinks with the window down to 1080 pixels wide. A narrower window scrolls sideways. Under 750 pixels the scene keeps that readable size and the dev pans it: it is not scaled to the width, and no list of plots takes its place.
- Clicking the barn opens the warehouse. Clicking the shed opens the seed bag.
- At 750 pixels and wider a signboard on a pole stands beside the barn, in the gap before the fence of the plots. It shows the five gauges of the Signboard, and clicking it opens the details. Under 750 pixels the scene has no signboard. See Signboard.
- The field has four plots to a row and grows downward.
- Plots are not grouped by local state.
- Opening a farm or switching to it shows its current state at once, with each working farmhand already at its plot. Nothing is replayed.
- A walk plays only for an event that happens while the dev watches that farm.

### Plots and crops

- A plot holds the crop of one work item in progress or under review, or is empty. In progress means the local state is Triaging, Working, Drafted or Ready-for-merge.
- Only a work item of mine gets a plot for its local state alone. A work item owned by another person never gets one for its local state.
- An unassigned work item in progress gets a plot only while it has an unfinished run, a run start on its way or a factory worktree.
- A Ready-for-merge work item with no plot shows in the Market: another person's, and an unassigned one with no run and no worktree. In Triaging, Working and Drafted such a work item is shown nowhere, so the Epics and Features that nobody is assigned to do not fill the field.
- A plot holds a work item of the Market for the length of a review: from the Review click until the review is posted or discarded, or the dev stops the review run. So a plot can hold another person's work item, and an unassigned one with no run of its own. See Reviewing pull requests.
- One more exception: when a work item with a factory worktree goes to another assignee, its plot stays, read-only, until the dev tears the worktree down. It stays in any local state but Done. See Run lifecycle.
- The sign of such a plot says "read-only" in place of "no agent", as in "Working · read-only". In a state that is not in progress the plot shows no crop, and its sign says "Read-only".
- The crop grows with the stage. There are thirteen growth steps, from a sprout to a crate ready to ship: triage, the ten working stages of v1, Drafted and Ready-for-merge. While a run is unfinished the crop shows the run's stage, also when the work item is Drafted already, as it is during Summary.
- The two stages that only a rework run has get no growth step of their own: its first Fix shows the step of Fix, and its Push that of Draft PR.
- Prove has no growth step either. While Prove runs, the crop shows the step of Simplify in a working run, and the step of the first Fix in a rework run.
- Setup has no growth step. During setup the crop shows the step of the local state, which is that of Verify for a Working item.
- A Working item with no run shows the step of Verify, the first working stage, since the tracker proves only that work began.
- A sign under each plot with a crop shows the title, the local state and the flag of its work item. The "no agent" flag follows the state as text: "Working · no agent". The sign of an empty plot says "Bare soil".
- The sign of a Drafted or Ready-for-merge work item with unresolved review threads says how many: "Drafted · 2 unresolved". While a run is unfinished the sign says what the run does instead, and the detail pane still shows the count.
- Before the first poll returns, a stored plot shows no crop, and its sign shows the work item number and "Waiting for the tracker".
- A bubble with a `!` above a plot means the run waits on the dev: it is paused, or its agent has an open Question.
- The sign of a paused run says "paused" after the local state, as in "Triaging · paused", since no farmhand stands on its plot to show it.
- A run that has already started and waits for a farmhand says "waiting for a farmhand" after the local state. A rework run that waits shows the same.
- The sign of a seed whose teardown is not over says "Teardown waits for a farmhand" or "Being torn down". Its plot shows no crop.
- Clicking a plot's soil or its sign opens the detail pane for that work item.

### Plot lifecycle

- A farm starts with one empty plot and always keeps at least one. No other plot is created ahead of time.
- A plot keeps its place. Other plots never move when a plot is added, emptied or destroyed.
- A planted seed goes on the first empty plot. With no empty plot, a new plot is created after the last plot and the seed goes there.
- A work item of mine that is already in progress without a Plant in this factory gets a plot by the same placement rule, with no farmhand walk. Examples are a pull request opened by hand and the first poll of a new project.
- On the first poll of a project, plots are placed in order of work item id.
- A plot follows the local state, not the merge. It empties when its work item leaves the four in-progress states for any reason: merged, closed, hidden or sent back to the seed bag. It also empties when another project comes to hold the work item and this one does not. See Holding.
- One exception: a work item whose teardown waits or runs is no seed. When its local state would put it in the seed bag, it keeps its plot, or gets one by the usual placement rule. When the teardown ends, it goes back to the seed bag.
- A paused run keeps its plot.
- A work item of the Market gets a plot at the Review click, by the placement rule of a planted seed. It keeps the plot while its review run works and while its review draft waits. The plot empties when the review is posted or discarded, or when the dev stops the review run. A work item that has a plot already is reviewed on that plot, and keeps it afterward. See Reviewing pull requests.
- When the last plot empties, it is destroyed. Each empty plot before it is destroyed too, until the last plot holds a crop or one plot is left.
- An empty plot between two crops stays for reuse.
- Destroying a plot is cosmetic. A free farmhand does it and counts for nothing against the farmhand limit. With no free farmhand, the plot stays until one is free. A plot never vanishes at once, except with reduced motion.
- A plot is destroyed only after its leaving farmhand has stepped into the lane. It shrinks away in 1.2 seconds, from the bottom up, and its sign goes when that starts.
- See Backend for how the plot list is stored.
- A plot's place is not local state.

### Farmhands

- A farmhand is an agent as the farm shows it. One farmhand per running agent works around and inside its plot.
- The farmhand limit is one number for the whole factory, not one per farm.
- See Run lifecycle for which agents take a farmhand, what counts against the limit and the waiting line.
- A farmhand whose agent has an open Question stays on its plot and stands still.
- A farmhand stays on its plot through a stage change, when the run hands straight on to the next stage's agent. There is no walk at every stage.
- A farmhand leaves its plot when its agent ends with no next agent to take its place: the run pauses, finishes or is stopped, or a parallel group such as the reviewers ends and fewer agents follow it.
- When a stage needs more agents than the stage before it, the extra farmhands walk in from the rest bed.
- The scene never shows more farmhands with a hat than the limit.
- An outside session stands on its work item's plot as a farmhand without a hat. That farmhand is no agent, does not count against the limit and does not come from the rest bed. So the scene can show more farmhands than the limit. See Outside sessions.

### Farmhand looks

- Farmhands are a mix of four looks: turnip, duckling, bee and mole. None is human.
- Each farmhand keeps one look for good. The look is picked at random from the four, not dealt in turn.
- The same farmhand looks the same in the rest bed, on a plot, on every farm and after a restart.
- The duckling is round and yellow, with an orange beak and feet, pink cheeks and small wings.
- Every look is drawn on the same body of 16 by 12 pixels, with the head in the same place, so every hat and extra fits every look.
- Each hat is drawn on a grid of 16 by 8 pixels. Its bottom two rows overlap the top two rows of the body, so the hat sits on the head. A farmhand is 16 by 18 pixels in all.
- An agent draws the art as pixel grids in code, like the rest of the scene.
- Nothing ported from another project ships: no body, hat, extra or color. The farmhand needs no third-party notice.
- The art is code and carries the repository's license. See Overview.

Each farmhand has four poses. The look column describes the duckling:

| Pose | Frames | Look of the duckling |
| - | - | - |
| Resting | 1 | Eyes closed, no feet, with drifting Zs |
| Walking | 2 | One foot lifted in each frame |
| Working | 2 | Wings down and up, with a blink |
| Waiting on the dev | 1 | Standing still with one wing raised high |

- A farmhand faces the viewer in every pose, whichever way it walks.

Each farmhand differs by hat, hat color and extra. Each farmhand takes the three from its own seed value.

- The seed value is the farmhand's number, from 0 up to the limit. The look and its colors follow from that number alone, so no look is stored.
- The factory gives each agent a free number when it starts, and stores the number with the agent. The agents of a run hand their number on through a stage change.
- The factory gives out the number that got free last, so a farmhand still walking back is used first.
- The snapshot carries the limit and one entry per busy farmhand: its number, project, work item, whether its agent waits on the dev, and whether it fetches the seed of a Plant. A paused run has no entry. The highest limit is beside it as `maxFarmhands`.

- A hat alone must tell two farmhands apart. Every hat reads as distinct from every other hat at scene size.
- The lists below are final. The dev settled them on a sheet that draws every hat and extra at scene size.

- **Hat colors:** a palette of eight colors. Some hats keep a fixed color, such as the straw hat and the pumpkin. The rest take the farmhand's color.
- **Extras, 4:** nothing, neckerchief, satchel, daisy pin.
- A farmhand of a run always wears a hat, so a farmhand without a hat is always an outside session. See Outside sessions.
- **Hats, 61:**
  - Everyday: straw hat, kerchief, knit cap, bucket hat, ball cap, cowboy hat, sun hat, beret, hard hat, top hat, bowler, rain hat, feather hat, sailor hat, fez, sombrero, cone hat, tricorn, ushanka, nightcap, graduation cap.
  - Farm and garden: daisy, sprout, eggshell, leaf, mushroom, acorn cap, pumpkin, apple, strawberry, carrot, corn cob, sunflower, tulip, clover, cherries, nest, lily pad, wheat wreath, flower crown, flower pot.
  - Playful: party hat, crown, tiara, halo, propeller cap, umbrella hat, cloud, fried egg, cupcake, cheese, teacup, cooking pot, horned helmet.
  - Bands and ears: headband, bow, feather band, earmuffs, bunny ears, antlers, boppers.

### Rest bed

- Every farm's rest bed shows only the farmhands that are free right now. A farmhand busy on another farm is absent.
- The rest bed grows with the farmhand limit so every farmhand fits. It wraps into more rows as the limit grows.
- Its sign shows how many of the limit are resting: "Rest bed · 9 of 12".
- A farmhand without a hat never rests there, and the sign does not count it. See Outside sessions.

### Lanes and walks

- A lane is a gap between plots in the four-per-row grid. Farmhands walk only in the lanes and never cross a plot.
- A walk to a plot goes along a row lane, then a column lane, to the edge of the plot. The way back is the same route reversed.
- When a run starts, a farmhand walks from the rest bed to the plot. On a Resume or a Retry stage one does the same, without a stop at the seed bag.
- A Plant walk has two legs: from the rest bed to the seed bag, where the farmhand takes the seed, then by the lanes to the plot. The farmhand plants the seed there, and creates the new plot first when the farm has no empty one.
- The farmhand stops for 0.7 seconds at the seed bag, takes 1 second to build a new plot, top to bottom, and 0.8 seconds to plant. It holds the seed on the way to the plot and while it plants.
- Until the seed is planted, its plot shows bare soil without a sign, and a new plot does not show before the farmhand starts to build it.
- The farmhand that fetches the seed is the run's first agent. The walk is only how the start looks.
- A Review walk has the same two legs, with the Market stall in place of the seed bag: from the rest bed to the stall, where the farmhand takes the crop, then by the lanes to a free plot. The farmhand plants the crop there, and creates the new plot first when the farm has no empty one, as for a Plant. A work item that has a plot already gets its farmhand straight from the rest bed, with no stop at the stall.
- When a review is posted or discarded, the crop of a Market work item goes back to the stall, and its plot is free. See Reviewing pull requests.
- A leaving farmhand walks back to the rest bed when the dev watches that farm. Otherwise it simply shows in the rest bed.
- A walk never delays an agent. A farmhand is free from the moment its agent ends, even while it is still walking. That includes a run that pauses. The farmhand of a run with an open Question is not free, because its agent has not ended. See Run lifecycle.
- Farmhands may overlap each other in a lane.
- A walking farmhand is drawn in front of the plot signs, since it is nearer to the viewer.
- Every farmhand walks at the same speed, but no walk leg lasts longer than three seconds. On a longer leg the farmhand speeds up.
- Each farmhand keeps its look from the rest bed to a plot and back.
- Switching farms drops a walk in flight. Coming back shows the current state, with no replay.
- A farmhand walking toward a plot that vanishes turns back to the rest bed from where it is.
- A farmhand still walking back is used first. When a new run or a new agent needs a farmhand and the free ones are mid-walk, one turns around in its lane and heads for the new plot, through the seed bag for a Plant.
- The farmhands share a canvas with the fish and lily pads of the pond. It lies over the plot signs and is redrawn on every frame. The scene under it is redrawn only when a snapshot arrives or a plot is built, planted or destroyed.
- A farmhand whose plot goes before its agent ends walks off the farm by way of the rest bed. It does not show at rest until its agent ends.
- With reduced motion set in the browser, farmhands show in place and nothing moves.

### Seed bag

- The seed bag is a panel that pops up over the farm. It opens from the Seed bag toolbar button and from the shed. Under 750 pixels it is a bottom sheet, with its groups as the pages of one carousel. See Phone layout.
- It has four groups: New, Needs-info, Ready-for-human and Ready-for-agent. Each work item in it is a seed.
- A work item that stands on a plot never shows in the seed bag, whatever its local state is. Neither does one that another project holds.
- Each seed has a Plant button. See Commands and consent for what Plant does in each group.
- At the farmhand limit the run settings dialog says the run will wait.
- The error of a failed Plant or move stays in view while the panel scrolls. The reason for a refused Plant sticks to the top of the seed bag, at every width.
- A seed planted at the farmhand limit stays in the seed bag, marked as waiting for a farmhand. An Un-plant button takes the place of its other buttons there, and the detail pane has one too. It gets no plot until a farmhand fetches it.

### Warehouse

- The warehouse is the list of the project's Done work items, without those that another project holds. It opens from the Warehouse toolbar button and from the barn.
- Each row shows the work item number, linked to the tracker, and its title. Rows are sorted by number, highest first.

### Filters

- The seed bag and the warehouse each have two filters: by tag and by work item id.
- The tag filter is multi-select, with a switch between "or" and "and" matching. The default is "or".
- The tag filter offers the tags that a work item in that panel carries, without the triage tags.
- A chosen tag that no work item carries any more stays chosen and shown until the dev clears it, so an empty list explains itself.
- The id filter matches any part of the work item id. It takes digits only.
- Both filters apply together: a row shows only when it passes each of them.
- A panel with a filter set says how many of its work items show, and has a button that clears both filters.
- The page filters by itself, since the snapshot has every work item with its tags.
- Filters are saved per project and per panel, in the factory's SQLite file. They do not reset when the panel closes, and they survive a reload and a restart.
- Each change is saved with one request, and typing in the id filter saves after a short pause. A filter that could not be saved stays on in the page, with the error in the panel.
- Work items owned by others show in the seed bag, the warehouse and the Market. In the seed bag and the warehouse their row takes no command, says that it is read-only and names whom it is assigned to. A plot holds one only for the length of a review, or by the exception of a kept worktree. See Plots and crops.
- The Hide others' items setting in the Farmhands tab of Settings takes them out of the three panels, in every project. In the Market it hides the rows of others' work items, and never those of unassigned ones.
- The counts on the toolbar, the shed, the barn and the title of a panel leave out what Hide others' items hides. They ignore the filters, so a filter never makes work look gone. The counts of the seed bag's four groups follow the filters.

### Run settings dialog

- The dialog shows the run's reviewer count, browser checks on or off, and the model and effort for the judging group and for the doing group, as two rows. It also lists the project's instruction files. See Pipeline.
- For a project with working directories it also has the group "Working directories": a Start in choice, and a tick for each other directory to add. The directory chosen in Start in has no tick.
- For a triage run the dialog shows only what triage uses: the judging group's model and effort, the working directories and the instruction files.
- For a New or Ready-for-human seed the choice between triage and work sits at the top of the same dialog. Start work there reveals the other settings.
- At the farmhand limit, the dialog says that the run waits for a free farmhand.
- The Fix dialog ends with the same settings. See Rework for how it fills them.
- **The review dialog** is the run settings dialog of a review run. The Review click opens it. It shows, in this order: Reviewers, from 1 to 5; Prove, a tick that is off by default; Browser checks; the model and effort of the judging group; the working directories; the instruction files, to tick as in Plant; the consent line; then Cancel and Start review.
- The review dialog has no row for the doing group, since every agent of a review run is in the judging group.
- Its Browser checks tick is disabled while Prove is off, and in a project with no browser skill.
- Its consent line reads "This adds you as a reviewer on the pull request. The author may be notified, and that cannot be taken back." On a pull request that the dev wrote the line is absent. See Reviewing pull requests.

### Detail pane

- The detail pane opens as an overlay on the right. It does not move the farm. Under 750 pixels it is a taller bottom sheet with the same tabs. See Phone layout.
- Clicking the background closes it. Under 750 pixels a swipe down on its handle closes it too.
- It opens from a plot's soil or sign, and from the title of a card in the seed bag, the warehouse or the Market. That panel hides while the detail pane is open and returns when it closes. The card's number links to the tracker.
- The open work item is in the URL: `/projects/{id}/work-items/{number}`.
- The header holds the title, the state, how many review threads are unresolved, Refresh and Close. Under 750 pixels Close comes first among its buttons.
- It has four tabs: Overview, Transcript, Inbox and Threads. It opens on Overview, or on Inbox after a click on a desktop notification or a tap on a push notification.
- A work item with a review draft or a posted review has a fifth tab, Review. See Reviewing pull requests.
- A work item with an outside session has one more tab for each session, after these. The tab is there while the session's process lives. See Outside sessions.
- Each run has a run bar with one chip per stage, in the Transcript tab. The Overview tab shows no run. A `setup` chip stands before Verify's on a run that reached setup. A run without reviewers has no chip for Review, and none for Judge and Fix unless Prove found something. One without browser checks has none for the two browser checks. A rework run has the chips of its own stages: Fix as `rework`, Prove, Review, Judge, `fix`, Final browser check, `push` and Summary. A review run has the chips of Review and Judge, and before them those of `setup` and Prove when Prove is ticked.
- For a stage with several agents, the Transcript tab shows one agent at a time. The dev picks it from a list between the run bar and the transcript: "Reviewer 1", "Reviewer 2" and so on. The Review stage of a review run lists its thread checker there too.
- The Transcript tab lists every run of the work item, of any stage, newest first. Each run's bar is a header that opens and closes its transcript. The latest run starts open and the others closed. One transcript is open at a time, so opening a run closes the open one.
- It does not show a run's settings.
- It has a Move to menu. See Commands and consent.

The pane shows:

- **Work item content,** rendered from the tracker's Markdown or HTML. See Frontend stack.
- **Related:** a section of the Overview tab, above the description, with the work items that the tracker relates to this one.
  - It is grouped by kind. On GitHub: Parent, Sub-issues, Blocked by, Blocking and Duplicate of. On Azure DevOps: Parent, Child, Related, Predecessor, Successor, Duplicate, Duplicate Of, then any other link type under the tracker's own name.
  - A kind with no entry is not shown. A work item with no relation has no section. Pull requests are not in the list.
  - An entry shows the number, the title, the kind of work item where the tracker has one, and the state as the tracker names it. The title of a closed one is struck through.
  - It reads from the tracker each time the Overview tab opens and after a Refresh, never with a poll. The tab says when it is reading. A failed read shows the tracker's error in the section, and the description stays.
  - A click on a work item that this project shows opens it in the detail pane, and the browser's Back leads back. Any other opens on the tracker in a new tab.
  - It lists the first 100 of a kind and says how many more the tracker has.
- **Refresh:** a button that rereads this one work item from the tracker. See Backend.
- **Threads tab:** the work item's comments as one flat list, since neither tracker threads them, and the comment threads of every linked pull request that the project counts, open or closed. The tab is read-only. Comment bodies render the same way as the work item content.
  - It reads from the tracker each time it opens and after a Refresh, never with a poll. An answer that a Refresh or another work item has overtaken is dropped.
  - It says when it is reading and when there is nothing to show. A part that could not be read says why, and the other parts stay.
  - A thread names its file and line, links to the tracker, and says when it is resolved.
  - It shows every comment. The one limit is the 100th comment of a GitHub review thread, where the tab says how many more the tracker has.
- **Inbox tab:** the inbox entries of this work item. See Inbox.
- **Transcript tab:** the transcript of each agent of the run. A Resume or a Retry stage adds to the transcript of its stage: a line says that the stage resumed or was retried, and what the agents before it did stays above. See Backend for a transcript opened late and a deleted transcript.
- **Time since the agent's last event.**
- **Feedback box:** a text field with two actions, send and interrupt now, in the Transcript tab below the latest run. Enter sends. The page keeps an unsent text for its run until a reload. A paused or waiting run offers only send, and a finished or stopped run says that it takes no feedback. Above the field stands the feedback that no agent has read, and what becomes of it. See Agent runner.
- When a stage has several agents, the Transcript tab shows one at a time, picked from a list of the stage's agents. The feedback box sends to that agent only.
- A plot with the "no agent" flag offers Start work. See Commands and consent. While an outside session is tied to the work item, the plot has no such flag and Start work is refused.
- **An outside session's tab:** the transcript of that session, read-only, with no feedback box and no run action. A line that the host cannot read is skipped, and the tab says once that parts may be missing. See Outside sessions.
- **Take over:** a button on an outside session's tab, behind a confirm whose text goes by the kind of the session. It shows only when the session sits in a git worktree other than the project's clone and the work item has no unfinished run. See Outside sessions.
- The transcript of a Take over run starts with the conversation of the outside session. One line, "Taken over from an outside session", stands where the run begins.
- **Run actions:** Pause, Stop, Resume or Retry stage with an optional note, and Continue. They are in the run bar of each run they apply to. Only the latest run takes a note. See Run lifecycle.
- **Fix:** a button in the header that opens the Fix dialog. It shows on a Drafted or Ready-for-merge work item whose pull request a factory run opened, unless a run is unfinished or the work item is another person's. A waiting rework run offers Stop there, and no Un-plant, since its work item stays on its plot. See Rework.
- **Review:** one button for each open pull request of a Ready-for-merge work item that the project counts, with the review mark of that pull request, and its asked mark when it asks the dev as a person. The button opens the review dialog. It shows on a work item of mine, an unassigned one and another person's. See Reviewing pull requests for when it is refused.
- **Review tab:** the review draft of a pull request: the summary, the findings by file, and the replies under "Your threads", with Post review and Discard. After Post review it shows the posted review, with nothing to edit. See Reviewing pull requests.
- A work item of another person that stands on a plot for a review has the run actions of its review run, the feedback box, Post review, Discard and Delete transcripts. It has no Move to menu, no Fix, no Start work and no Tear down.
- **Tear down:** an action in the header, on any work item that has a factory worktree. While a teardown is on its way or waits for a farmhand, the button is disabled and says which. While an unasked teardown waits for the first good poll of another project, the header says `Teardown waits for the first good poll of <project>`, at every width, and the button stays enabled. See Run lifecycle.
- **Run setup again:** an action that reruns the worktree's setup, in the bar of the run it applies to. See Run lifecycle.
- A link to the running app on the run's port, so the dev can open it. It is in the header, for a worktree with a setup entry.
- **Clip:** the Transcript tab plays the clip of a run from its run files, above the transcript of its Final browser check, with the browser's own controls. It never starts by itself.
- **Delete transcripts:** one action that deletes the transcripts of every finished run of the work item, at the top of the Transcript tab, above the runs. It shows only when there is a run, and is disabled while one is unfinished. See Backend.

### Settings and adding a project

- The factory-wide values and the settings of the project on screen are in one pane, Settings. The Farmhands button and the gear open it. See Settings.
- A project is added in the Add project dialog, which the `+` opens. See Projects.
- The keys, the shortcuts and Search are in Keyboard and Search.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [Hats that tell farmhands apart](https://github.com/kurokeita/agents_farm/issues/34), [Board layout with inbox and transcript panels](https://github.com/kurokeita/agents_farm/issues/15), [Board layout with inbox and transcript panels, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/15#issuecomment-7827528378), [Board layout with inbox and transcript panels, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/15#issuecomment-7827955072), [Board layout with inbox and transcript panels, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/15#issuecomment-7828651035), [Plot lifecycle and farm growth](https://github.com/kurokeita/agents_farm/issues/25), [The product's own farmhand character](https://github.com/kurokeita/agents_farm/issues/27), [The product's own farmhand character, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/27#issuecomment-7829501621), [The product's own farmhand character, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/27#issuecomment-7829598999), [Farmhands walking back to the rest bed](https://github.com/kurokeita/agents_farm/issues/28), [Farmhands walking back to the rest bed, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/28#issuecomment-7829813317), [Local state model and its derivation](https://github.com/kurokeita/agents_farm/issues/6), [Agent runner design](https://github.com/kurokeita/agents_farm/issues/8), [Stage failure, resume and restart recovery](https://github.com/kurokeita/agents_farm/issues/10), [Project configuration schema](https://github.com/kurokeita/agents_farm/issues/11), [Backend architecture: persistence, polling and realtime channel](https://github.com/kurokeita/agents_farm/issues/12), [Frontend stack](https://github.com/kurokeita/agents_farm/issues/14), [Rework after the draft](https://github.com/kurokeita/agents_farm/issues/16), [Inbox protocol detail](https://github.com/kurokeita/agents_farm/issues/19), [Concurrency and cleanup of runs and worktrees](https://github.com/kurokeita/agents_farm/issues/20), [MUI after the farm look](https://github.com/kurokeita/agents_farm/issues/21), [Transcript retention](https://github.com/kurokeita/agents_farm/issues/22), [Browser test stages: sign-in and clip attachment](https://github.com/kurokeita/agents_farm/issues/23), [Removing a project](https://github.com/kurokeita/agents_farm/issues/29), [Repository license](https://github.com/kurokeita/agents_farm/issues/31)

## Daemon mode

In daemon mode the system runs the factory in the background, as the daemon. It starts the daemon at login and starts it again when it ends by a fault. A factory that the dev starts in a terminal is the foreground factory. Both are the same binary, and every other rule of this spec holds for both.

### The command line

| Command | What it does |
| - | - |
| `agents_farm` | Runs the foreground factory. |
| `agents_farm --version` | Prints the version. |
| `agents_farm daemon on` | Writes the unit, loads it and sets the start at login. |
| `agents_farm daemon off` | Stops the daemon and removes the unit. |
| `agents_farm daemon restart` | Stops the daemon and starts it again. |
| `agents_farm daemon status` | Says whether the daemon runs, with its process id, version, port and data folder, the unit's variables and the state of remote access. |
| `agents_farm daemon logs` | Follows the file `daemon.log`. |

- Any other argument is an error, and no factory starts.
- The `daemon` subcommand is the only way to turn daemon mode on and off. The Homebrew formula has no `service` block. See Backend.
- The unit is a launchd agent on macOS and a systemd user unit on Linux.

### What `daemon on` checks and writes

`daemon on` does these steps in order:

1. **The data folder.** When a foreground factory holds the data folder, the command names the folder, writes nothing and exits with 1.
2. **The tools.** It looks for `claude`, `gh`, `az` and `git` on the `PATH` of the shell that ran it, and for `tailscale` only while the switch of remote access is on. When one is missing, it names it, writes nothing and exits with 1.
3. **The unit.** It writes the unit with that `PATH`. When its shell set `AGENTS_FARM_DATA_DIR`, it writes that variable too. It writes no other variable. See Config file for what it says about the ones it left out.
4. **Lingering, on Linux.** When lingering is off for the user, it prints the `loginctl enable-linger` command. It does not run it.
5. **The start.** It loads the unit and waits until the factory answers on its port. When the factory does not answer, it prints the reason from `daemon.log` and exits with 1.

- **Already on:** `daemon on` writes the unit again with the present `PATH` and data folder, and then restarts the daemon by the same ask as `daemon restart`. That is how the dev gives the daemon a new `PATH` after they install a tool.
- A unit written with the `PATH` of the shell finds every tool. Confirmed on macOS 27.2.1 with `claude` 2.1.358, `gh` 2.108.0 and `tailscale` 1.106.7, for a unit loaded by hand.

**Unverified:** the check for lingering, and that `loginctl enable-linger` keeps the daemon alive after the last logout.

### The unit

- **Its place:** `~/Library/LaunchAgents` on macOS, where the agent runs in the dev's GUI session. `~/.config/systemd/user` on Linux.
- **No shell:** neither launchd nor systemd runs a shell, so the daemon reads no shell profile. The unit carries the `PATH` for that reason. The `PATH` of a bare launchd job is `/usr/bin:/bin:/usr/sbin:/sbin`, where only `git` and `ssh` are found. Confirmed on macOS 27.2.1.
- **The start:** at login. On macOS the daemon lives only while the dev is logged in to the GUI. On Linux the user's service manager ends about 10 seconds after the user's last session, and the daemon with it, unless lingering is on.
- **The time to end:** the unit gives the daemon the grace period plus a margin before the system kills it.
- **The output:** the unit sends stdout and stderr to `daemon.log` in the data folder, on both systems. Linux does not use the journal.
- **The mark:** the unit marks its start, so the factory knows that it runs as the daemon. A refused start rests on it.
- **Start again:** see the next section.

**Unverified:** a start at login on macOS. The unit was loaded by hand in a session that was logged in. No logout, restart, locked screen or locked Keychain was tried.

**Unverified:** the systemd user unit on Linux: its place, its load and its start at login, the end of the user's service manager after the last session, and its output to a file instead of the journal.

**Unverified:** the released binary under the unit that `daemon on` writes. The trials ran the 0.1.0 binary under a unit written by hand, and a script under the unit as specified.

### When the unit starts the daemon again

- The unit starts the daemon again after every end but an exit with 0: a panic, any other exit that is not 0, and a kill by the system, such as for lack of memory.
- It never starts the daemon again after a stop. The SIGTERM handler ends in an exit with 0, and `daemon off` unloads the unit.
- It waits 10 seconds before each start and has no limit on the tries. A daemon that fails at every start is tried again until the dev turns daemon mode off.
- **launchd:** `KeepAlive` with `SuccessfulExit` false, no `Crashed` key and no `ThrottleInterval`. The 10 seconds are launchd's own default. launchd cannot tell one exit code that is not 0 from another. Confirmed on macOS 27.2 with a script in place of the factory: a start 10 seconds after exit 101, exit 1, SIGKILL, SIGABRT and a death by SIGTERM, and none after exit 0.
- **systemd:** `Restart=on-failure`, `RestartSec=10` and `StartLimitIntervalSec=0`. Under `Restart=on-failure` a death by SIGTERM counts as a clean end, unlike on launchd. The handler makes that case an exit with 0 on both.
- A crash raises no Notice of its own. See Inbox.

**Unverified:** the three systemd settings, and that a death by SIGTERM counts as clean under them. Nothing was run on Linux.

**Unverified:** a real Rust panic and a real kill for lack of memory under the unit, and a daemon that fails at every start over more than a few tries.

### Refused start

- A refused start is a start that the factory stops itself, with a worded reason, before it serves. It is not a crash.
- There are three: another factory holds the lock on the data folder, the host cannot use the config file, and the port is taken.
- **In the foreground** the factory prints the reason and exits with 1.
- **Under the unit** the factory writes the reason to `daemon.log` and exits with 0, so nothing starts it again.
- The lock has no exit code of its own. Whichever factory comes second on a data folder ends, daemon or foreground. See Backend.
- `daemon on` and `daemon restart` print the reason and exit with 1.
- `daemon status` shows the reason while the unit is loaded and nothing runs.
- A refused start at login shows only in `daemon status` and in the log.

### The daemon's log

- The log is `daemon.log` in the data folder. It holds stdout and stderr of the daemon, in order.
- The daemon appends to it.
- A start that finds the file over 10 MB first moves it to `daemon.log.1`, in place of the one that was there. So at most two files exist.
- The foreground factory writes to its terminal and not to the log.

### Stop, restart and SIGTERM

- **The signal:** both systems stop the daemon with SIGTERM, and with SIGKILL when the unit's time to end has passed.
- **The handler:** the factory handles SIGTERM, as the daemon and in the foreground. It ends every agent, setup script and teardown script by the kill rule in Agent runner, within the grace period. It stops its `tailscaled`. Then it exits with 0.
- **The next start** treats those runs as any factory restart does: each comes up paused with the restart Notice, and the dev clicks Retry stage or Continue. Nothing starts unasked. See Run lifecycle.
- **The ask:** `daemon off` and `daemon restart` print how many runs work or wait. When there is at least one, they ask y/N before they stop the daemon. `--yes` skips the ask.
- Both wait until the daemon is gone and say so. `daemon restart` then waits until the factory answers on its port, as `daemon on` does.
- **What the system's stop reaches on macOS:** launchd ends the process group of the job whenever the job's process is gone, however it went. The factory starts each agent and script in its own process group, so launchd reaches none of them. Only the handler ends them. Confirmed on macOS 27.2.1.
- **What it reaches on Linux:** systemd signals every process of the unit, the agents and scripts included.
- **After a SIGKILL or a crash** the agents and scripts live on as orphans until the next start, which kills them before it answers the first request. See Run lifecycle.

**Unverified:** the SIGTERM handler on Linux, and that systemd ends every process of the unit, those in their own process group included.

**Unverified:** whether an orphaned agent keeps working once its pipes to the dead daemon are closed.

### Upgrade

- An upgrade of the installed binary does not restart the daemon. The old process keeps running the old binary.
- The daemon sees that the binary on disk is no longer the one that it runs, and raises one Notice. The Notice names the new version and the command `agents_farm daemon restart`. See Inbox.
- The daemon never restarts itself, and no button restarts it.

### Logins and the environment under the unit

- The daemon uses the same logins as the foreground factory. The system gives it `HOME`, which `az`, `gh`, `claude` and `git` need to find them.
- **On macOS** each of these worked from a launchd job, with no prompt and no dialog: `claude` read its login from the Keychain, `gh` read its token from its plain file `hosts.yml`, `az` read its files under `~/.azure`, and `git` and `ssh` reached GitHub over SSH, since launchd gives the job `SSH_AUTH_SOCK`. One agent ran there to its end and made a tool call. Confirmed on macOS 27.2.1 with `claude` 2.1.358, `gh` 2.108.0, `azure-cli` 2.90.0 with `azure-devops` 1.0.11, `git` 2.54.0 and OpenSSH 10.5p1.
- **On Linux** `az` reads plain files under `~/.azure`, and `claude` reads `~/.claude/.credentials.json`. `gh` keeps its token in the Secret Service.

**Unverified:** `gh` reading its token from the Keychain in a launchd job. On the trial Mac it read the plain file.

**Unverified:** every login on Linux under a systemd user unit, and `gh` reading its token from the Secret Service in a background job.

**Unverified:** the factory's own calls under the unit. The trial's agent got its prompt as an argument, not as stream-json on stdin, and ran without `--permission-prompt-tool` and `--settings`.

### The child `tailscaled`

- While remote access is on, the factory runs the tagged `tailscaled` as its own child. There is no second unit. See Remote access for the switch, the states of remote access and the Service.
- Remote access does not need daemon mode. A foreground factory with remote access on starts its `tailscaled` too.
- **Start:** the factory starts it as a plain child in the factory's own process group, unlike an agent: `tailscaled --tun=userspace-networking --statedir=<data folder>/tailscale --socket=<data folder>/tailscale/tailscaled.sock --port=0`. It needs no root.
- **State:** the folder `tailscale` in the data folder. The state outlives a stop, so a later start needs no login. A factory on another data folder has no state.
- **A `tailscaled` that dies or will not start:** the factory starts it again with a growing wait, up to one try a minute.
- **A missing `tailscaled` binary:** the factory starts nothing. See Remote access for what the dev sees.
- **End:** the factory stops its `tailscaled` when remote access goes off and on its own stop.
- **After a crash or a SIGKILL of the factory on macOS:** launchd ends the `tailscaled` with the process group of the job. So it never outlives the daemon, and the daemon that starts next finds the socket free.
- A `tailscaled` that the unit started again was back online with no login 3.6 seconds after the load, with its tag and its serve config. Confirmed on macOS 27.2.1 with `tailscaled` 1.106.7, with a script as its parent.

**Unverified:** the `tailscaled` with the released binary as its parent, and as the child of a foreground factory, where no launchd ends it after a crash.

**Unverified:** the `tailscaled` as the factory's child on Linux.

## Config file

The config file is `config.toml` in the data folder. It holds the host's own settings. It is not Settings, the pane, whose values are in the SQLite file.

### The file and its keys

- At a start that finds no config file, the host creates it with all eight keys at their default values. It writes the defaults, not the values of variables that are set.
- That is the host's only write to the file. It never rewrites a file that is there, and the page neither shows nor changes a value of it. After the first start only the dev edits the file, by hand.
- The keys are flat, with no sections. Each key is its variable's name without the prefix, in lower case.

| Key | Variable | Default |
| - | - | - |
| `port` | `AGENTS_FARM_PORT` | 4510. 0 picks a free port. |
| `poll_interval_ms` | `AGENTS_FARM_POLL_INTERVAL_MS` | 60000 |
| `heartbeat_ms` | `AGENTS_FARM_HEARTBEAT_MS` | 15000 |
| `grace_ms` | `AGENTS_FARM_GRACE_MS` | 10000 |
| `tracker_timeout_ms` | `AGENTS_FARM_TRACKER_TIMEOUT_MS` | 60000 |
| `git_timeout_ms` | `AGENTS_FARM_GIT_TIMEOUT_MS` | 300000 |
| `max_farmhands` | `AGENTS_FARM_MAX_FARMHANDS` | 24 |
| `tracker_writes` | `AGENTS_FARM_TRACKER_WRITES` | `true` |

- `tracker_writes` is a TOML boolean. Its variable keeps the values `on` and `off`.
- Each value has the bounds of its variable.
- A key that the file leaves out takes its default.
- A default that a later version changes does not reach a file that already holds the old value.
- See Backend for what each setting is for.

### What stays in the environment

- The data folder: `AGENTS_FARM_DATA_DIR` is the only way to move it, since the file lives in it.
- The Vite port, the variables of the live suite and the scenario variable of the fakes. No released factory reads these three.

### What wins

- A variable that is set wins over the file. The file wins over the default.
- The variables stay, so the tests of the gate and the dev scripts set them as before.

### What applies with no restart

- Only `tracker_writes`. The host reads it from the file on every use. See Backend.
- The host reads the other seven keys at its start. A changed value needs a restart.
- A set `AGENTS_FARM_TRACKER_WRITES` variable pins the switch until a restart.

### A file that the host cannot use

The host cannot use a file that is not TOML, or that holds an unknown key, a value of the wrong type or a value out of its bounds.

- **At a start** that is a refused start. The message names the file, the key and the reason. See Daemon mode for where it goes and the exit code.
- **While the host runs** it keeps the last good `tracker_writes` value and raises a Notice. See Inbox.
- **A file that disappears while the host runs** means the default: tracker writes are on, with no Notice. The host creates the file again only at its next start. So the dev deletes the file to go back to the defaults.

### The config file and the unit

- `daemon on` writes only the `PATH` and the data folder variable into the unit. See Daemon mode.
- It names every other `AGENTS_FARM_*` variable of its shell that it left out, and says to put the value in the config file.
- A changed value in the config file needs `daemon restart`, never `daemon on` again.

## Remote access

Remote access lets the dev open the farm from another device of their tailnet, such as a phone. The factory still listens on loopback only. Two layers let a remote caller in: the tailnet policy decides who may connect, and the factory's own password decides who is let in. See [ADR 0005](adr/0005-remote-names-behind-a-tailscale-service-and-a-password.md).

### The way in

- A Tailscale Service named `farm` is the only way in from the tailnet. Its name is `farm.<tailnet>.ts.net`, with no port and no machine name in it, on the Service's own address.
- The host of the Service is the tagged `tailscaled` that the factory runs as its child. See Daemon mode. The machine's own Tailscale stays logged in as the dev, untagged, and neither disturbs the other.
- The `tailscaled` ends TLS, gets and renews the certificate of the name, and proxies plain HTTP to the factory's port on `127.0.0.1`. The factory has no TLS code, and it sees every remote request come from `127.0.0.1`.
- Only the full name works over HTTPS. The short name and the IP address fail in the TLS handshake. The name lands in the public Certificate Transparency log.
- The factory reads none of the headers that Tailscale sets, the identity headers included. Nothing may come to depend on them.
- A Service needs Tailscale 1.86 or later on the host, and HTTPS certificates enabled for the tailnet. Services are in public beta on all plans.
- The tagged `tailscaled` counts as one more device on the tailnet, named `farm-host`, with the tag as its owner and no key expiry.
- The dev defines the Service `farm` in the tailnet's admin console, with the endpoint `tcp:443`, and pastes three entries into the tailnet policy. Both stay the dev's own steps:

| Policy entry | What it says |
| - | - |
| `tagOwners` | `tag:farm-host` is owned by `autogroup:admin`. |
| `autoApprovers` | Under `services`, `tag:farm-host` may host `svc:farm`. |
| One grant | The dev's user may reach `svc:farm` on `tcp:443`. The tag gets no grant. |

- Confirmed on macOS with Tailscale 1.106.7 and a stand-in server behind the Service: the name and its certificate opened with no warning on the Mac and in Chrome on iOS, the Mac's own Tailscale opened the name through the grant for the user, and a stream of server-sent events arrived with no buffering, 20 to 60 ms behind.

**Unverified:** that the grant alone keeps out a caller that is not the dev's user. No such device was at hand.

**Unverified:** the factory itself behind the Service: its own page, its event stream and the installed app. Every trial used a stand-in server.

**Unverified:** Android, and Safari on iOS, through the Service.

**Unverified:** that the Service and its certificate need no paid plan. The plan of the trial's tailnet is not recorded.

**Unverified:** the login of the tagged `tailscaled`, the Service and the reads of its state on Linux.

### The switch

- Remote access has one switch, in the Remote access tab of Settings. There is no command for it.
- **On:** the factory starts its `tailscaled`, logs it in with the tag `tag:farm-host` and the hostname `farm-host`, puts the Service `farm` in front of its own port, and fetches the certificate ahead, so no caller waits for it. The first request for a new certificate waits many seconds.
- **The login:** the first On shows a login link once, for one browser login by the dev. A later On needs none, since the state stays in the data folder.
- The tab shows the state of each step, and the policy entries to paste. It says that the tailnet can ask for the dev's Approve of the host in the admin console, also with the `autoApprovers` entry in place.
- **After every login** of its `tailscaled` the factory sets the tag and the hostname, serves the Service and advertises it again by itself. A logout wipes all of them.
- **Off:** the factory drains and clears the Service and stops its `tailscaled`. The state stays. The device stays on the tailnet until the dev removes it in the admin console, and the tab says so.
- **A missing `tailscaled` binary:** the switch stays off, and the tab names the command that installs it.
- The switch only opens the way in. See the next section for when the factory answers under a remote name.

### The desk and remote names

- **The desk** is any request under `localhost` or `127.0.0.1`. **The remote names** are the `ts.net` names that the dev typed in Settings. The factory never asks Tailscale for its name.
- The factory checks the `Host` header of every request, and checks every request anew:

| `Host` header | What the factory does |
| - | - |
| `localhost` or `127.0.0.1` | The request passes with no check of who calls, as in v1. The desk never gives the password. |
| A remote name | The request passes only from a trusted device. This holds for the dev's own machine too, under the Service's name. |
| Any other name | Status 403. |

- **The 403** is a small page in the farm's style, for a page request and an API request alike. It holds only the text that says that the factory does not answer under that name. It has no login form.
- The factory lets a caller in under a remote name only while there is at least one remote name and a password. Without either, it answers at the desk only, as v1, and Settings shows which of the two is missing.
- The remote names are kept in the SQLite file. A change works at once, with no restart.
- Any local process and any user of the machine is the desk.
- A request to `127.0.0.1` and the factory's port carries no header of Tailscale, so only the `Host` header tells a remote request from the desk.

### The password

- The password is what a caller gives once per device to be let in.
- It has at least 12 characters. There is no other rule.
- The factory keeps it as a salted hash in the SQLite file.
- A change works at once, with no restart, and removes every trusted device.
- **The login page:** a page request under a remote name from a device that is not trusted gets a small login page in the farm's style. It has one password field and says nothing about the farm. After a right password the browser goes to the address that was asked for.
- **The API:** every API call and the event stream answer 401 to a device that is not trusted. The page turns a 401 into the login page. See Frontend stack.
- No action asks for the password again, Publish included. A remote device gets the same confirms as the desk.

### Trusted devices

- A trusted device is a browser that gave the right password. It stays let in for 14 days from its last request.
- **The cookie:** a random token, of which the factory stores only the hash. Its name has the `__Host-` prefix, so it is `Secure`, has `Path=/` and no `Domain`, and no other machine under `ts.net` can set it. It is `HttpOnly` and `SameSite=Lax`, so a link from another site opens the farm logged in. The factory sends it again about once a day, which keeps the 14 days counting from the last request.
- The cookie is for comfort. It does not stop a forged request. See Security of the page.
- **The list:** Settings lists the trusted devices, each with a label that the factory derives from the browser, such as "Chrome on iOS", when it was let in and when it was last seen. The caller's own device is marked "this device". A device has no typed name.
- **Remove:** each device has a Remove. The desk and every trusted device may remove any device, not only its own.
- **Log out:** a remote page has a Log out, which removes its own device. The desk has none, since it has no session.
- When a device is removed, its 14 days end or the password changes, its open event streams end at once, and its next request gets the login page.

**Unverified:** that the installed app on iOS keeps its cookie for 14 days.

### A wrong password

- Every remote request reaches the factory from the same loopback address, so the factory keeps one count of wrong tries for all callers.
- After 5 wrong tries in a row the factory refuses every try for 15 minutes. The login page says how long to wait.
- A right password clears the count, and so does the desk.
- The lock leaves the trusted devices let in.
- The login is under the origin check, so a page of another site cannot spend the five tries. See Security of the page.

### A lost phone

- The dev removes the phone from the trusted devices, at the desk or from another trusted device.
- The subscribed devices of push are a list apart, so a lost phone takes two Removes. A push holds only the entry's kind, its id and the work item's ref. See Push notifications.

### What a remote caller may do

A remote caller is a trusted device under a remote name. It may do everything that the desk may, but for what is desk only.

Open to a remote caller:

- Every run action: Plant, Pause, Stop, Retry stage, Continue, Run setup again, feedback and Refresh.
- Every inbox answer, and every tracker write: Publish, and the Post or Skip of a Proposed reply.
- A review: Review, Post review and Discard. See Reviewing pull requests.
- Take over of an outside session.
- Reading transcripts and clips.
- The factory-wide settings: the farmhand limit, the run defaults, the tab title prefix and Hide others' items.
- Every field of a project that names no folder on the machine: the filters, the git identity and how each stage runs.
- Both device lists. A remote caller subscribes its own device to push, and may Remove any trusted device and any subscribed device.

Desk only:

1. The password, the remote names, and the switch with the state of remote access. That is the whole Remote access tab of Settings.
2. Adding a project and removing one.
3. Any field of a project that names a folder on the machine.
4. The folder listing that a path picker reads.

- The API answers 403 to each of these under a remote name. This is a rule of the factory, not of the layout.
- What is desk only is hidden under a remote name, with nothing in its place, at any width: on a remote laptop as on a phone.
- Whoever holds an unlocked trusted device can publish, reply on a tracker, post a review with its verdict and log the other devices out. They cannot change the password, add a remote name, read the machine's folders, or add or remove a project. One Remove, from the desk or from another trusted device, ends it.

### The state of remote access

- While the switch is on, the factory reads the state of its `tailscaled` every 60 seconds, and every 5 seconds while the Remote access tab is open. A read that runs out of time is killed, as a tracker call is.
- One read takes four things: `BackendState`, `Health` and the key `service-host` in `Self.CapMap`, all from `tailscale status --json`, and the prefs from `tailscale debug prefs`.
- The Remote access tab shows one state line while the switch is on. The factory goes down this table, and the first row that fits is the state. `BackendState` comes first, since a device that was removed from the tailnet keeps a stale `service-host`.

| What the read shows | State line | What the tab shows |
| - | - | - |
| The read failed: the CLI errors, runs out of time or answers in a shape that the host cannot read | State unknown | The CLI's error line |
| `BackendState` is `NeedsLogin`: a logout, a device removed from the tailnet, or an expired key | Log in needed | The login link, as in the first setup |
| `BackendState` is `NoState`, or it is `Running` and `Self.Online` is false: the coordination server is lost, or could not be reached at the start | Reconnecting | That it passes by itself |
| `Running`, and the pref `AdvertiseServices` lacks `svc:farm` | none | Nothing. The factory advertises the Service again by itself. |
| `Running`, and `Self.CapMap` has no key `service-host` | Waiting for approval | The step in the admin console, and the policy entries to paste |
| `Running`, `Self.Online` is true and `service-host` lists `svc:farm` | On | The remote names |

- A `tailscaled` that died, and a missing binary, show on the same line with the reason. See Daemon mode and The switch.
- The line "You are logged out" in `Health` is not a logout. Only `NeedsLogin` means that a login is needed.
- **One action:** the login link under "Log in needed". No button restarts the `tailscaled`: the factory restarts a dead one itself, and Off then On does the rest.
- In every state but On, a caller only gets a timeout. The factory cannot tell that caller anything, so it tells the dev with a Notice.
- `agents_farm daemon status` prints the same state.
- Confirmed on macOS with Tailscale 1.106.7, with a caller on the same Mac: every row from Log in needed down, but for an expired key. A lost coordination server came back by itself in about 10 seconds. A logout, a removed device and a revoked approval did not.

**Unverified:** that an expired key shows as `NeedsLogin`. The key of a tagged device does not expire, so the trial could not make one.

**Unverified:** that `tailscale debug prefs` is a stable way to read the advertised Services.

**Unverified:** the states under a real loss of network, with a caller on another device, and for a Service that is deleted in the admin console. The trial faked the loss with a local proxy.

**Unverified:** how long the `tailscaled` takes to notice a removal or a revoked approval. The first revoke showed nothing for about 4 minutes.

### The Notice "Remote access is down"

- The factory has one Notice for remote access, "Remote access is down". It belongs to no project and to no work item. See Inbox.
- **Log in needed** and **Waiting for approval** raise it at the first read that shows the state.
- **Reconnecting** raises it only after 5 minutes without a break.
- **A `tailscaled` that died** and does not come back raises the same Notice.
- **State unknown** raises none.
- The next read that shows On clears it.
- **Silent during setup:** the factory raises no such Notice until the state was On once since the switch was turned on. A factory that restarts with the switch already on counts as after setup.
- With push on, the Notice still reaches a subscribed phone, since a push goes outbound.

**Unverified:** the 5 minutes for Reconnecting. The longest loss in the trial was 160 seconds.

## Security of the page

The rules of this section hold for every response of the factory, at the desk and under a remote name alike.

### Requests from other sites

A page of another site that is open in the dev's browser can reach `localhost`, and a page on another machine of the tailnet can reach a remote name. The factory keeps both out:

- **The `Host` header.** The factory answers only under `localhost`, `127.0.0.1` and the remote names. So a site that points its own name at this machine gets a 403. See Remote access.
- **The origin check.** It covers every `/api` request, any method, the event stream included, and the login. A page load is not checked, so a link from a tracker, a mail or a chat still opens the farm.
  - A `Sec-Fetch-Site` header of `same-origin` or `none` passes on to the other checks. Any other value gets 403. That includes `same-site`, so a page on another machine of the tailnet cannot forge a request.
  - Without `Sec-Fetch-Site`, an `Origin` header passes only when its name and port equal the `Host` header.
  - A request with neither header passes. That is `curl` or a script, which no browser forges. At the desk a local process can do anything already. Under a remote name the request still needs the cookie of a trusted device.
- **No CORS.** The factory never sends an `Access-Control-*` header, so a preflight fails.
- **No framing.** See the script policy below.

Behind the Vite dev server the `Host` header is the backend's own and `Origin` is Vite's, so there only `Sec-Fetch-Site` lets the page through. Chromium and Firefox send it to `localhost`.

**Unverified:** that the installed app on iOS sends `Sec-Fetch-Site` on every call.

### The script policy

The factory sends one `Content-Security-Policy` header that allows only its own origin:

```
default-src 'none';
script-src 'self';
style-src 'self';
img-src 'self';
font-src 'self';
media-src 'self';
connect-src 'self';
manifest-src 'self';
worker-src 'self';
base-uri 'none';
form-action 'self';
frame-ancestors 'none'
```

- The header is one constant on every response of the factory: the page, the assets, the API, the event stream, the login page and the 403 page.
- It allows nothing inline, no `eval`, no `data:` address and no `blob:` address. It has no Trusted Types.
- `frame-ancestors 'none'` keeps every other site from framing the page. It is part of this header, not a second one.
- The factory enforces the policy from the first build. It has no report-only phase and no report endpoint.
- **Development has no policy.** Vite serves the page there, not the factory.
- **The login page and the 403 page** are built files with no inline script and no inline style. The login form posts to the factory itself.
- **The build never inlines an asset** as a `data:` address. See Frontend stack.
- **The favicon** is one of the icon files that the factory serves. The page never draws an icon or an image into a `data:` address.
- **Styles:** React sets an element's styles through its `style` property, which the policy does not block. It blocks a `style` attribute in markup, and the sanitizer already forbids `style` tags and attributes in tracker content.
- **Tracker content:** the sanitizer stays the first layer, and the policy is the second. An image in tracker content stays a placeholder, so `img-src 'self'` holds. See Frontend stack.
- **Links out,** to a tracker or to a run's local port, are navigation, which the policy does not limit.
- **Push:** the browser, not the page, talks to the push service, so `connect-src` does not apply to it.
- The browser suite fails on any `securitypolicyviolation` event. See Testing.

**Unverified:** the policy in a browser. It was never sent to one, and that the styles of React and of the transcript list pass `style-src 'self'` comes from how a policy treats the `style` property.

**Unverified:** the policy in Safari and in the installed app on a phone.

## Phone layout

The phone layout is how the page shows the farm in a narrow window. It changes where things sit and how they open. It changes no rule of the factory.

### Where it applies

- The phone layout applies in a window less than 750 pixels wide. From 750 pixels up the page has the layout of Farm view.
- 750 pixels is a width of phase 2, beside the 360, 720 and 1080 pixels of v1.
- Only the width decides. A narrow window at the desk gets the phone layout, and a wide remote window gets the layout of Farm view. What a remote caller may do is a rule apart. See Remote access.
- The trial of the layout ran on an iPhone in Chrome, over plain HTTP on the local network. The sheets, the swipe down that closes one, the project sheet, the confirm sheets of Tear down and Publish, the Plant dialog and the Threads tab held up under a thumb.

**Unverified:** the layout in Safari on iOS, where the browser's bottom bar meets the dock, and on any Android phone.

**Unverified:** the layout in the installed app, which has no browser bars, and through the Service, with its HTTPS and its slow first request.

### The farm

- The farm stays the home screen. There is no list of plots.
- The scene keeps its readable size. It is not scaled to the width, and the dev pans it.

### Header and the project sheet

- The header is one row: the project, Refresh, the Signboard button and the search button. See Signboard, and Keyboard and Search.
- The header has no project tabs, no gear and no `+`.
- **The project** shows the name of the project on screen. A tap opens the project sheet, a bottom sheet that lists the projects. It is not the system's own select.
- Each row of the project sheet is at least 44 pixels high. It shows the project's name, its count of working farmhands and its mark for an auth-failed or poll-failed Notice. A tap on a row switches to that project.
- A long project name sits in the project sheet, so it never makes the page scroll sideways, down to a window of 360 pixels.

**Unverified:** that the project, Refresh, the Signboard button and the search button fit in one row at 360 pixels.

### The dock

- The toolbar is a dock across the bottom edge. It holds the four buttons of the toolbar: Inbox, Seed bag, Warehouse and Farmhands.
- Each button is an icon over its label and its count.
- The Farmhands button opens Settings. See Settings.
- The dock shows no Source link. The link is the Source row at the foot of the Factory group list of Settings, so the source offer of the License section holds at every width.

**Unverified:** the dock under a thumb. The dev named no fault in the trial and was not asked about it.

### Bottom sheets

- Each panel slides up over the farm as a bottom sheet with a backdrop: the inbox, the seed bag, the warehouse and Settings. So do the project sheet and Search.
- **The inbox** is always a sheet. It is never pinned, and the browser keeps the pin for a wider window.
- **The seed bag** shows its four groups as the pages of one carousel. A swipe sideways goes to the next group.
- **The detail pane** is a taller bottom sheet with the same tabs. Close comes first among the buttons of its header.
- **The Plant dialog**, which is the run settings dialog of a Plant, is a bottom sheet too. Its buttons span the full width and are at least 44 pixels high.
- **Heights are fixed.** No sheet drags between two heights.
- **A sheet closes** in three ways: a swipe down on its handle, a tap on the backdrop, and its Close button. This holds for every panel, the detail pane and the Plant dialog.

### Confirms

- A confirm is a bottom sheet with its buttons across the full width, each at least 44 pixels high.
- A confirm closes only by its buttons. A swipe down and a tap on the backdrop do nothing, so a stray swipe never answers one.
- The phone adds no confirm and drops none. Stop has no confirm, as at the desk.

**Unverified:** that a confirm ignores the swipe. No confirm was swiped in the trial.

### What the phone leaves out

- Under 750 pixels the page offers no Add project and no setting of a project, with no notice in their place. Settings shows its Factory group only. See Settings.
- No other input changes: every action on a work item, every inbox answer and every filter works as at the desk.
- No tooltip names a key. See Keyboard and Search.

### Rules that hold at every width

- The reason for a refused Plant sticks to the top of the seed bag while the list scrolls.
- While an unasked teardown waits for the first good poll of another project, the detail pane says `Teardown waits for the first good poll of <project>`.
- The 720 pixel rule of the pinned inbox stays as v1 has it. A window that narrow has the inbox as a sheet.

**Unverified:** the refused Plant that sticks in view on a phone. The dev named no fault in the trial and was not asked about it.

## Installed app

The installed app is the page installed as a PWA on a phone or a desktop. It is the same page under the same address, with the same rules. Under a remote name it needs a trusted device, as a browser tab does. See Remote access.

### What install needs

- **HTTPS, or the desk.** A browser installs the page, runs its service worker and takes a push subscription only over HTTPS or under `localhost`. A remote name is HTTPS behind the certificate of the Service. A plain `http://` address of the tailnet never qualifies.
- **The manifest** names the app, its icons of 192 and 512 pixels, its start address and its standalone display. The factory serves it.
- **The service worker** is one built file that the factory serves from its own origin. The manifest and the worker fit the script policy. See Security of the page.
- **On iOS** the dev installs from the Share menu of the browser. **On Android** the dev installs from the menu of Chrome.
- A browser that registers no service worker shows the page as a tab does in v1, with no installed app and no push.
- Confirmed on an iPhone with iOS 27.3.1 and Chrome 159, with a stand-in page behind the Service: the page installed, opened standalone and ran its service worker behind the `ts.net` certificate. The installed app reports itself as Safari 27.3.1.

**Unverified:** Android: that Chrome installs a site that only the tailnet reaches as an app and not as a shortcut, and that an Android browser takes the `ts.net` certificate with no warning.

**Unverified:** Safari on iOS as the browser that installs, and with it the `apple-touch-icon` link. Chrome on iOS took the icon from the manifest and never asked for that file. The link stays in the page.

### Name and frame

- The app is named `Agents Farm`, as its full name and as its short name. A tab title prefix that the dev sets does not change it.
- It opens standalone, with no browser bar, and follows the rotation of the phone.
- It starts at the farm of the project that was open last, as the page does.

### Icon and favicon

- The app icon and the favicon both show a duckling farmhand with a hat. The page has a favicon at the desk too.
- The duckling stands in its idle pose, first frame, facing front, with no extra.
- **A pick** is a hat and, for a hat that takes the farmhand's color, one of the eight hat colors. A pick runs over the 61 hats. See Farm view.
- **The app icon** is scaled by whole pixels with no smoothing. It sits on the farm's grass green, with enough margin that a round mask cuts no hat.
- **The favicon** has a transparent ground. It is the farmhand at its own size in a file of 18 pixels, which the browser smooths down to 16.
- **The build draws every pick** as icon files from the page's own artwork and embeds them in the binary. The factory serves the file that a pick names and draws nothing itself. An unknown pick gets the straw hat.
- The dark icon style of iOS puts black in place of the grass green. The factory has no second icon for it.

### The pick

- **The app's pick** is made once, on the first load of the page in a browser. A cookie holds it, and that browser keeps it.
- The address of the manifest and the iOS touch icon always carry the app's pick, and the manifest names its icons with it. So every icon size of one install wears the same hat, and the installed app keeps it on every later launch and on every later fetch of the manifest.
- Installing again from the same browser gives the same hat. Only clearing the site's data, or installing from another browser or another phone, makes a new pick.
- **The favicon's pick** is its own. The page makes a new one on every load.
- Confirmed on an iPhone with iOS 27.3.1 and Chrome 159: the phone asked for the manifest with the pick in its address, the icon on the home screen wore the pick's hat, and the installed app sent the same cookie on its first request, since iOS copies the cookie at the install. The favicon of 18 pixels read well in a tab in Edge 159 and Firefox 163 on a Mac.

**Unverified:** that the hat stays after the system fetches the manifest again. iOS fetched it once in the trial.

**Unverified:** the icon behind a round mask, and under the tinted icon style of iOS.

**Unverified:** the favicon at 16 pixels on a screen that is not dense.

### When the factory cannot be reached

- The service worker caches only the shell of the page: its HTML, scripts, styles and icons. It never caches an answer of `/api`.
- Nothing works offline. The app never shows a farm from an earlier visit.
- **At the start:** when the factory cannot be reached, the page shows a full-screen notice in place of the farm. It names the reason that the page can tell, "No network" or "The factory does not answer", and has a Retry button.
- The page also retries by itself when the device is online again and when the app returns to the foreground.
- The service worker treats an answer that is not OK as no answer, and serves the cached shell. With the factory down and its `tailscaled` up, the Service answers 502 at once. A timeout comes only when the `tailscaled` is down too.
- A 401 is not this notice. It shows the login page. See Frontend stack.
- This holds at the desk and under a remote name, in a tab and in the installed app.
- Confirmed on an iPhone with iOS 27.3.1, in the installed app: both notices showed, with the app open and on a cold start, the shell came from the cache, and Retry brought the page back once the server answered.

**Unverified:** how long a cold start from the cached shell takes with the factory down.

**Unverified:** what an iOS installed app shows when the host cannot be reached and nothing is cached, and how a `ts.net` name fails with Tailscale off.

### When the event stream drops

- While the event stream is down and a farm is on screen, the farm stays visible with a mark that says that it is out of date, and every action is disabled. The mark is apart from the stale mark of a failed poll.
- When the stream returns, its snapshot replaces the farm, and the mark and the block go.
- After 60 seconds without the stream, the page shows the full-screen notice of the section above.
- See Frontend stack for the watchdog that opens a fresh stream.

**Unverified:** the farm that is marked as out of date with its disabled actions, the notice after 60 seconds, and the retry on a return to the foreground. They were decided and not tried.

### A new version of the page

- The first snapshot of every stream carries the build version of the factory. See Backend.
- When it differs from the version that the page was built with, the page reloads by itself at once.
- **Unsent text holds the reload back:** a text in a feedback box, or an edit of a Proposed reply. The page then shows a bar, "New version, reload", and waits for the dev.
- The new service worker takes over on that reload. The dev never has a waiting worker to deal with.

**Unverified:** that a new version of the page reaches the installed app.

## Push notifications

A push notification tells a subscribed device of a new inbox entry, also with the app closed. See [ADR 0006](adr/0006-standard-web-push-with-a-payload-of-kind-and-ref.md).

### How a push is sent

- Push is standard Web Push. It needs no Firebase project, no Apple Developer membership and no native app.
- The factory makes one VAPID key pair at its first start and keeps it. A new key pair would break every subscription.
- For each push the factory sends one POST to the endpoint that the device's browser gave. The body is encrypted for that device as `aes128gcm` and stays under 4 KB. The request carries a `TTL` header and a VAPID token that is good for 24 hours at most.
- **The VAPID contact** is the address of this repository on GitHub. No email address is in the binary or in a setting.
- The factory only makes outbound requests, to the push service that the browser chose, such as `fcm.googleapis.com` for Chrome and `*.push.apple.com` for iOS. No push service calls the factory, so push needs no address that the internet can reach.
- The push service cannot read a push.
- The phone gets a push over its own link to Apple or Google, not over the tailnet. So a push arrives with the tailnet off.
- **An answer of 404 or 410** deletes that subscription. Any other failure is logged, and the other devices still get theirs. The factory does not send that push again.

**Unverified:** push against this factory. Nothing was sent from it. Push to an iPhone with the app closed, and a tap that lands on the work item, were seen only in an earlier factory of the dev with the same design.

**Unverified:** delivery on Android.

**Unverified:** that no push service needs to reach the server that sends. It follows from the protocol.

### What pushes

- Every new inbox entry pushes, of every kind: a Question, a Notice and a Proposed reply. There is no switch per kind.
- An entry that changes in place does not push again, as with a desktop notification.
- A push is not taken back when its entry closes.

### What a push carries

- A push carries three things: the entry's kind, the entry's id and the ref of its work item. The id is a number that says nothing of the work. A push never carries a title, a body or a project name.
- The service worker builds the text from the kind and the ref, for example "Question waiting" and "#123".
- A Notice with no work item carries its kind and its id alone.
- The `tag` of the notification is the entry's id, as for a desktop notification, and a tap opens that entry.
- A push has no badge count and no sound of its own.
- **Every push shows a notification.** The service worker never asks the factory for anything before it shows one, since iOS takes the permission away from an app whose push shows nothing, and the phone can be off the tailnet.

### Subscribed devices

- Any installed app may subscribe, on a phone or at the desk. A browser tab may not.
- **The button:** Settings has an "Enable notifications" button in the installed app. A press asks for the permission of the system and subscribes the device. It is the only way to subscribe, and nothing asks for that permission by itself. The same button turns push off for that device.
- On iOS, push works only in the installed app.
- **A subscription** is a record of its own, one per push endpoint: the endpoint, the two keys that the browser gave, the device's name and the time. Subscribing again from the same browser updates it.
- **The list:** Settings lists every subscribed device, with a name from its browser and system, such as "Safari on iPhone", and the time it subscribed. A device is not renamed.
- **Remove:** each device has a Remove. See Remote access for who may press it.
- The subscribed devices are a list apart from the trusted devices. Removing a trusted device does not end its pushes.

### Push beside desktop notifications

- A push always shows, also with the app on screen and in focus.
- On a subscribed browser the page raises no desktop notification, so each entry shows once. A browser that is not subscribed keeps the rules of Desktop notifications. See Inbox.
- **A tap** does what a click on a desktop notification does: it opens the entry's work item on the Inbox tab of its detail pane, or the inbox for a Notice with no work item.
- When the factory cannot be reached, the installed app shows its full-screen notice first. See Installed app.

**Unverified:** what a tap does on iOS with the tailnet off.

## Keyboard and Search

Phase 2 adds arrow keys, shortcuts and Search to the page. Every button stays a Tab stop, as in v1.

### Arrow keys

- **The plots are one Tab stop.** Left, right, up and down go to the neighbor plot as the farm draws it, and stop at an edge. Home and End go to the first and the last plot.
- Enter or Space on a plot opens the detail pane, as a click does.
- The farm remembers its last focused plot.
- **Each list is one Tab stop too:** the seed bag, the warehouse, the Market and the inbox. Up and down go through the rows, Home and End go to the ends, and Enter opens the row's work item.
- A button inside a row is reached with Tab from the row.
- The tabs of the detail pane move with the arrow keys already, through Base UI.
- A farmhand is no focus stop of its own.

### Shortcuts

A shortcut is one plain key, with no modifier.

| Key | What it does |
| - | - |
| `S` | Opens the seed bag |
| `W` | Opens the warehouse |
| `M` | Opens the Market. See Reviewing pull requests. |
| `I` | Opens the inbox |
| `F` | Opens Settings on the Farmhands tab |
| `U` | Opens the Signboard. See Signboard. |
| `P` | Opens the project switch |
| `R` | Refresh of the project on screen |
| `,` | Opens Settings |
| `/` | Opens Search |
| `?` | Opens the key list |

- The key of an open panel closes it.
- Shortcuts are off while a field, a menu or a dialog has the focus.
- **No shortcut acts on a work item.** Start work, Plant, Pause, Stop, Take over and Send stay buttons, reached with Tab.
- No setting turns the shortcuts off.
- **The key list** is a dialog that names every key. `?` opens it.
- The tooltip of each button names its key.

### Search

- `/` opens Search. Search finds the work items of every project by ref or title, with a plot or without one, the projects, and the panels: the seed bag, the warehouse, the Market, the inbox, the Signboard and Settings.
- With nothing typed, Search lists the panels and the projects.
- **Enter goes there.** On a work item it opens the detail pane, on a project it switches to that project, and on a panel it opens the panel. A work item of another project switches the project first.
- Nothing in Search writes.

### How Search matches and ranks

- The rule is the factory's own. The page uses no library for it.
- **A match:** the typed letters appear in order in the ref or in the title, in any letter case. So `kbnav` and `ab47` can match.
- Search forgives no typo: swapped letters or a wrong letter do not match.
- **The order** has four tiers, the best first:

| Tier | The match |
| - | - |
| 1 | The exact ref |
| 2 | An unbroken match at the start of a word |
| 3 | An unbroken match inside a word |
| 4 | A broken match |

- Inside a tier the project on screen comes first, then the factory's own order.
- Projects and panels count as on screen: inside a tier they rank with the work items of the project on screen, before those of the other projects.
- So `204` puts `#204` above `#2041` and above a title with `2048`, and `set` puts the panel Settings above Reset, Offset and Unsettled.

**Unverified:** the tier for the start of a word, and that projects and panels rank as on screen. Only the rule without them was run, in Node on 3,000 made-up work items and no real title.

**Unverified:** that Search is fast enough on real work items. The timings are from the same run.

### Focus and Escape

- A key that opens a panel puts the focus on the panel's first row.
- Closing a panel gives the focus back to what had it.
- Escape closes one layer for each press: a menu, then a dialog, then a panel, then the detail pane.
- The rules of v1 for a dialog and a menu stay. See Frontend stack.

### On the phone

- Under 750 pixels the header has a search button. It opens Search as a bottom sheet of the full height. See Phone layout.
- No tooltip names a key, and nothing on the screen opens the key list.
- The keys still work with a hardware keyboard.

## Settings

Settings is the one pane for the factory-wide values and for the settings of the project on screen. This section lays out the pane. The rules of each value are in the section that its tab points to.

### One pane, two groups

- A rail on the left lists the tabs in two groups, Factory and This project. The fields of the picked tab show on the right.
- The Farmhands button of the toolbar and the `F` key open Settings on the Farmhands tab. The gear of the top bar opens it on the This project group. See Farm view, and Keyboard and Search.
- The This project group holds the settings of the project on screen. Settings adds no project. See Projects for the Add project dialog.

| Group | Tab | Holds |
| - | - | - |
| Factory | Farmhands | Farmhand limit, Hide others' items, Tab title prefix |
| Factory | Run defaults | Default reviewer count, default browser checks, and the default model and effort of the judging group and of the doing group |
| Factory | Remote access | The switch, the state line, the remote names and the password |
| Factory | Devices | The trusted devices and the subscribed devices |
| Factory | Notifications | The desktop notification switch and the "Enable notifications" button |
| This project | Tracker | Name, Tracker, Tracker URL, Area path, Iteration, Team, and Remove project |
| This project | Repository | Clone path, Branch name template, the git identity, Working directories, Worktree setup and Worktree teardown |
| This project | Agents | Quality gate commands, Instruction files, Browser skill, Environment variables |
| This project | Stages | The stage note and the stage skill of each stage |

**Unverified:** the rail with the keyboard alone. The prototype was used with a pointer.

### Factory tabs

The values of the Factory group are one set for the whole factory and belong to no project.

- **Farmhands:**

| Setting | Detail |
| - | - |
| Farmhand limit | The most agents dispatched at once. From 1 to 24, unless an override sets another highest number. Starts at 12. See Run lifecycle. |
| Hide others' items | On or off. See Farm view. |
| Tab title prefix | The start of the browser tab title. Starts as `Agents Farm`. See Inbox. |

- **Run defaults:**

| Setting | Detail |
| - | - |
| Default reviewer count | Fills the run settings dialog |
| Default browser checks | On or off |
| Default model and effort, judging group | One model and one effort |
| Default model and effort, doing group | One model and one effort |

- See Pipeline for the values and where they start.
- **Remote access:** the switch with the state of each of its steps, the state line, the remote names and the password. The whole tab is desk only: a remote caller sees no such tab. See Remote access.
- **Devices:** two lists, the trusted devices and the subscribed devices. Each device has a Remove. A remote caller also has Log out here. See Remote access and Push notifications.
- **Notifications:** the switch of the desktop notifications, with its hint, and in the installed app the "Enable notifications" button. See Inbox and Push notifications.
- A remote caller may change every value of the Farmhands, Run defaults, Devices and Notifications tabs.

### This project tabs

- **Tracker, Repository and Agents** hold the fields of the table above. See Projects for the rule of each.
- Area path, Iteration and Team show for an Azure DevOps project only, and Team only with the team's current iteration.
- Instruction files, Working directories and Environment variables are lists with add and remove. Working directories has a radio button per row for the default.
- Worktree setup and Worktree teardown each have a script or skill selector. A script has an arguments field, which is typed. Each entry says beside it what the script or skill must do. See The port and the running app.
- The working directories say below them that an agent that starts below the root does not load the root's `.claude/settings.json`, and how to keep it. See Agent runner.
- **Paths:** the dev picks every path (the clone path, each instruction file, each working directory, the setup script and the teardown script) in a picker and cannot type one. The file picker starts at the clone and does not go above it. It shows hidden files and folders, but not `.git`. The picker of a working directory starts and stays in the clone too, and shows folders that are not hidden. The Add project dialog picks its clone path the same way.
- **Remove project** stands on the Tracker tab. While it is disabled, the reason stands below it. See Projects.
- **Stages** lists the stages on the left: every stage of a triage run, a working run and a rework run, each stage name once. See Reviewing pull requests for the stages of a review run. A stage that has a note or a skill carries a dot.
- The picked stage shows its stage note beside the list, and its stage skill for Implement, Simplify, Review and Prove. See Projects.
- **Desk only:** Remove project, every field that names a folder on the machine (the clone path, the instruction files, the working directories, and the setup and teardown scripts), and the folder listing that the pickers read. Under a remote name these are hidden at any width, with nothing in their place, and the API answers 403. A remote caller may change every other field. See Remote access.
- The browser's Back and Forward leave open Settings alone, with the focus and what was typed. A work item that they lead to opens in the detail pane once Settings is closed.

**Unverified:** a long stage note in the Stages tab.

### Saving

- Each tab has its own Save. A Save writes the values of that tab alone.
- Leaving a tab with unsaved changes asks first.
- The rules of a save in Projects hold for each tab: the refusals, and the auth check with its warning.
- The error of a refused Save or removal, and the warning of a Save whose auth check failed, stay in view while the tab scrolls.
- A change applies as its own section says. See Projects for what a run in flight keeps.

### On the phone and for a remote caller

- **Under 750 pixels** Settings is a bottom sheet. See Phone layout.
- Its first screen is the rail as a list: the tabs of the Factory group, each with one line that sums it up. A tap goes into one tab, which has a way back to the list.
- Under 750 pixels Settings shows the Factory group only, with no notice in place of the other.
- **The Source row** stands at the foot of that list. It is the Source link of the toolbar, which the dock does not show. See License.
- **A remote caller** sees no Remote access tab, and none of the desk only fields of the This project group, at any width. A remote caller in a window of 750 pixels or wider sees the rest of the This project group.
- **With no project,** a remote caller and a window under 750 pixels can still open the Factory group. The desk cannot. See Projects.

**Unverified:** Settings on a real phone, and that every desk only field is hidden for a remote caller. Neither was tried by hand.

## Signboard

The Signboard is the view of Claude's usage and the machine's resources. It shows five gauges at a glance and the details on demand. It only shows: it warns by color alone and refuses nothing.

### The gauges

- The Signboard has five gauges: 5 h, 7 d, CPU, RAM and Disk.
- **5 h and 7 d** are Claude's usage: the share used of the 5-hour session and of the 7-day window.
- **CPU, RAM and Disk** are the whole machine's, not the factory's share of it.
- Each gauge is a label, a bar and the share used, as a percent.
- **Usage unknown:** when the host has no usage reading, the 5 h and 7 d gauges show a hatched bar and "?". The three gauges of the machine go on.
- The Signboard is one for the factory. It shows the same on every project's farm.
- A remote caller sees the Signboard as the desk does. It shows no path of the machine. See Remote access.

### The signboard and the header button

- **At 750 pixels and wider** the five gauges stand on a signboard on a pole, on the farm beside the barn, in the gap before the fence of the plots. The signboard is part of the scene and scrolls with it. See Farm view.
- A click on the signboard opens the details.
- **Under 750 pixels** the scene has no signboard. The Signboard button stands in the header, after Refresh. It shows the worst of the five values, in that value's color. See Phone layout.
- A tap on the Signboard button drops the five gauges over the top of the farm, in two columns. A second tap folds them. They start folded.
- A tap on the dropped gauges opens the details.
- The `U` key and Search open the details. See Keyboard and Search.

**Unverified:** the Signboard on a real phone. The prototype was judged in a desktop browser.

### The details

- The details are a dialog at 750 pixels and wider, and a bottom sheet under 750 pixels.
- They hold four parts:

| Part | Holds |
| - | - |
| Claude's usage | The 5-hour session and the 7-day window, each with its share used and its reset time, and the "Read now" button |
| The machine | CPU, RAM, swap and the disk, each with its share used and the amounts behind the share |
| Worktrees | The size of the worktrees, as an amount: one total for the factory and one line per project |
| Farmhands | CPU and RAM of each working farmhand |

- Swap shows in the details only. It is no gauge of the signboard.
- The farmhands and the Worktrees lines are those of every project, not only of the project on screen.
- A farmhand's CPU has the unit of the CPU gauge: a share of all cores.
- With more than one disk, the details list each disk. See The disk and the worktrees.

### Color bands

- The warning is the color alone. Each gauge takes one of four bands by its share used:

| Share used | Color |
| - | - |
| Under 40% | Green |
| From 40% | Amber |
| From 70% | Orange |
| From 90% | Red |

- The bands hold for all five gauges and for swap.
- A high value raises no inbox entry and no push, and it refuses nothing. See Inbox.

### Refresh

- **Claude's usage:** the host reads it every 5 minutes. The "Read now" button in the details reads it at once.
- **The machine:** the host reads it every 5 seconds while the details are open, and every 60 seconds otherwise.
- **The worktrees:** the host measures them at each open of the details. See The disk and the worktrees.
- CPU is the difference of two readings over the time between them, so the first reading shows none.

**Unverified:** how often Claude's usage may be read. The documentation names a last known reading of up to 60 minutes and a refusal to fetch again, with no numbers. 5 minutes is a cautious start.

### Reading Claude's usage

- The host runs `claude -p "/usage" --output-format stream-json --verbose --setting-sources "" --no-session-persistence`.
- It reads the `usage_report` object on the assistant message. Plain `--output-format json` leaves the report out.
- `usage_report.rate_limits.limits` holds one row per window. Each row gives `percent`, from 0 to 100, and `resets_at`, an ISO 8601 time.

| `kind` | Gauge |
| - | - |
| `session` | 5 h |
| `weekly_all` | 7 d |

- `--setting-sources ""` keeps the call from running the dev's SessionStart hooks. `--no-session-persistence` keeps it from leaving a session on disk.
- The read needs no live session, costs no tokens and takes about 7 seconds. This was run on macOS with Claude Code 2.1.358 and a subscription login, also with a bare environment.
- The report is documented as experimental. A missing or changed report means usage unknown, not an error.
- The host reads usage in no other way: not from the status line's `rate_limits`, which exist only inside a live interactive session, not from a file in the Claude folder, and not from the endpoint that the CLI calls.

**Unverified:** the read under the unit of daemon mode on macOS. It was run from a terminal only.

**Unverified:** the read on Linux, and under a systemd user unit. It is a live-suite case. See Linux.

**Unverified:** the report with another login: an API key, a Team or Enterprise seat, and a window that is used up. What the report's `is_active` means.

### Reading the machine

- The host reads the machine itself. It runs no `ps` and no `top` for it, and it adds no crate for it.
- On macOS it calls the system through `libc`. On Linux it reads the text files in `/proc`.
- **CPU** is 0 to 100% of all cores.
- **RAM on macOS** is app memory plus wired plus compressed memory, from `host_statistics64`.
- **RAM on Linux** is `MemTotal - MemAvailable`.
- **Swap** is the share used of the swap that the system has.
- One whole reading, with the farmhands, takes about 3 milliseconds on macOS. That is under 0.1% of one core at one reading every 5 seconds. This was measured on macOS 27.2 on Apple silicon.

**Unverified:** that app memory plus wired plus compressed memory equals "Memory Used" of Activity Monitor.

**Unverified:** every reading from `/proc` on Linux, and its cost: the machine's CPU, RAM and swap, and a farmhand's process tree, CPU time and RAM. Nothing was run on Linux. Each is a gate test. See Linux.

### Reading a farmhand

- A farmhand's reading covers its agent and every process that the agent started.
- **Its processes** are the union of the agent's process group and the walk down by parent process id from the agent. The walk is needed because the Bash tool runs each command in its own process group. See Agent runner.
- A process that was once seen in the tree counts while it lives, by its process id and start time, also after its parent ended.
- **CPU** adds the CPU time of the children that ended and were reaped, so a short command between two readings still counts. The reading is a percent of one core, and the host divides it by the number of logical cores.
- **RAM on macOS** is the physical footprint, `ri_phys_footprint` of `proc_pid_rusage`.
- On Apple silicon `proc_pid_rusage` counts CPU time in Mach time units, which the host converts.
- Only a working farmhand has a reading.

**Unverified:** that `ri_phys_footprint` is the Memory column of Activity Monitor.

**Unverified:** the Mach time units on an Intel Mac.

**Unverified:** that a later CLI version still runs each Bash tool call in its own process group.

### The disk and the worktrees

- **The Disk gauge** shows the whole disk, always: used is `total - free` from `statvfs`. No switch turns it into the worktrees' share.
- The host reads `statvfs` for the data folder and for each project's clone, and drops duplicates by device. With one file system, the usual case, that is one disk.
- **With more than one disk** the gauge shows the fullest one. The details list each disk with its share used, named by what it holds: the data folder, and the projects whose clones are on it.
- On APFS the reading is the whole container. It shows less free space than Finder does, 13.7 GiB less on the trial Mac, since Finder counts space that the system can free.
- **The Worktrees row** counts, for each project, the whole folder `.claude/worktrees` of its clone: the factory worktrees and anything else in it. See Backend.
- Each inode counts once, so hard links do not count twice. A cloned file counts in full. The clone itself does not count.
- **The walk** that measures a project starts at each open of the details, off the threads that serve the page. A walk of 93,000 entries and 10.5 GiB took 1.6 to 2.0 seconds with a warm cache, on macOS 27.2.
- The host keeps the last figures. An open of the details shows them at once, and each is replaced when its walk ends.
- Before the first walk ends, the row shows a dash. A clone that the host cannot read shows "?".

**Unverified:** the Disk gauge with more than one disk, and the Worktrees row. Neither was built or run, and no clone on a second file system was tried.

**Unverified:** that the gap to Finder's free space is the space that the system can free.

**Unverified:** the walk with a cold cache, and over more than 100,000 entries.

**Unverified:** `statvfs` over the data folder and the clones, the drop of duplicates by device and the walk on Linux. Each is a gate test. See Linux.

## Outside sessions

An outside session is a Claude session that the dev started outside the factory and that belongs to one work item. The farm shows it, and offers one action on it: Take over.

### What an outside session is

- An outside session is a Claude session that the dev started outside the factory: in a terminal, in the desktop app or in VS Code.
- It is not a run and not an agent. It has no stages, no claim and no record of the factory's.
- The factory stores nothing about it. The farm shows only what the host sees live.

### How the factory finds one

- The host lists the live sessions with `claude agents --json`. The listing holds every live Claude session of the user, of every kind.
- Each entry carries `cwd`, `kind`, `name`, `pid`, `sessionId`, `startedAt`, `status` and `waitingFor`. The `status` is `busy`, `waiting` or `idle`.
- A call takes about 0.1 seconds with 14 sessions live. It makes no model call and costs no tokens: it answers with the network cut off. This was run on macOS with CLI 2.1.358.
- **The session's file** is `<config>/sessions/<pid>.json`, in Claude's config folder. It adds the `entrypoint` and the start time of the process. The listing does not carry the `entrypoint`.
- **The kind** of a session is its `entrypoint`:

| `entrypoint` | Kind |
| - | - |
| `cli` | Terminal |
| `claude-desktop` | Desktop app |
| `claude-vscode` | VS Code |
| `sdk-cli` | A `claude -p` process, as each agent of the factory is |

- **The host drops its own agents** from what it lists, by process id, session id or `entrypoint`. The listing alone does not tell them apart: a `claude -p` process with its stdin open shows there as `kind: "interactive"`.
- **The transcript** of a session is `<config>/projects/<folder>/<sessionId>.jsonl`. `<folder>` is the working folder with every character that is no letter and no digit replaced by `-`. All three kinds write there.
- A session that has left the listing has ended. After a clean stop a session was gone from the listing one second later.
- A new process on the session id of a session that ended shows in the listing with the same `sessionId` and a new `pid`.
- A session that waits at the "trust this folder" prompt is not in the listing, so the farm does not show it.

**Unverified:** the field names of the listing and of the session's file. They are observed with CLI 2.1.358, not documented. The line format of the transcript is internal to Claude and can change with any release.

**Unverified:** the listing, the session's file and the place of the transcript on Linux. Linux is known from the documentation only. It is a live-suite case. See Linux.

### Which work item it belongs to

- The host ties a session to a work item by what it reads, in this order:
  1. The working folder of the session.
  2. The worktree and the branch of that folder, from `git -C <cwd>` or from `gitBranch` on the lines of the transcript.
  3. The `pr-link` line of the transcript, with `prNumber`, `prRepository` and `prUrl`. The host maps it to a work item as it maps a linked pull request.
- **A firm tie:** the session's branch or its pull request link maps to exactly one work item of a project.
- The name of the session is only a hint. It ties nothing.
- Only a session with a firm tie is an outside session. Every other session is shown nowhere, and the farm says nothing about it.

### On the farm: the farmhand without a hat

- Each outside session stands on its work item's plot as a farmhand without a hat. See Farm view.
- That farmhand is no agent. It does not count against the farmhand limit, which stays the most agents that the factory runs at once.
- It does not come from the rest bed, and the rest bed's count leaves it out.
- Several outside sessions on one work item get a farmhand each.
- A session that ends takes its farmhand away.
- While the work item has an unfinished run, its outside sessions are still shown. The farmhand without a hat then stands beside the run's farmhand.

### Flags, and Start work refused

- **waiting on you:** an outside session that waits for the dev sets the "waiting on you" flag on its work item.
- **no agent:** the "no agent" flag is absent while an outside session stands on the plot. It comes back when the last one ends.
- Neither a waiting session nor a session that ends makes an inbox entry or a push.
- **Start work is refused** while an outside session is tied to the work item. See Commands and consent.

### The transcript in the detail pane

- The detail pane of the work item has one more tab for each outside session. See Farm view.
- The tab shows the session's transcript, read from the session's own file. It is read-only: it has no feedback box and no run action.
- A line that the host cannot read is skipped. The tab then says once that parts may be missing.
- The tab goes when the session's process ends. It comes back with a new process on the same session id, as for any outside session.

### Take over

- Take over is the one action that the farm offers on an outside session. It is a button on the session's tab of the detail pane, behind a confirm.
- Take over does three things:
  - It makes the tracker writes of a working run start. See Commands and consent.
  - It stops the session. See The stop.
  - It starts a working run in the session's worktree. The run's first agent carries the session's conversation on, at the Implement stage. See The fork and the first prompt.
- From then on the run is a working run like any other, with every action of a run. It goes through the stages after Implement as a planted working run does, Prove included. See Pipeline.
- There is no live attach. The factory never steers the session's own process.
- Take over names one session. The other outside sessions of the same work item stay outside.
- A remote caller may take over. See Remote access.

### When Take over is offered

- Take over is offered only when the session sits in a git worktree other than the project's clone. A run never works in the clone.
- A session in the clone is watch only: it has its farmhand and its tab, and no Take over.
- Take over is not offered while the work item has an unfinished run. See Run lifecycle.

**Unverified:** a session in a real git worktree of a project. Every trial ran in a throwaway repository.

### The confirm, by kind

The confirm says what becomes of the session's window. Its text goes by the kind of the session:

| Kind | What the confirm says |
| - | - |
| Terminal | The session ends, and unsent text in it is lost. |
| Desktop app, VS Code | The window stays open but is no longer this work. Close it. Anything typed there starts a separate session in the run's worktree. |

### The stop

- The host stops the session with one SIGTERM to its process. The process id comes from the listing, matched by `sessionId` and `cwd`.
- SIGTERM ended all three kinds in about a second: a terminal session in about 0.8 seconds with exit code 143, a desktop app session in 0.80 seconds and a VS Code session in 0.85 seconds. For a terminal session that held while idle, in the middle of a turn and in a tool call. This was run on macOS with CLI 2.1.358.
- The stop keeps the conversation. A stop in a tool call writes no `tool_result`, so the transcript ends on the `tool_use`. A stop in the middle of a turn keeps the user's prompt and not the answer that was streaming.
- A terminal session's window ends with it, since the process is the window.
- A stop does not close a desktop app or a VS Code window. The desktop app shows nothing, and VS Code shows an error or a notice. Neither starts the process again by itself within 30 seconds, and neither loses the conversation.
- The host sends no SIGKILL to an outside session. A SIGKILL left a running child command alive, with process 1 as its parent, in the worktree that the run then takes. It also left the terminal as it was, and the session's file behind.
- A session that does not end has failed the stop. See At the farmhand limit, and when it fails.

**Unverified:** a desktop app or VS Code session that is stopped in the middle of a turn or in a tool call. Each was stopped only while idle.

**Unverified:** the stop of a session that waits at a permission prompt or at a question, or that has a background task, a subagent or an MCP server running.

**Unverified:** whether the desktop app starts the process again by itself after more than 30 seconds, and what a closed VS Code window or a quit of the desktop app does to a live session.

**Unverified:** the stop on Linux. It is a live-suite case. See Linux.

### The fork and the first prompt

- The run's first agent starts with `--resume <id> --fork-session`, where `<id>` is the session id of the outside session. This holds for every kind. See Agent runner for the other flags.
- The fork gives the run its own session id and its own transcript file. The host reads the run's session id from the fork's output, not from the outside session.
- The outside session's file stays the dev's. The fork does not change it, and no window can write to the run's transcript.
- The fork's file is in the same folder as the outside session's, under the new id. It starts with a copy of the outside conversation, so the run's transcript shows the conversation from before Take over.
- Nothing in the fork's file marks where the fork begins. The host places one line itself, "Taken over from an outside session", where the run begins. See Farm view.
- **The first prompt tells the agent to continue.** A resumed agent does not pick the interrupted work up by itself: it answers only the message that it gets.
- A command that the stop cut off is not run again. The fork holds a `tool_result` for it that says that the call was interrupted.
- The fork was run under the factory's flags on macOS with CLI 2.1.358, on three sessions: one idle, one stopped by SIGTERM in a tool call and one stopped by SIGTERM in the middle of a turn. Each ended with the result `success` and exit code 0, recalled a word from before the stop, and had a new session id and a new file. The first file was unchanged.
- A later process on the old session id leaves the fork alone: the first file grew, and the fork's file did not change.

**Unverified:** the fork of a session from a terminal, the desktop app or VS Code. The trial forked only sessions that `claude -p` had started. A plain `--resume` carried the conversation of all three kinds on.

**Unverified:** a fork while a process of the outside session is still alive.

**Unverified:** a fork of a long or compacted transcript, and with a model other than Haiku.

**Unverified:** the fork on Linux. It is a live-suite case. See Linux.

### The adopted worktree

- The run adopts the worktree that the session sits in, and works on the branch that it finds there. The host cuts no worktree for it.
- An adopted worktree keeps its own name and its own place. It is no factory worktree. See Backend.
- No setup runs in it: the run has no `setup` stage, and the host runs no setup script there.
- **The factory never removes a worktree that it did not cut.** No teardown runs on an adopted worktree, unasked or by a click. It gets no Tear down action and no teardown Notice. The dev removes it.

### At the farmhand limit, and when it fails

- At the farmhand limit the session is stopped at once. The run's first agent then waits in the waiting line, ahead of every waiting Plant. See Run lifecycle.
- When the stop or the fork fails, the run pauses with a Notice. See Inbox.
- **Retry stage on that run repeats the Take over,** not the stage with a fresh agent: the host stops the session again when it still lives, then forks the same session id again. The conversation is kept.

### When the dev uses the old window again

- A desktop app or VS Code window that the dev uses again starts a new process on the old session id, in the worktree that the run works in. The desktop app does so when the dev opens the session, before any prompt. VS Code does so at a prompt in its panel.
- The factory does nothing new about it. That process is an outside session: it stands on the plot as a farmhand without a hat beside the run's farmhand, with its tab.
- Take over is not offered on it while the run is unfinished.
- The factory does not pause the run and does not stop that process.
- The run's transcript stays the run's own. The detail pane reads the run's transcript file and nothing else for the run.

**Unverified:** a live desktop app or VS Code window that starts its process on the old session id after the fork. In the trial a `claude -p --resume` stood in for the window.

### What the farm does not do

- The farm does not interrupt, pause, stop or send feedback to an outside session. A stop comes only as part of Take over.
- See Out of scope.

## Reviewing pull requests

The factory reviews one pull request of a Ready-for-merge work item at the dev's click, whoever owns the work item. A review run reads the pull request and leaves a review draft. The dev edits the review draft, then posts or discards it. Apart from the one write of the start, nothing reaches the pull request before the dev's click on Post review.

### What can be reviewed

- The thing to review is a pull request of a work item in Ready-for-merge: mine, unassigned or another person's. It is no new kind of thing beside the work item.
- The work item gets no new local state. It stays Ready-for-merge before, during and after a review.
- **The unit is one pull request.** A work item with two open pull requests offers a review of each one apart.
- Only a pull request that the project counts can be reviewed. So the project of the pull request's repo offers the review, and a pull request in a repo that is no project never shows. See Work items and local state for which pull requests a project counts.
- A pull request with no linked work item that the project lists never shows.
- A draft pull request is not offered for review until it is published. Ready-for-merge already means that no open pull request of the work item is a draft.
- A pull request that the dev wrote can be reviewed too.
- Being asked as a reviewer does not decide what shows. See Review marks for the asked mark.

### The Market

- The Market is a panel. It lists the Ready-for-merge work items that have no plot: another person's, and the unassigned ones with no run and no worktree.
- A Ready-for-merge work item of mine stays on its plot and is never in the Market. So does any other work item that has a plot.
- The Hide others' items setting hides the rows of others' work items in the Market too. It never hides an unassigned one. See Farm view.
- On the farm the Market is a stall beside the shed, with a count. See On the farm: the stall, the walk and the plot.
- The Market opens from its stall, from Search and with the `M` key. The toolbar has no button for it. See Keyboard and Search.
- The title of a row opens the work item in the detail pane, as in the seed bag and the warehouse. The Market hides while the detail pane is open and returns when it closes.
- A work item under review leaves the list of the Market for a plot. It is back in the list when its review is posted or discarded.

### Review marks

Each pull request that can be reviewed carries one review mark.

| Review mark | When |
| - | - |
| not reviewed | No review run of the factory has read the pull request |
| reviewing | A review run of the pull request is unfinished |
| reviewed | The head commit of the pull request is the one that the last review read |
| changed since review | The head commit of the pull request is no longer the one that the last review read |

- The four marks are derived, never set by hand.
- They read from the host's own record alone: the factory's review runs and the commit that each one read. This holds for every pull request, the dev's own or not. See Backend.
- The host never reads the tracker's list of reviewers, its reviews or its votes for a mark. A review that the dev did by hand in the tracker gives no mark.
- A review run that the dev stops leaves the mark as it was before the run.
- **The asked mark** is a mark apart. A pull request that asks the dev as a person to review it carries it, so the dev sees what waits on them. A request to a team alone gives none.

### The Review command and its dialog

- A review starts only by the dev's click on Review for one pull request, in the detail pane of its work item. Nothing starts a review by itself, also not for a pull request with the asked mark.
- The Review click opens the review dialog. Start review in that dialog starts the review run. See Farm view for the fields of the dialog and their order.
- **Reviewers** is the reviewer count of the run, from 1 to 5. A review run always has a reviewer.
- **Prove** is a tick, off by default. See Prove and browser checks in a review.
- The dialog has no row for the doing group. Every agent of a review run is in the judging group: the reviewers, the thread checker, the Judge and Prove.
- The working directories and the instruction files work as in a Plant. See Pipeline.
- **Each click is a full review.** A new review of a pull request reads the whole diff as it stands, and builds on no earlier review.
- **One review at a time.** A pull request has one review at a time, and a work item has one review run at a time, also when it has two pull requests. See Run lifecycle.
- Review is refused on a work item with an unfinished run, as Fix is. For a work item of mine that includes a working run and a rework run.
- A remote caller may start a review, post it and discard it. See Remote access.

### What the start writes

- The start adds the dev as a reviewer on the pull request, so the author sees that a review is coming. It is the only tracker write of the start.
- The start makes no claim, removes no tag and writes no tracker state.
- **The consent line** of the dialog says: "This adds you as a reviewer on the pull request. The author may be notified, and that cannot be taken back." See Commands and consent.
- The host makes the write before it cuts the worktree. If the tracker refuses it, no run starts, and the dialog shows the tracker's error.
- **On a pull request that the dev wrote** the start writes nothing, on both trackers alike, and the dialog has no consent line. See Where the tracker refuses.

**Unverified:** the write that adds the dev as a reviewer on a pull request that another person wrote, on either tracker, and whether it notifies. The trial ran only on pull requests that the dev wrote. That such a write notifies and cannot be recalled is from the documentation.

### The review run and its stages

- A review run is a run of a fourth kind, beside the triage run, the working run and the rework run. See Pipeline.
- It makes no claim, changes no local state and changes no code. It opens no pull request and pushes nothing.
- Pause, Resume, Stop, Retry stage, feedback, the transcripts and the farmhand limit work as for any run. See Run lifecycle.

| # | Stage | Agents | Runs when |
| - | - | - | - |
| 1 | `setup` | as in a working run | Prove is ticked, and the project has a setup entry |
| 2 | Prove | 1 | Prove is ticked |
| 3 | Review | the reviewer count in parallel, and one thread checker, all read-only | always, and the thread checker only when the dev has an open thread on the pull request |
| 4 | Judge | 1, read-only | always |

- A review run has no Fix. It has no Verify, Implement, Simplify, browser check stage, Draft PR or Summary either.
- **Review:** each reviewer works alone and read-only, as in a working run. It reads whole files in the review worktree, the diff of the pull request's head against the merge base, and every review thread of the pull request.
- **Judge:** one read-only agent. It scores the findings and drops the duplicates. It gets the findings of Prove with those of the reviewers.
- An open review thread of another person makes the Judge drop a finding that the thread already makes. Such a thread gets no reply and no resolve.
- Review threads that are resolved are read and left alone.
- Of a project's stage notes and stage skills, only those of Review apply in a review run. See Projects.
- **The end:** the run is finished when the Judge ends, and its farmhands are free. What the Judge kept is the review draft. See The end of a review, Stop and Discard.

### The review worktree

- The host fetches the head of the pull request and cuts a detached worktree at that commit, with no branch. See Tracker calls of a review for the fetch on each tracker.
- A review always cuts its own worktree. A work item of mine that has a factory worktree gets one all the same, and its factory worktree is left alone.
- With Prove off it is a plain worktree: no worktree setup, no port and no app.
- The run finishes on the commit that it started on. See A moved head.
- The host removes the review worktree when the review is posted or discarded, and when the dev stops the review run.
- The review worktree is no factory worktree under the rules of Teardown: it gets no Tear down action and no teardown Notice, and no merge removes it. See Run lifecycle and Backend.

### Prove and browser checks in a review

- With the Prove tick, the stages are setup, Prove, Review and Judge: the order of a working run. See Pipeline for what Prove does.
- **Setup only with Prove.** With Prove ticked, the host runs the project's worktree setup in the review worktree before Prove, as it does for a working run. A failed setup pauses the run, as in a working run. See Run lifecycle.
- With Prove ticked, the project's worktree teardown runs when the review is posted or discarded, before the host removes the worktree.
- Prove's findings go to the Judge with the reviewers' and land in the review draft. A finding about behavior has no line. See Findings outside the diff.
- **Browser checks** is a tick that lets the Prove agent reach the running app with the project's browser skill. It is disabled while Prove is off, and in a project with no browser skill.
- A review run has no browser check stage of its own and records no clip.

**Unverified:** Prove in a review run. Nothing of it was built, run or prototyped.

### The thread checker

- The thread checker is one agent of the Review stage. It runs beside the reviewers, read-only, when the dev has an open review thread on the pull request.
- It verifies every open thread against the reviewed commit.
- **A thread of the dev's** is one whose first comment is by the dev's login. It gets a reply in the review draft, under "Your threads". The reply says one of two things:
  - fixed, with a resolve of the thread;
  - not fixed, with what is still wrong.
- The dev can edit or drop each reply. The resolve has a switch of its own. A "not fixed" reply is on by default.
- A thread that the thread checker cannot judge shows as "not judged" and gets no reply.
- A thread that another person started gets no reply and no resolve. See The review run and its stages for what the Judge makes of it.
- No agent writes the reply or the resolve. The host sends both at Post review. See Commands and consent.

**Unverified:** the reply and the resolve on a thread that the dev started on a pull request that another person wrote. The trial replied to and resolved the dev's own threads on the dev's own pull requests.

### On the farm: the stall, the walk and the plot

- The Market is a place on the farm canvas: a stall beside the shed, with a count on its sign. A click on the stall opens the Market panel. See Farm view.
- **The walk.** On Start review a farmhand walks from the rest bed to the stall, takes the crop, walks the lanes to a free plot and plants it. The farm grows as for a Plant.
- The work item leaves the list of the Market. It stays on the plot while the review run works and while the review draft waits.
- When the review is posted or discarded, the crop goes back to the stall and the plot is free.
- A work item that has a plot already gets the farmhand straight on its plot, and keeps the plot after the review.
- So a plot can hold another person's work item, or an unassigned one, for the length of a review.
- The stall, the Market panel, the walk from the stall to a plot and the review dialog follow the prototype on the `prototype/board-layout-plots` branch.

**Unverified:** the walk back to the stall. It is not prototyped.

### Commands on another person's planted work item

A work item of another person that stands on a plot for a review takes only the commands of that review:

- Pause, Resume, Stop, Retry stage and feedback on the review run;
- Post review and Discard on the review draft;
- Delete transcripts of the review.

- It has no Move to menu, no Fix, no Start work and no Tear down button.
- The read-only rule of Work items and local state holds for every other command.

### The review draft and the Review tab

- The review draft is what a finished review run leaves for the dev. The host holds it, for both trackers. Neither tracker gets a pending review or a hidden comment.
- Nothing of it reaches the tracker before the dev's click on Post review.
- The detail pane shows it in the Review tab. See Farm view.
- The tab shows the summary first, then the findings by file. Each finding shows its line, its score, its text and the few lines of code that it points at.
- Each finding has Edit and Drop. A dropped finding can be put back.
- The replies of the thread checker stand under "Your threads". See The thread checker.
- The tab has no diff viewer. A link opens the pull request in the tracker.
- **Under 750 pixels** it is the same tab, in the bottom sheet of the detail pane. Each finding is one row, which opens to edit. See Phone layout.
- A posted review stays readable from the work item: its findings and its transcripts.

**Unverified:** the Review tab. It is not prototyped, at either width.

### Findings outside the diff

- The host checks the line of each finding against the diff when the review draft is made, and again when the dev edits a finding.
- A finding on a line outside the diff is marked "in the summary" in the Review tab. It posts as a `file:line` entry at the end of the summary, and not as a line comment. This holds on both trackers alike.
- A finding with no line goes the same way. A finding of Prove about behavior is one.
- GitHub's review call is all or nothing: with one comment on a line outside the diff it answers 422, "Line could not be resolved", and posts no review and no summary. The check above keeps such a comment out of the call.

**Unverified:** what Azure DevOps does with a line thread outside the diff, and a comment on a whole file on either tracker. Neither was tried, and the host sends neither.

### Post review and the verdict

- Post review is one click, behind a consent. It sends everything that the review draft still holds: one line comment for each kept finding, the replies and the resolves on the dev's own threads, one summary, and the verdict.
- **The verdict** is the dev's choice at Post review:

| Verdict | GitHub | Azure DevOps |
| - | - | - |
| Comment only, the default | the review event `COMMENT` | no vote |
| Approve | `APPROVE` | the vote `approve` |
| Request changes | `REQUEST_CHANGES` | the vote `wait-for-author` |

- The factory never proposes a verdict.
- The Azure DevOps votes "reject" and "approve with suggestions" are not offered.
- A review draft with no finding left can still be posted.
- **GitHub:** the line comments, the summary and the verdict go as one review call. The replies and the resolves are calls of their own.
- **Azure DevOps:** the host posts the items one by one, the verdict last, and stores each one that the tracker took.
- The host makes every call, under the dev's login. No agent posts. See Commands and consent.
- Nothing that was posted is taken back.

**Unverified:** `APPROVE` and `REQUEST_CHANGES` on GitHub, and the votes on Azure DevOps, on a pull request that another person wrote. The trial ran only on pull requests that the dev wrote.

**Unverified:** the review call on GitHub while the dev has a pending review of their own on the pull request.

**Unverified:** the summary of a review as a comment on an Azure DevOps pull request. The trial posted line threads and votes there, and no summary.

### Where the tracker refuses

- **A pull request that the dev wrote, on both trackers alike:** only Comment only shows at Post review, and the start writes nothing. A review of it is still offered.
- GitHub refuses the rest there. A reviewer request for the author answers 422, "Review cannot be requested from pull request author." `APPROVE` and `REQUEST_CHANGES` on an own pull request answer 422 too. `COMMENT` posts.
- Azure DevOps would take a vote and a reviewer add from the author. The factory sends neither.
- **An Azure DevOps pull request that is a draft at Post review:** the host reads the draft flag when Post review opens. Only Comment only shows, with a line that says why. The line threads, the replies, the resolves and the summary post.
- Azure DevOps refuses the votes `approve` and `wait-for-author` on a draft, with "You cannot vote on draft pull requests."
- A draft is never offered for review. So this is only the pull request that went back to draft after the Review click.
- GitHub takes a verdict on a draft, so nothing changes there.

### A failed post

- When a call of Post review fails, the host stops there and raises a Notice with Retry. See Inbox.
- Retry sends only what is left. What the tracker took stays, and is not sent again.
- When GitHub's review call answers 422, nothing of that call is posted, and the same Notice opens.
- Nothing that was posted is taken back after a failure either.

### A moved head

- A review run finishes on the commit that it started on, also when the pull request gets new commits in the meantime.
- The review draft stays. The pull request then shows the review mark "changed since review".
- Post review is still offered. Its consent has one more line, which says that the comments are on an older commit.
- The dev can Discard the review draft and click Review again, for a full review of the new head.

### The end of a review, Stop and Discard

- When the Judge ends, the run is finished and the Notice "Review ready" opens. It pushes as any inbox entry does. See Inbox and Push notifications.
- The Notice closes when the review draft is posted or discarded.
- **Post review** sends the review. The host then removes the review worktree, and the plot of a Market work item is free. See Post review and the verdict.
- **Discard** drops the review draft and posts nothing. The host removes the review worktree, and the plot of a Market work item is free.
- **Stop on a running review** discards it: the worktree is removed, the plot is free, and the review mark is back to what it was.
- The write of the start is not taken back by any of the three.
- A posted review keeps its findings and its transcripts, readable from the work item. Delete transcripts deletes the transcripts of a finished review run, as of any finished run. See Backend.

### Tracker calls of a review

The calls below were tried on 2026-12-30 on macOS, with the dev's own `gh` and `az` logins, on pull requests that the dev wrote. See Trackers for the table of operations.

- **The head on GitHub** is `refs/pull/<n>/head`, and `git fetch origin pull/<n>/head` fetches it.
- **The head on Azure DevOps:** there is no `refs/pull/<n>/head` there, only `refs/pull/<n>/merge`. So the host fetches the commit id that the pull request reports as `lastMergeSourceCommit`. The worktree is then at the head that the review names.
- `git worktree add --detach <path> <commit>` cuts the worktree on both.
- **A line comment on GitHub** is an entry of `comments` in the review call, with its `path` and `line`, and `start_line` for a range. One POST to `pulls/<n>/reviews` with `commit_id`, `body`, `event` and `comments` makes one review with its line comments.
- **A line thread on Azure DevOps** is a POST to `pullRequestThreads` through `az devops invoke`, with a `threadContext` of `filePath`, `rightFileStart` and `rightFileEnd`. It lands on the line of the file with the status `active`.
- **A vote on Azure DevOps** is `az repos pr set-vote --id P --vote approve` or `wait-for-author`. A vote adds the dev as a reviewer by itself.
- **A reply** to a thread of the dev's: on GitHub a POST to `pulls/<n>/comments/<id>/replies`, on Azure DevOps a POST to `pullRequestThreadComments` with the `parentCommentId`.
- **A resolve:** on GitHub the mutation `resolveReviewThread`, on Azure DevOps a PATCH of the thread to the status `fixed`.
- **A deleted thread on Azure DevOps** is still in the answer of the threads call, with `isDeleted: true`. The host skips it, as the Threads tab does.
- **What cannot be taken back:** a submitted review on GitHub can be neither deleted nor dismissed. On Azure DevOps a vote can be reset to 0 and a reviewer removed, but the system threads that each one wrote stay for good. So the factory takes nothing back.

**Unverified:** which of these writes send a notification. One account made every write of the trial, on its own pull requests, so none was seen. That every publish notifies and cannot be recalled is from the documentation.

**Unverified:** a review of a pull request from a fork: the fetch of its head and each write.

## Linux

### What phase 2 claims

- Phase 2 holds on Linux for every part, with daemon mode, the start at login and remote access included.
- No Linux fact needs a run before this spec is locked. Each Linux fact that was not run is marked **Unverified** where it stands and listed in Unverified facts.
- That covers the systemd user unit and lingering, the SIGTERM handler, the readings from `/proc`, the tagged `tailscaled`, the stop and resume of an outside session, and the read of Claude's usage. See Daemon mode, Signboard, Remote access and Outside sessions.

### How a Linux fact loses its mark

- **A fact that needs no login** becomes a gate test in its build ticket: the systemd user unit, lingering, the SIGTERM handler and the readings from `/proc`. CI's Linux runner runs it, since it has systemd, `sudo` and a real `/proc`. The fact loses its mark when its test passes there.
- **A fact that needs a login** becomes a live-suite case: the read of Claude's usage, the stop and resume of an outside session, and the tagged `tailscaled`. It keeps its mark until someone runs the live suite on Linux. See Testing.
- Nothing else is added for Linux: no virtual machine, no container and no extra CI workflow.

## Testing

The factory is tested mostly through its own API, against fake `claude`, `az` and `gh` executables and real git. One gate runs in the agent's worktree and again in CI. Only a live suite against the real CLIs stays outside the gate.

### Seams and fakes

- **`claude`, `az` and `gh` are fake executables.** Tests put small fake programs first on `PATH`, and the host spawns them exactly as it spawns the real ones.
- The fakes exercise process spawning, stream parsing, feedback on stdin and process-tree kills.
- No trait or other production seam is added for tests.
- **Scripting a fake.** An environment variable names a scenario file, and the scenario file tells each fake what to replay.
- **Git is the real binary.** Each test makes a throwaway repository with a local bare repository as its remote.
- Worktree reuse, git's refusal to check out one branch in two worktrees, and the fully-pushed check run against git itself.
- **Isolation.** Every test gets its own temp data folder and a free port, through the environment override, so a test host's orphan cleanup can never touch the released factory. See Backend.
- **Poll interval.** Tests set the poll interval override to a fraction of a second. See Backend.

**Unverified:** that fake executables on `PATH` are enough to redirect every CLI call the host makes; no host code exists yet.

### Recorded fixtures

- The fake `claude` replays stream-json recorded from real CLI runs.
- The fake `az` and `gh` replay recorded JSON output.
- Fixtures are committed.
- **Scratch sources only.** Fixtures and the live suite use three sources: this repository's own GitHub issues, a scratch Azure DevOps project made for the purpose, and a throwaway git repository for Claude runs.
- No other project is ever recorded.
- Creating the scratch Azure DevOps project is a task for the build.
- The live suite refreshes the fixtures. See Live suite.

### Test levels

| Level | How it runs | What it covers |
| --- | --- | --- |
| Backend, through the API | Starts the real host with the fakes and a temp repository, drives it by HTTP POST and reads the event stream, as the frontend does | Whole flows: Plant to draft, a failed stage and Retry stage, a restart with orphans, the waiting line at the farmhand limit |
| Backend, unit | Unit tests | Pure logic only: local state derivation, waiting-line order, the stream parser, plot placement |
| Frontend, component | A simulated DOM, fed fake snapshots and events | The seed bag, detail pane, inbox and dialogs, and the keyboard and focus rules |
| Farm scene | Logic only | Which plot, which crop stage, which farmhand goes where |
| Browser suite | The released binary with the fakes, in Chromium and Firefox | A few whole journeys: add a project, Plant, Plant in another working directory, answer a Question, see the draft, fix a finding and a thread on it and post an edited reply |

- Most tests are backend tests through the API.
- The farm scene gets no pixel or screenshot comparison.
- The browser suite is small. Each journey is a test of its own, so a failure names the journey that broke. Only the first one adds its project through the dialog.
- The browser suite fails on any `securitypolicyviolation` event. See Security of the page.
- **App survival.** One API-level test covers how the running app outlives the agent or script that started it. The fake `claude` and a real setup script each start one background child and one attached child. The test asserts which children are alive after a normal end, after Stop and after a factory restart. It runs on macOS and Linux. See Agent runner for the kill rule it checks.

### The gate

- The gate contains: format check, lint with warnings as errors, type check, backend tests, frontend tests, a release build, and the browser suite.
- The app survival test is part of the gate.
- **In the worktree.** When this repository is set up as a project, its quality gate commands are the factory's whole gate, as for any project. See Projects.
- **A weakened gate.** No technical guard stops an agent from weakening the gate. The dev reviews every diff, and the pull request summary must list any deleted or relaxed test and any change to fixtures or the CI workflow.
- **Time.** The gate is fast enough for an agent to run in its worktree. Measured on 2026-12-25: the browser suite takes 17 seconds on macOS, 3 of them for the journeys, and the whole gate took under 5 minutes on CI's Linux runner, before the journeys.

### CI

- GitHub Actions runs the same gate on every pull request.
- CI runs on macOS and Linux. Windows is not supported in v1.
- CI is a check the agent does not control.
- CI is a required check: a ruleset on `main` requires the gate to pass on macOS and on Linux before a pull request merges. The repository is public so that GitHub allows the ruleset.

### Live suite

- A small opt-in suite runs against the real CLIs on the dev's logins.
- It refreshes fixtures and catches drift after a CLI upgrade. This matters because the factory pins no CLI version.
- It is outside the gate, because it needs logins and costs tokens.
- **Unverified facts become live cases.** Each fact this spec marks unverified that the live suite can reach becomes a live-suite case, written when the code that leans on it is built. See Unverified facts for the full list.
- **All live cases must pass once before v1 is released.**
- The cases are Rust unit tests with an ignore mark, inside the crate, so they call the host's own functions and send what the factory sends. The gate compiles them and never runs one.
- The addresses and numbers of the scratch sources come from the dev's environment. The cases of a missing one are skipped, and the output says so. A case that has to pass on Linux too says so when it runs elsewhere.
- Every case takes back its own tracker writes, also when it fails. No case merges, publishes or closes anything, or deletes a branch, so a fact that needs that has no case.
- Claude cases use Haiku for facts about the protocol and Sonnet for facts about what an agent does. The suite prints the tokens it used.
- A refreshed fixture replaces the committed one only after a check finds no home path, email address, other organization or private name in it.
- A fact that is not about a real CLI goes to the level that can test it: a git fact to the real-git tests, a frontend fact to the browser suite.
- The live suite holds the real CLI's side of app survival: that a background process left by a Bash tool call of the real CLI outlives the agent on Linux, after a terminal hangup and after a graceful exit, and that the CLI still runs each Bash tool call in its own process group.

### Left to the build tickets

- The spec fixes the levels, the fakes, the gate and CI.
- The build tickets pick the test runner, the component test library and the browser driver against current docs.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [How the factory itself is tested](https://github.com/kurokeita/agents_farm/issues/24), [How the factory itself is tested, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/24#issuecomment-7829004655), [Keeping the app alive past the agent that started it](https://github.com/kurokeita/agents_farm/issues/26), [Tracker facts for Azure DevOps and GitHub](https://github.com/kurokeita/agents_farm/issues/4), [Project configuration schema, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/11#issuecomment-7828786746), [Backend architecture: persistence, polling and realtime channel, change of 2026-12-18](https://github.com/kurokeita/agents_farm/issues/12#issuecomment-7828772825)

## Unverified facts

Each fact below is marked **Unverified:** in the section that relies on it. No test has confirmed it. The opt-in live suite holds a case for each one it can reach, and that suite must pass once before v1. See Testing. See Linux for how a Linux fact of phase 2 loses its mark.

### Azure DevOps

| Fact | Relied on in |
| - | - |
| The error an API caller gets when a rule blocks a state transition. | Trackers, Commands and consent |
| Whether the time of day in a `ChangedDate` literal counts when `timePrecision` is not set. | Trackers |
| The `multilineFieldsFormat` patch for Markdown and its one-way nature. | Trackers |
| A read of work item comments: flat, paged with `continuationToken`, sorted with `order=asc`, and with `&quot;` in a Markdown one. | Trackers, Farm view |
| The `id` of `az repos show` is the repository id in the link of a pull request. | Trackers, Work items and local state |
| The web page of a pull request opens under the ids of its project and repository. | Trackers, Farm view |
| `workItemsBatch` without a project reads work items of every project of the organization. | Trackers, Farm view |
| Every process sets `ClosedDate` on a completed work item. | Trackers, Farm view |
| The URL of a link to a work item of another organization, and the web page of a work item under the id of its project. | Trackers, Farm view |
| The pull request thread `status` field on the REST threads endpoint, read through `az devops invoke`. | Trackers |
| A reply in a pull request thread, which leaves its status alone. | Trackers, Commands and consent |
| The upload of a pull request attachment, and the closed thread that links it. | Trackers, Pipeline |
| The size limit of a pull request attachment, and whether a clip plays inline there. | Trackers, Pipeline |
| Whether any `az` command surfaces the rate limit headers. | Trackers |
| A completed pull request still has its `lastMergeSourceCommit` after its branch is deleted. | Trackers, Run lifecycle |

Checked by hand on the scratch project on 2026-12-23, and still cases for the live suite: the state categories of the Scrum kinds, `Removed` included; the `wiql`, `workItemsBatch` and `workItemTypes` resources; `@project`, `@CurrentIteration` and `@Me` in a query; the pull request relation; `isDraft`; `multilineFieldsFormat` on a read; the two calls of the setup auth check; `--assigned-to me`, and an empty `System.AssignedTo`; the claim and the state in one update, and the error for a state that does not exist; the `batch` resource, with its 412 for an old `/rev`; `replace` on `System.Tags`, and `add`, which merges; a move from In Progress back to Proposed; a Markdown comment through `comments`; a linked draft pull request, published and turned back into a draft.

### GitHub

| Fact | Relied on in |
| - | - |
| Which API (REST, GraphQL or Search) each `gh` subcommand uses. | Trackers |
| How `gh api` reports a 304 response. | Trackers |
| The fields for the related issues of an issue, and how the API reports one that the dev may not read. | Trackers, Farm view |
| A published pull request goes back to a draft with `gh pr ready --undo`. | Trackers, Commands and consent |
| A reply in a review thread with `addPullRequestReviewThreadReply`, and where it goes while the dev has a pending review. | Trackers, Commands and consent |
| The size limit of `gh pr comment --attach`. | Trackers, Pipeline |

The tracker research lists four more untested items that no rule in this spec relies on: the `[System.AssignedTo] = ''` unassigned filter, Azure DevOps ETag support, reading service hook events from a queue, and `gh event listen` enablement.

### Claude CLI

| Fact | Relied on in |
| - | - |
| The control requests, the control responses and the `stdio` value of `--permission-prompt-tool` have no public specification. | Agent runner |
| Closing stdin never cuts a turn short, and a graceful CLI exit runs to its end. | Agent runner, Pipeline |
| The `priority`, `uuid` and `origin` of a user message have no public specification, and a CLI older than 2.1.286 interrupts the turn on priority now. | Agent runner |
| The `background_tasks_changed` and `task_updated` events have no public specification, and they tell a task that an interrupt moved to the background from every other one. | Agent runner |
| Whether the triage and implement skills, which turn off model invocation, can be started any other way than a slash command. | Pipeline |
| A resumed agent reliably asks a typed question again. | Agent runner, Run lifecycle |
| `--session-id` combined with `--resume`. | Agent runner |
| The host can kill an agent after `init` and before the first model turn spends tokens. | Agent runner |
| The `init` field names hold across CLI versions. | Agent runner |
| `showThinkingSummaries` keeps working outside interactive sessions. | Agent runner |
| A read-only agent's final message reliably carries a complete outcome the host can parse. | Agent runner |
| The host can tell a login error from any other poll failure in the output of `az` and `gh`. | Inbox |
| A headless agent loads user and project instruction files, hooks and skills. | Commands and consent |
| The exact command patterns of the deny list on each tracker. | Commands and consent |
| A stage prompt reliably makes an agent read the ticked instruction files. | Pipeline |
| The CLI prunes its sessions after 30 days by default. | Run lifecycle |
| An agent in a worktree inside the clone does not also load the `CLAUDE.md` of the clone. | Backend |
| An agent that starts in a subfolder loads the `CLAUDE.md` and the skills of that folder and of every parent up to the root of the repository. | Agent runner |
| `--add-dir` loads the skills, commands and subagents of the added directory, and its `CLAUDE.md` and rules only with `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1`. It does not load the hooks or permission rules of that directory. | Agent runner |
| The CLI reads the shared `.claude/settings.json`, with its hooks, permission rules and enabled plugins, only from the directory it starts in, and not from a parent. | Agent runner, Commands and consent |
| What the `auto` mode does with an edit outside the start directory, the added directories and the run's folder. | Agent runner |
| With the sandbox on, git commands can fail with an `index.lock` error when `claude` runs in a subfolder of a worktree. | Agent runner |

### Processes and git

| Fact | Relied on in |
| - | - |
| Process group, kill and re-parenting behavior on Linux. It was tested on macOS with CLI 2.1.352 only. | Agent runner, Pipeline |
| A later CLI version still runs each Bash tool call in its own process group. | Agent runner, Pipeline, Signboard |
| A background process survives a terminal hangup. | Agent runner, Pipeline |
| The CLI's own background task feature behaves like a shell `&` inside one Bash tool call. | Agent runner, Pipeline |

### Backend and frontend

| Fact | Relied on in |
| - | - |
| No Rust crate was checked for SQLite or server-sent events, and `rust-embed` was never run. | Backend |
| Stream logs take 10 to 100 MB per run. | Backend |
| The Vite development proxy does not buffer server-sent events. | Frontend stack |
| The heartbeat watchdog recovers the stream through the Vite proxy in both failure modes. | Frontend stack |
| An image request without a cookie fails on either tracker. | Frontend stack |

### Testing

| Fact | Relied on in |
| - | - |
| Fake executables on `PATH` are enough to redirect every CLI call the host makes. | Testing |

### Daemon mode

| Fact | Relied on in |
| - | - |
| A start of the unit at login on macOS, after a logout or a restart, and with a locked screen or a locked Keychain. | Daemon mode |
| The released binary under the unit that `daemon on` writes. | Daemon mode |
| A real Rust panic and a real kill for lack of memory under the unit, and a daemon that fails at every start over more than a few tries. | Daemon mode |
| `gh` reads its token from the Keychain in a launchd job. | Daemon mode |
| The factory's own calls to `gh`, `az` and `claude` under the unit, with the prompt as stream-json on stdin and with `--permission-prompt-tool` and `--settings`. | Daemon mode |
| Whether an orphaned agent keeps working once its pipes to the dead daemon are closed. | Daemon mode |
| The `tailscaled` with the released binary as its parent, and as the child of a foreground factory after a crash. | Daemon mode |
| On Linux: the systemd user unit, with its place, its load, its start at login and its output to a file instead of the journal. | Daemon mode, Linux |
| On Linux: `Restart=on-failure`, `RestartSec=10` and `StartLimitIntervalSec=0`, and that a death by SIGTERM counts as clean under them. | Daemon mode, Linux |
| On Linux: the user's service manager ends about 10 seconds after the last session unless lingering is on, and the check that `daemon on` makes for it. | Daemon mode, Linux |
| On Linux: systemd ends every process of the unit, those in their own process group included. | Daemon mode, Linux |
| On Linux: the factory's SIGTERM handler. | Daemon mode, Agent runner, Linux |
| On Linux: `gh`, `az` and `claude` find their logins under a systemd user unit, `gh` in the Secret Service. | Daemon mode, Linux |
| On Linux: the tagged `tailscaled` as the factory's child. | Daemon mode, Remote access, Linux |

### Remote access

| Fact | Relied on in |
| - | - |
| The grant in the tailnet policy alone keeps out a caller that is not the dev's user. | Remote access |
| The factory itself behind the Service: its own page, its event stream and the installed app. The trials used a stand-in server. | Remote access |
| Android, and Safari on iOS, through the Service. | Remote access |
| The Service and its certificate need no paid plan. | Remote access |
| The installed app on iOS keeps its cookie for 14 days. | Remote access |
| An expired key of the `tailscaled` shows as `NeedsLogin`. | Remote access |
| `tailscale debug prefs` is a stable way to read the advertised Services. | Remote access |
| The states of remote access under a real loss of network, with a caller on another device, and for a Service that is deleted in the admin console. | Remote access |
| How long the `tailscaled` takes to notice a removal from the tailnet or a revoked approval. | Remote access |
| A loss of the coordination server that lasts the 5 minutes of Reconnecting. The longest loss in the trial was 160 seconds. | Remote access, Inbox |
| On Linux: the login of the tagged `tailscaled`, the Service and the reads of its state. | Remote access, Linux |
| The installed app on iOS sends `Sec-Fetch-Site` on every call. | Security of the page |
| The script policy in a browser, and that the styles of React and of the transcript list pass `style-src 'self'`. | Security of the page |
| The script policy in Safari and in the installed app on a phone. | Security of the page |

### Phone layout

| Fact | Relied on in |
| - | - |
| The phone layout in Safari on iOS, where the browser's bottom bar meets the dock, and on any Android phone. | Phone layout |
| The phone layout in the installed app, which has no browser bars, and through the Service, with its HTTPS and its slow first request. | Phone layout |
| The project, Refresh, the Signboard button and the search button fit in one row of the header at 360 pixels. | Phone layout |
| The dock under a thumb, and the refused Plant that sticks in view on a phone. The dev named no fault and was not asked about either. | Phone layout |
| A confirm ignores the swipe down. No confirm was swiped in the trial. | Phone layout |

### Installed app

| Fact | Relied on in |
| - | - |
| Android: Chrome installs a site that only the tailnet reaches as an app and not as a shortcut, and an Android browser takes the `ts.net` certificate with no warning. | Installed app |
| Safari on iOS as the browser that installs, and with it the `apple-touch-icon` link. | Installed app |
| The hat stays after the system fetches the manifest again. iOS fetched it once in the trial. | Installed app |
| The icon behind a round mask, and under the tinted icon style of iOS. | Installed app |
| The favicon at 16 pixels on a screen that is not dense. | Installed app |
| How long a cold start from the cached shell takes with the factory down. | Installed app |
| What an iOS installed app shows when the host cannot be reached and nothing is cached, and how a `ts.net` name fails with Tailscale off. | Installed app |
| The farm that is marked as out of date with its disabled actions while the stream is down, the notice after 60 seconds, and the retry on a return to the foreground. | Installed app, Frontend stack |
| A new version of the page reaches the installed app. | Installed app |

### Push notifications

| Fact | Relied on in |
| - | - |
| Push against this factory. It was seen only in an earlier factory of the dev with the same design, on an iPhone. | Push notifications |
| Delivery of a push on Android. | Push notifications |
| No push service needs to reach the server that sends. | Push notifications |
| What a tap on a push notification does on iOS with the tailnet off. | Push notifications |

### Keyboard and Search

| Fact | Relied on in |
| - | - |
| The tier of Search for an unbroken match at the start of a word. Only the rule without it was run. | Keyboard and Search |
| Projects and panels rank in Search as on screen, with the work items of the project on screen. | Keyboard and Search |
| Search is fast enough on real work items. The timings are from Node on 3,000 made-up work items, with no real title. | Keyboard and Search |

### Settings and projects

| Fact | Relied on in |
| - | - |
| The rail of Settings with the keyboard alone. | Settings |
| A long stage note in the Stages tab. | Settings |
| Settings on a real phone, and that every desk only field is hidden for a remote caller. | Settings, Remote access |
| The Add project dialog takes an empty list of quality gate commands. Nothing of the dialog was built or run. | Projects |
| The host reads the project's git identity again at each agent start. | Projects |
| A project's own skill that says to fix what breaks obeys Prove's "find only". | Projects, Pipeline |

### Signboard

| Fact | Relied on in |
| - | - |
| The Signboard on a real phone. The prototype was judged in a desktop browser. | Signboard |
| How often Claude's usage may be read. The documentation gives no numbers. | Signboard |
| `claude -p "/usage"` under the unit of daemon mode on macOS. | Signboard, Daemon mode |
| The usage report with an API key, with a Team or Enterprise seat and with a window that is used up, and what its `is_active` means. | Signboard |
| App memory plus wired plus compressed memory equals "Memory Used" of Activity Monitor, and `ri_phys_footprint` is its Memory column. | Signboard |
| The Mach time units of `proc_pid_rusage` on an Intel Mac. | Signboard |
| The Disk gauge with more than one disk, a clone on a second file system, and the Worktrees row. Nothing of them was run. | Signboard |
| The gap between the disk reading and Finder's free space is the space that the system can free. | Signboard |
| The worktrees walk with a cold cache, and over more than 100,000 entries. | Signboard |
| On Linux: the readings from `/proc` and their cost: the machine's CPU, RAM and swap, and a farmhand's process tree, CPU time and RAM. | Signboard, Linux |
| On Linux: `statvfs` over the data folder and the clones, the drop of duplicates by device, and the worktrees walk. | Signboard, Linux |
| On Linux: `claude -p "/usage"`, and under a systemd user unit. | Signboard, Linux |

### Outside sessions

| Fact | Relied on in |
| - | - |
| The field names of `claude agents --json` and of the session's file in `<config>/sessions`. They are observed, not documented. The line format of a transcript is internal to Claude. | Outside sessions |
| A session in a real git worktree of a project: its tie to a work item, its stop and its fork. Every trial ran in a throwaway repository. | Outside sessions |
| A desktop app or VS Code session that is stopped in the middle of a turn or in a tool call. Each was stopped only while idle. | Outside sessions |
| The stop of a session that waits at a permission prompt or at a question, or that has a background task, a subagent or an MCP server running. | Outside sessions |
| Whether the desktop app starts the process again by itself after more than 30 seconds, and what a closed VS Code window or a quit of the desktop app does to a live session. | Outside sessions |
| A fork of a session from a terminal, the desktop app or VS Code. Only sessions that `claude -p` had started were forked. | Outside sessions |
| A fork while a process of the outside session is still alive. | Outside sessions |
| A fork of a long or compacted transcript, and with a model other than Haiku. | Outside sessions |
| A live desktop app or VS Code window that starts its process on the old session id after the fork. A `claude -p --resume` stood in for it. | Outside sessions |
| On Linux: the listing, the session's file and the place of the transcript. | Outside sessions, Linux |
| On Linux: the stop of an outside session by SIGTERM, for each kind. | Outside sessions, Linux |
| On Linux: the fork with `--resume <id> --fork-session`. | Outside sessions, Linux |

Confirmed by a trial on macOS with CLI 2.1.358, and so not marked: SIGTERM ends a terminal session cleanly while idle, in the middle of a turn and in a tool call; SIGTERM ends an idle desktop app session and an idle VS Code session; the window of either stays and starts no process by itself within 30 seconds; `--resume <id> --fork-session` under the flags of the spawn command, also after a stop in the middle of a turn or in a tool call; `claude agents --json` answers in about 0.1 seconds and makes no model call.

### Reviewing pull requests

| Fact | Relied on in |
| - | - |
| Adding the dev as a reviewer on a pull request that another person wrote, on either tracker. | Reviewing pull requests, Trackers |
| `APPROVE` and `REQUEST_CHANGES` on GitHub, and the votes `approve` and `wait-for-author` on Azure DevOps, on a pull request that another person wrote. | Reviewing pull requests |
| A reply and a resolve on a thread that the dev started on a pull request that another person wrote. | Reviewing pull requests, Commands and consent |
| Which writes of a review send a notification. No trial saw one, since one account made every write on its own pull requests. | Reviewing pull requests, Commands and consent |
| A review of a pull request from a fork: the fetch of its head and each write. | Reviewing pull requests |
| The review call on GitHub while the dev has a pending review of their own on the pull request. | Reviewing pull requests |
| The summary of a review as a comment on an Azure DevOps pull request. | Reviewing pull requests, Trackers |
| What Azure DevOps does with a line thread outside the diff, and a comment on a whole file on either tracker. The host sends neither. | Reviewing pull requests |
| Prove in a review run, with its setup and teardown. Nothing of it was built, run or prototyped. | Reviewing pull requests, Pipeline |
| The Review tab with the review draft, at either width, and the walk back to the stall. Neither is prototyped. | Reviewing pull requests, Farm view |

Confirmed by a trial on macOS on 2026-12-30, with the dev's own `gh` and `az` logins on pull requests that the dev wrote, and so not marked: the fetch of a pull request's head and a detached worktree at it, on both trackers; one review call on GitHub with line comments, a summary and `COMMENT`, also by the author; GitHub's refusal of `APPROVE`, `REQUEST_CHANGES` and a reviewer request on the author's own pull request, and of a review call with a line outside the diff; a line thread with a `threadContext` on Azure DevOps; the votes `approve` and `wait-for-author` on a published pull request there, and their refusal on a draft; a reply and a resolve on the dev's own thread, on both trackers; a deleted thread that the threads call of Azure DevOps still returns. The trial printed no CLI version.

### Prove

| Fact | Relied on in |
| - | - |
| The prompt alone keeps Prove from changing a tracked file. Prove builds and runs, and the host does not check it. | Pipeline |
| The Judge scores a break that Prove saw happening high enough for Fix to take it. | Pipeline |

## Out of scope

- Agents other than Claude.
- Multi-user or hosted deployment. The factory serves a single user from their own machine. See Remote access.
- Trackers beyond Azure DevOps and GitHub.
- A backend image proxy for tracker images. v1 shows placeholder links. See Frontend stack.
- Windows support. The gate runs on macOS and Linux only. See Testing.
- A security scan stage. v1 has no such stage and no setting for one.
- A project whose tracker scope and repo sit on different hosts, for example Azure DevOps work items with a GitHub repo. See Projects.
- Interrupt, pause, plain stop and feedback for an outside session. The farm offers Take over and nothing else. See Outside sessions.

Sources: [Dev decisions on the spec pull request](https://github.com/kurokeita/agents_farm/pull/33), [Map: agents_farm v1 spec](https://github.com/kurokeita/agents_farm/issues/1), [Frontend stack](https://github.com/kurokeita/agents_farm/issues/14), [How the factory itself is tested](https://github.com/kurokeita/agents_farm/issues/24)
