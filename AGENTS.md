# agents_farm

A single-user, localhost Rust factory that polls Azure DevOps and GitHub work items, shows them on a per-project board, and runs Claude agents through a staged delivery pipeline.

The project is in its planning phase. The plan lives in the wayfinder map: the GitHub issue labeled `wayfinder:map` in this repo.

## Agent skills

### Issue tracker

Issues live in GitHub Issues on kurokeita/agents_farm, through the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

The five default triage labels, unchanged. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

## Agent setup

- `.agents/` is the source of truth for skills, agents and commands. `.agents/hooks/agent-setup.sh` symlinks them into `.claude/` at session start; the symlinks are not committed.
- Commit only through the `git-commit` skill in `.agents/skills/git-commit`. Never add attribution lines to a commit or pull request.
