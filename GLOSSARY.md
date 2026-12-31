# agents_farm

A single-user factory that watches tracker work items and runs Claude agents on them through a staged delivery pipeline.

## Language

### Work items

**Project**:
One tracker scope paired with one local clone of a repo, with the settings its runs start from. The farm view shows one project at a time.
_Avoid_: Repo, workspace, board (the board is a view of a project)

**Tracker**:
An external system that owns work items: Azure DevOps or GitHub.

**Work item**:
One unit of work owned by a tracker, whatever the tracker calls it. The factory never owns a work item; it only reads and updates it.
_Avoid_: Ticket, card, issue (except as a kind)

**Kind**:
The tracker's own type of a work item: Product Backlog Item, Bug, Task or Issue. A display attribute only; every kind follows the same rules.
_Avoid_: Type

**Tracker fact**:
Something the tracker reports about a work item: its state, tags or labels, assignee and linked pull requests.

**Triage tag**:
A tag or label that records a triage outcome on a work item, such as `ready-for-agent` or `ready-for-human`.

**Ownership**:
Whose work item it is, from the assignee: mine, unassigned or other. Ownership decides whether the factory may act on the item, never its local state.

**Hold**:
What a project has on a work item while it has an unfinished run or a worktree for it, or while a linked pull request of it, open or closed, is in the project's repo. The other projects on the same Tracker URL show the work item only when they hold it too.
_Avoid_: Lock, claim (the assignee write of a run start)

### State

**Local state**:
The factory's view of how far a work item has progressed. It is always derived from tracker facts and runs, never stored. One of the nine states below.
_Avoid_: Status, column, stage

**New**:
A work item with no evidence of progress and no triage tag that readies it. Untriaged work items, including those tagged `needs-triage`, are New.

**Needs-info**:
A work item whose triage tag says triage asked the reporter for more information and is waiting for the answer.

**Ready-for-agent**:
A work item whose triage tag says an agent can take it unattended.

**Ready-for-human**:
A work item whose triage tag says a human must do it.

**Triaging**:
A work item with a run in its triage stage.

**Working**:
A work item being implemented: it has a run past triage, or the tracker reports it in progress and it carries no ready tag and no `needs-info` tag.

**Drafted**:
A work item with an open pull request that is still a draft.

**Ready-for-merge**:
A work item whose open pull requests are all published.

**Done**:
A work item the tracker reports as completed.

**Hidden**:
A work item the tracker reports as removed, not planned or a duplicate, or whose triage tag is `wontfix`. It has no local state and does not appear on the farm.

**Flag**:
A fact about who is acting on a work item, shown on top of its local state: agent active, waiting on you, or no agent.

### Agents

**Run**:
The factory's record of one work item going through the pipeline. A run is a triage run, a working run, a rework run or a review run, and has many agents over time.
_Avoid_: Job, session, task

**Stage**:
One step of the pipeline, such as triage or implement. A stage is never a local state.

**Agent**:
One Claude process working one stage of a run. A stage may have several agents at once.
_Avoid_: Session, worker

**Stream log**:
The file that holds every raw line one agent printed. A transcript is read from it.

**Transcript**:
The ordered record of one agent's messages, tool calls and your feedback, as you read it in the detail pane. Each agent has one transcript.
_Avoid_: Log, history

**Claim**:
The factory assigning a work item to you when a run starts. The run remembers a claim it made, so the factory can release it.

**Paused**:
A run that has stopped at a stage and waits for you to resume it after your own pause, retry it after a failure, continue it after a restart, or stop it. A paused run keeps its claim.

**Waiting**:
A run that needs a farmhand while none is free: one that has not begun, or one that has started and needs its next agent. The started ones go first, then the oldest request.
_Avoid_: Queued, pending

**Rework run**:
A short run on a work item that already has a pull request, started by you to fix chosen findings or review threads, or to follow your instructions alone, on the same branch.

**Review thread**:
A comment thread on a pull request that the tracker reports as resolved or unresolved. The factory resolves only a thread that you started, when you post a review that found it fixed.
_Avoid_: Review comment

**Reviewer**:
An agent in the review stage. Reviewers work in parallel and alone, and never change the code. You on the tracker are "a reviewer on the pull request", spelled out.

**Finding**:
A defect that a reviewer or Prove reports in the changes it read. A finding is scored, then fixed or parked, or in a review run kept in the review draft.
_Avoid_: Issue, comment

**Parked**:
A finding the run did not fix, left for you with its score and reason.

**Browser skill**:
The skill a project names for its browser checks. An agent uses it to reach the running app and sign in.
_Avoid_: Login skill

**Clip**:
The video an agent records of the final browser check, kept with the run and posted on the pull request.
_Avoid_: Video, recording

**Prove**:
The stage that runs the change and tries to break it.
_Avoid_: Verify, which is the first stage

**Stage note**:
The text a project adds to one stage's prompt.
_Avoid_: Custom prompt, stage instructions, override

**Stage skill**:
The skill a project names in place of a stage's default one.

**Git identity**:
The git user name and email that a project sets for the commits its agents make. When it is empty, git decides.

**Outside session**:
A Claude session that you started outside the factory and that belongs to one work item. It is not a run and not an agent: it has no stages, no claim and no record of the factory's.
_Avoid_: Outside run

**Take over**:
Your command to stop an outside session and start a working run that continues its conversation. It is the one action the farm offers on an outside session.

### Reviewing pull requests

**Review run**:
A run that reviews one pull request of a Ready-for-merge work item and changes no code.

