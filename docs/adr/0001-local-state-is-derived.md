# Local state is derived, never stored

A work item's local state is a pure function of tracker facts (state, tags or labels, assignee, linked pull requests) plus the factory's runs, recomputed on every poll. The factory stores only what a tracker cannot know: its runs. We chose this so that a restart or a manual edit in the tracker never leaves anything to reconcile.

## Considered Options

- **Stored and synced:** the factory keeps its own state per work item and pushes changes to the tracker. Rejected because every manual tracker edit becomes a conflict, and the trackers stay in use by hand next to the factory.

## Consequences

- Every local state must be provable from tracker facts and runs. A state the trackers cannot express needs a new tracker fact (for example a tag), not a local column.
- When several rules match, the furthest progress wins, so a stale tag can never pull a work item backward.
- Who is acting on a work item is a flag on top of the state, not a state.
