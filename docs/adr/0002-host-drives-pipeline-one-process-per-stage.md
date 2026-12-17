# The host drives the pipeline, one Claude process per stage

The Rust host is the pipeline state machine. For each stage of a run it starts a fresh Claude process with its own session, and a stage that needs parallel work gets several processes at once. Stages hand off through the run's worktree and an outcome file each agent writes. We chose this so that every stage starts with a clean context, every agent streams live and can ask questions, and a failed stage can be resumed or redone on its own.

## Considered Options

- **One process per run:** one long session, with each stage fed as a new turn. Rejected because review stages would see the implementer's reasoning, and long runs hit context compaction.
- **One pipeline skill:** one process runs the whole pipeline and the host only watches. Rejected because stages would run as forked skills or subagents, whose transcript arrives late and which cannot ask questions.

## Consequences

- The host owns stage order and handoff. What a stage does inside its process, including any skill it invokes, is decided per stage.
- A stage must state its result in the outcome file. The host never parses prose.
- Agents that run in parallel within a stage share one worktree, so they must be read-only.
- Nothing carries over between stages except the worktree, the outcome file and queued feedback.
