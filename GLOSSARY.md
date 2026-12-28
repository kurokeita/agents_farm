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
The factory's record of one work item going through the pipeline. A run has many agents over time.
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
A comment thread on a pull request that the tracker reports as resolved or unresolved. The factory reads review threads and never resolves one.
_Avoid_: Review comment

**Reviewer**:
An agent in the review stage. Reviewers work in parallel and alone, and never change the code.

**Finding**:
A defect a reviewer reports in the run's changes. A finding is scored, then fixed or parked.
_Avoid_: Issue, comment

**Parked**:
A finding the run did not fix, left for you with its score and reason.

**Browser skill**:
The skill a project names for its browser checks. An agent uses it to reach the running app and sign in.
_Avoid_: Login skill

**Clip**:
The video an agent records of the final browser check, kept with the run and posted on the pull request.
_Avoid_: Video, recording

### Farm

**Farm**:
The view of one project: its plots, its rest bed, its seed bag and its warehouse. Every project has its own farm.
_Avoid_: Board, dashboard

**Plot**:
One place on a farm that holds the crop of one work item in progress, or is empty. A plot keeps its place, and a farm always has at least one.
_Avoid_: Slot, cell, card

**Farmhand**:
An agent as the farm shows it. The farmhand limit is the most agents the whole factory runs at once.
_Avoid_: Worker, character

**Rest bed**:
Where a farm shows the farmhands that are free right now.

**Lane**:
A gap between plots on a farm. Farmhands walk only in the lanes and never across a plot.
_Avoid_: Path, road

**Seed bag**:
The panel of work items that are not yet in progress: New, Needs-info, Ready-for-human and Ready-for-agent.
_Avoid_: Backlog

**Warehouse**:
The list of a project's Done work items.

**Plant**:
Your command to start a run on a work item from the seed bag.
_Avoid_: Drag, start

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
