---
name: work-pipeline
description: "The AFK delivery pipeline around /mattpocock-skills:implement for one agents_farm GitHub issue: verify the issue against latest main, ask every question up front, implement, /simplify, optional security scan, N parallel /code-review high rounds with one fix commit per finding, the verify skill, draft PR with gh, detailed summary. Load it whenever the user asks to start implementing an issue, whether or not the message names /work-pipeline; typically `/mattpocock-skills:implement <issue> /work-pipeline <flags>`. Never start it when the user has not asked for implementation."
argument-hint: "[--new-worktree] [--rounds <n>] [--security-scan]"
---

# agents_farm work pipeline

Arguments: `$ARGUMENTS`

## Arguments

| Argument | Default | Effect |
| --- | --- | --- |
| `--new-worktree` | ask | Passed: stage 1 cuts a worktree instead of a branch in the current checkout. Absent: stage 0 asks. |
| `--rounds <n>` | `1` | Number of parallel review agents. `0` skips the stage. |
| `--security-scan` | off | Turns on the security scan stage. |

Read the parsed values back in one line. An optional stage whose flag is absent stays off: never ask whether to turn it on. Ask about an unknown argument in stage 0, never guess. The issue number comes from the user's message, usually its `/mattpocock-skills:implement` line.

## Standing consent

Invoking the pipeline is the user's consent, for this run only, to: claim the issue, cut the branch or worktree, commit without asking, push the branch, and create the PR as a **draft**. It stands in for the approval the `git-commit` skill asks before `gh pr create`, for that one draft PR. Nothing else is covered: publishing the PR, merging, closing the issue and any other external write wait for the user in the summary. The user answers stage 0 and then goes AFK, so after stage 0 run to the end without asking, and park anything that needs their decision for the summary.

## Commits

Every commit goes through the `git-commit` skill, in Conventional Commits, with no attribution lines. Brief every subagent with this too. Each commit is one small, revertible unit that leaves the tree green: one behavior, one cleanup, one fix or one finding. Never amend after the push.

## Stages

### 0. Verify against latest main, then ask everything at once

1. `git fetch origin`. Read the issue with its comments, its parent tracking issue and its blockers (`docs/agents/issue-tracker.md`). Read every section of `docs/spec.md` it cites: the spec wins over the ticket.
2. Check it against `origin/main`, not the local checkout, with `git show origin/main:<path>` and `git log origin/main --grep`. Is any of it already shipped? Decide by content, never by ancestry: PRs are squash-merged, so shipped work has a new SHA. Do the names and paths it mentions still exist? Is a blocker still open?
3. Ask in **one** AskUserQuestion call (up to 4 questions; put any rest in a second call right after, never later in the run):
   - Anything step 2 found, and any ambiguous criterion.
   - Branch: proposed `<feat|fix|chore>/<desc>` from `origin/main`, or the current branch when it already belongs to this issue. Without `--new-worktree`, also whether to cut a worktree.
   - Test seams for `/tdd`, only when the issue and the spec's Testing section leave them open.
   - With `--security-scan`: get the user to accept in words that the scan may take a while and use many tokens.
4. Keep the flags, the answers and the stages in a work-state list `<issue>-pipeline`, when a work-state tool is available. Update it as each stage ends.

### 1. Branch and claim

- New branch: `git checkout --no-track -b <name> origin/main`. Continuing: no git command.
- Worktree: `git worktree add -b <branch> .claude/worktrees/<issue> origin/main`, then EnterWorktree and `pnpm install`. Run every later stage from inside it, with its own data folder and ports.
- Claim before the first edit: `gh issue edit <issue> --add-assignee @me`.

### 2. Implement

Let `/mattpocock-skills:implement` do its work, with `/tdd` at the agreed seams. Only the user can invoke that skill: when they did not, implement the issue yourself with `/tdd` at the same seams. Settle each "Settle in this ticket" item and record it where `AGENTS.md` or the spec says. Skip implement's own closing `code-review` call: stage 5 replaces it. For UI work, compare with the prototype the issue names. Run `./gate.sh` before moving on.

### 3. /simplify

Dispatch one subagent to run `/simplify` on `origin/main...HEAD` and leave its changes uncommitted. Commit them yourself, one commit per independent cleanup, after the gate passes.

### 4. Security scan (`--security-scan`)

Run `/claude-security:scan` on this branch's changes from the main session: a subagent has no Workflow tool. Fix each confirmed finding in a commit of its own. Park unconfirmed or design-level findings.

### 5. Review rounds (`--rounds`)

1. Dispatch `<n>` subagents **in one message**. Each runs `/code-review high` on `origin/main...HEAD` in report-only mode: no edits, no commits. A brief carries only the issue summary, the diff range, the stage 0 answers and the project rules. Never pass /simplify or scan results, other findings or your own claims, which would anchor the reviewer. Write review outcomes to work state only after the last reviewer has reported.
2. Wait for every agent. Re-ping a stalled one with SendMessage. Never do a subagent's permission-denied work yourself.
3. Merge the reports: dedupe, and score each finding from 0 to 100 on confidence that it is real and in scope. Verify every finding scored 50 or higher against the code. It is in scope only when this branch changed that file.
4. Fix each finding scored 80 or higher, one commit per finding, rerunning the affected tests after each. Park the rest with score and reason. Run `./gate.sh` once at the end.

### 6. Verify

Run the `verify` skill from the main session. No flag turns this stage off: only a branch that changes nothing but docs or tests skips it. Fix each confirmed break this branch caused in a commit of its own, then rerun the case that broke and `./gate.sh`. Park a break that was there before, or that needs a design decision.

### 7. Push and draft PR

Push the branch. Write the body to a scratchpad file: what, why, how to test, `Closes #<issue>`, and what the tracking issue asks a PR to name (deleted or relaxed tests, fixture and CI changes, Unverified facts, visible differences from the prototype). Then `gh pr create --draft --base main --title "<subject>" --body-file <file>`. The title is only the Conventional Commits subject, with no issue reference. Read the PR back to confirm its draft state and title. This repository is public: no secrets, account data or home paths in the body.

### 8. Summary

Close the work-state list. Write the summary in plain language, under these headings:

- **What was built**: one line per commit (sha, message), grouped by stage.
- **Verification**: gate and tests run, what `verify` tried, and each break with its outcome.
- **Security scan**: findings, and the fix commit for each.
- **Review rounds**: every merged finding with its score, which agents raised it, and its outcome (fixed with sha, parked, or rejected with evidence).
- **Open, waiting for you**: parked findings, later questions, and the actions this run may not take.
- **PR**: the link.
