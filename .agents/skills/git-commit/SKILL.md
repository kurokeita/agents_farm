---
name: git-commit
description: Use BEFORE running any write-side git or gh command (git commit, git commit --amend, git push --force / --tags, git reset --hard, git rebase, gh pr create, gh pr merge), and whenever the user asks to commit changes, write a commit message, or follow conventional commits. Provides the commit protocol (commit, then summarize; other gated commands still ask first) plus the Conventional Commits format used for the proposed message.
version: 2.0.0
---

# Git Commit

This skill sets the commit protocol AND specifies the commit-message format. Both are mandatory for every gated git/gh write operation.

## When to Use

Invoke this skill BEFORE calling Bash for any of:

- `git commit` (any form, including `-m`, `-am`, no-args, heredoc, chained via `&&`/`;`)
- `git commit --amend` (any form)
- `git push --force` / `git push -f` / `git push --force-with-lease`
- `git push --tags`
- `git reset --hard`
- `git rebase` (any form, interactive or non-interactive)
- `gh pr create`
- `gh pr merge`

Also invoke when the user asks to commit changes, write a commit message, or follow conventional commits.

The `permissions.ask` rule in `~/.claude/settings.json` surfaces a permission prompt for most of the commands other than `git commit`. This skill ensures that prompt arrives with a proper proposal already presented to the user.

## Pre-Commit Protocol (HARD RULE)

A new commit (`git commit -m`) runs without asking: commit, then give the summary and message (Steps 2 to 4). Every other gated command (`--amend`, force push, `--tags`, `reset --hard`, `rebase`, `gh pr create`, `gh pr merge`) gets its own approval every time (Step 5). Plan approval, prior "go ahead" signals, and earlier approvals do NOT carry over to those.

### Step 1: Sort the command

A new commit goes straight through Steps 2 to 4. Any other gated command does not run yet: the first attempt is your trigger, not your green light.

### Step 2: Emit a detailed technical summary

```bash
### Technical summary
- Scope: <files added/modified/deleted, one-line purpose each>
- Behavior change: <user-visible / API-visible effect, or "none" for pure refactors>
- Architecture/contract impact: <new exports, removed symbols, changed signatures, new dependencies, or "none">
- Tests: <what was added/updated, what was run, the result>
- Risk notes: <edge cases, deferred follow-ups, impact-analysis severity>
```

Fill every bullet. "None" is a valid answer; an omitted bullet is not.

### Step 3: Propose a commit message

Format per the Conventional Commits section below. No `Co-Authored-By: Claude` trailer. Imperative present tense, no trailing period in the subject. When a body is included, it explains the why.

**Match the message size to the change.** For small commits (single file, trivial scope, narrow type change, doc tweak, small revert, one-line config flip, renamed prop), propose a title-only message. No body, no bullets. The subject alone conveys intent and a body adds friction without value.

```bash
### Proposed commit message
<type>(<scope>): <imperative subject>
```

Reserve the full proposal format (body + bullets) for commits that touch multiple files, change behavior in subtle ways, or introduce risk worth flagging:

```bash
### Proposed commit message
<type>(<scope>): <imperative subject>

<body paragraph(s) explaining motivation and behavior change>

- bullet of notable change
- bullet of notable change
```

### Step 4: Commit, then report

For a new commit, do not ask. Commit with the message from Step 3 verbatim in a quoted heredoc (`-m "$(cat <<'EOF' ... EOF)"`). Never use `-F` or the editor, and never add a `Co-Authored-By` or "Generated with Claude Code" line. Then post Steps 2 and 3 as your chat message, using the exact headings and bullet labels above, with the commit's short SHA. Put the commit message in a code fence directly under its heading. If the user wants a different message, make a new commit or ask before amending (Step 5). No hook enforces these rules, so apply them yourself.

### Step 5: Ask before every other gated command

For `--amend`, force push, `--tags`, `reset --hard`, `rebase`, `gh pr create` and `gh pr merge`: post Steps 2 and 3 first, then ask through AskUserQuestion, and run the command only after an affirmative answer. If the user declines or asks to edit, update the proposal and ask again. The OS permission prompt may then surface for final confirmation.

## Multi-commit work

If you have several logical commits ready, make them one at a time and give a full summary and message for each. Do not fold several logical changes into one commit.

## Subagent delegation

If you dispatch a subagent whose work ends in a commit or another gated command, you (the orchestrator) run that command and give the summary. Instruct the subagent to stop before it and report back. A subagent that commits on its own initiative is a rule violation.

## Conventional Commits format

Format the proposed message per the [Conventional Commits](https://www.conventionalcommits.org/) specification.

### Structure

```
<type>(<scope>): <description>

[optional body]

[optional footer(s)]
```

### Types

- `feat`: a new feature
- `fix`: a bug fix
- `docs`: documentation only changes
- `style`: changes that do not affect the meaning of the code (white-space, formatting, missing semi-colons, etc.)
- `refactor`: a code change that neither fixes a bug nor adds a feature
- `perf`: a code change that improves performance
- `test`: adding missing tests or correcting existing tests
- `build`: changes that affect the build system or external dependencies
- `ci`: changes to CI configuration files and scripts
- `chore`: other changes that do not modify src or test files
- `revert`: reverts a previous commit

### Guidelines

- **Description**: imperative, present tense ("add", not "added" or "adds")
- **Case**: lower-case or sentence-case, no trailing period
- **Scope**: noun in parentheses describing a section of the codebase (e.g., `feat(auth): add login validation`)
- **Body**: explain the what and why, not the how
- **Footer**: reference issues (`Closes #123`) or breaking changes (`BREAKING CHANGE: ...`)
- **Breaking changes**: indicate with `!` after the type/scope OR a `BREAKING CHANGE:` footer

### Reference files

For detailed patterns and edge cases, see `references/conventional-commits.md`.
