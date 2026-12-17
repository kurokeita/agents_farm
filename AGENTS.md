# agents_farm

A single-user, localhost Rust factory that polls Azure DevOps and GitHub work items, shows them on a per-project board, and runs Claude agents through a staged delivery pipeline.

The project is in its planning phase. The plan lives in the wayfinder map: the GitHub issue labeled `wayfinder:map` in this repo.

## Agent setup

- `.agents/` is the source of truth for skills, agents and commands. `.agents/hooks/agent-setup.sh` symlinks them into `.claude/` at session start; the symlinks are not committed.
- Commit only through the `git-commit` skill in `.agents/skills/git-commit`. Never add attribution lines to a commit or pull request.