**Review draft**:
What a finished review run leaves for you to edit, then post or discard.
_Avoid_: Draft (that is a draft pull request)

**Thread checker**:
The agent of a review run that checks the open review threads against the reviewed commit, and drafts a reply for each that you started.

**Verdict**:
Your choice at Post review: Comment only, Approve or Request changes. The factory never proposes one.

**Review mark**:
What the factory's own review runs say about one pull request: not reviewed, reviewing, reviewed, or changed since review. A review that you did by hand in the tracker gives no mark.

**Asked mark**:
The mark on a pull request that asks you as a person to review it. A request to a team alone gives none.

### Farm

**Farm**:
The view of one project: its plots, its rest bed, its seed bag, its market and its warehouse. Every project has its own farm.
_Avoid_: Board, dashboard

**Plot**:
One place on a farm that holds the crop of one work item in progress or under review, or is empty. A plot keeps its place, and a farm always has at least one.
_Avoid_: Slot, cell, card

**Farmhand**:
An agent as the farm shows it, always with a hat. The farmhand limit is the most agents the whole factory runs at once.
_Avoid_: Worker, character

**Farmhand without a hat**:
An outside session as the farm shows it, on its work item's plot. It is no agent and does not count against the farmhand limit.

**Rest bed**:
Where a farm shows the farmhands that are free right now.

**Lane**:
A gap between plots on a farm. Farmhands walk only in the lanes and never across a plot.
_Avoid_: Path, road

**Seed bag**:
The panel of work items that are not yet in progress: New, Needs-info, Ready-for-human and Ready-for-agent.
_Avoid_: Backlog

**Market**:
The panel of Ready-for-merge work items that have no plot: another person's, and unassigned ones that the factory does not work on. Their pull requests wait there for a review. On the farm it is a stall beside the seed bag, and a work item under review leaves it for a plot until its review is posted or discarded.
_Avoid_: Review queue, review requests

**Warehouse**:
The list of a project's Done work items.

**Signboard**:
The view of Claude's usage and the machine's resources: five gauges on a signboard beside the warehouse, and behind a header button on the phone.
_Avoid_: Meters

**Plant**:
Your command to start a run on a work item from the seed bag.
_Avoid_: Drag, start

### Page

**Settings**:
The one pane for the factory-wide values and for the settings of the project on screen.
_Avoid_: Farmhands pane, project dialog (the two v1 surfaces that it replaces)

**Add project dialog**:
The dialog that adds a project, with only the fields a project cannot start without.
_Avoid_: Project dialog, which v1 used for the dialog that also edited

**Search**:
The list, opened with `/` or the phone's search button, that finds a work item, a project or a panel by text and goes there.
_Avoid_: Command palette, quick open

**Shortcut**:
A single key that opens a panel or the project switch, or refreshes.

**Key list**:
The dialog on `?` that names every key.

**Installed app**:
The page installed as a PWA on a phone or a desktop, where it opens with no browser bar.
_Avoid_: PWA

### Inbox

**Inbox entry**:
One thing that waits on you: a question, a notice or a proposed reply. An entry closes by its kind's own rule. You dismiss only a notice that just informs.
_Avoid_: Message, notification, alert

**Question**:
An inbox entry in which an agent asks you something and waits for the answer.

**Notice**:
An inbox entry in which the factory reports a condition, such as a paused run or a failed tracker login. A notice closes when the condition ends. A notice that just informs, such as a finished run, closes when you dismiss it.
_Avoid_: Warning

**Proposed reply**:
An inbox entry that holds a rework run's reply to a review thread. You edit it, then post or skip it.

**Push notification**:
What a subscribed device gets for a new inbox entry, also with the app closed. It stands next to the desktop notification: both name a delivery, not an inbox entry.

**Subscribed device**:
A browser that gets push notifications.

### Remote access

**The desk**:
Any request under `localhost` or `127.0.0.1`.

**Remote names**:
The `ts.net` names that the dev typed in Settings.

**Caller**:
Any request under a remote name. A remote caller is a trusted device under a remote name.
_Avoid_: Allow list, login (a caller is no longer a tailnet login on a list)

**The password**:
What a caller gives once per device to be let in.

**Trusted device**:
A browser that gave the right password, let in for 14 days from its last request.

**Desk only**:
An action that the factory refuses under a remote name.

**Remote access state**:
What the Remote access tab says about the way in while the switch is on. One of On, Log in needed, Waiting for approval, Reconnecting and State unknown, beside the states of a dead or missing `tailscaled`.

**Log in needed**:
The factory's `tailscaled` has no login that the tailnet takes. It covers a logout, a removed device and an expired key.
_Avoid_: Logged out, since the daemon's own "You are logged out" also shows when it only cannot reach the coordination server

**Waiting for approval**:
The Service is advertised and the tailnet has not approved the host.

**Reconnecting**:
The `tailscaled` holds its login and cannot reach the coordination server. It passes by itself.

### Host

**Daemon**:
The factory as it runs in the background under a unit of the system, started at login. A factory started by hand is the foreground factory.

**Config file**:
The file `config.toml` in the data folder that holds the host's own settings. The host creates it with the defaults at a start that finds none, and after that only the dev edits it.
_Avoid_: Env file, settings file (it is not Settings, the pane, whose values are in the database)

**Refused start**:
A start of the factory that it stops itself, with a worded reason, before it serves: the data folder is locked by another factory, `config.toml` cannot be used, or the port is taken. It is not a crash, and under the unit nothing starts the daemon again after it.
