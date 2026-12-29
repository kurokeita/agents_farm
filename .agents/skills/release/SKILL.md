---
name: release
description: "Cut a release of agents_farm: propose the version and the release notes from the commits since the last tag, raise the version through a pull request, push the tag, watch the release workflow and publish the draft. Load it when the user asks to cut, tag or publish a release."
user-invocable: true
---

Three steps change something outside this machine: the merge of the version pull request, the push of the tag, and the publishing of the release. Ask the dev before each one, name exactly what it does, and wait for a yes. A yes covers that one step only.

1. **Read what is new.** `git fetch origin --tags`. The last release is `git describe --tags --abbrev=0 origin/main`. List the commits with `git log --first-parent --format='%h %s' <last tag>..origin/main`. With no commits, say so and stop. Check that the latest `gate` run on `main` passed (`gh run list --workflow gate --branch main --limit 1`). If it failed, say so and stop.

2. **Propose the version and the notes.** Ask for both in one question, and go on only when the dev accepts both.
   - Version: a `feat` since the last tag raises the minor number, anything else the patch number. A breaking change (`!` or `BREAKING CHANGE`) raises the major number from 1.0.0 on, and the minor number before that.
   - Notes: written for a user of the factory, not copied from the commit subjects. Read the pull request of a commit (`gh pr view <number>`) when its subject does not say what a user gets. Group by what changed for the user: new, fixed, changed. Leave out commits that a user cannot notice (`ci`, `test`, `chore`, `docs` of the repo itself, refactors). Keep the Install section of the last published release (`gh release view <last tag> --json body -q .body`) and its tone. Save the accepted notes to a file in the scratchpad.

3. **Raise the version.** In a worktree on `chore/release-v<version>` from `origin/main`: set `version` in `Cargo.toml`, then run `cargo update --workspace --offline` so that `Cargo.lock` follows. The diff is those two version lines and nothing else. Commit through the `git-commit` skill as `chore: release v<version>` and open the pull request. This pull request skips the `verify` skill. When its checks pass, ask, then squash merge it.

4. **Push the tag.** `git fetch origin`, then check that `git show origin/main:Cargo.toml` has the new version: the workflow fails on a tag that differs from it. Ask, then:

   ```sh
   git tag v<version> origin/main
   git push origin v<version>
   ```

5. **Watch the release workflow.** Find the run with `gh run list --workflow release --branch v<version> --limit 1 --json databaseId,status`, then run `gh run watch <id> --exit-status` in the background and wait for its notice. Do not poll.
   - It failed: show the failing job with `gh run view <id> --log-failed`, name the cause, and stop. Leave the tag and any draft as they are until the dev decides.
   - It passed: `gh release view v<version> --json isDraft,assets` must show a draft with five assets, the four archives and `SHA256SUMS`. Replace the generated notes with the accepted ones: `gh release edit v<version> --notes-file <file>`.

6. **Tell the dev that the release can be published**, with the link to the draft. Ask, then `gh release edit v<version> --draft=false`. Publishing starts the `homebrew` workflow: watch it the same way and report its result. If it fails on the missing secret `HOMEBREW_TAP_TOKEN`, say that the dev has to add it and run the job again.

7. Remove the worktree and branch of step 3 and the notes file. Report the version, the link to the release and the result of the `homebrew` run.
