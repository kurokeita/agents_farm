# Reading and writing a review on somebody else's pull request

Research for issue #153, read on 2026-12-29. It answers how `gh` and `az`, as the spec uses them, list the pull requests that wait for the dev's review, read the diff and the threads, and write a review. It also answers which writes notify people and which can be taken back.

## How to read this file

- The facts come from the official documentation, the local help output, GitHub's live public GraphQL schema (read through introspection) and the source of the installed `azure-devops` extension.
- The versions read were `gh` 2.108.0, `azure-cli` 2.90.0 and `azure-devops` extension 1.0.11. The Azure DevOps REST pages are those of version 7.1.
- No command wrote to a tracker, and none ran against a private organization.
- A fact that no source states is marked **Unverified** in place. The last section lists them all.
- Each source has a number in brackets. The Sources section holds the links.

## Short answer

| Operation | GitHub | Azure DevOps |
| --- | --- | --- |
| List: asked as a person | `gh search prs --state open` with the raw qualifier `user-review-requested:@me` | `az repos pr list --reviewer <me> --status active`, then keep entries where the dev's reviewer entry is not a group |
| List: asked as a team | Raw qualifier `team-review-requested:ORG/TEAM`, or `--review-requested=@me`, which also returns team requests | The same list call with the team's identity id as reviewer, or reviewer entries with `isContainer` true |
| List: not asked | `gh pr list --search "-author:@me"` per repository | `az repos pr list --status active` without `--reviewer`, minus the dev's own |
| Read the diff | `gh pr diff P`, or the REST files list | No CLI command and no unified diff in REST. Local `git diff`, or the iteration changes list plus file contents |
| Read threads | `gh api graphql`, field `reviewThreads` (the spec has it) | REST threads endpoint (the spec has it) |
| Comment on a line, seen at once | REST `POST .../pulls/P/comments` through `gh api` | REST `POST .../pullRequests/P/threads` with `threadContext` |
| Pending review that nobody sees | REST `POST .../pulls/P/reviews` without `event`. Submit later | Not found in any source. The host has to hold the draft itself |
| Approve | `gh pr review P --approve` | `az repos pr set-vote --id P --vote approve` |
| Request changes | `gh pr review P --request-changes -b "..."` | `--vote wait-for-author` or `--vote reject` |
| Take a verdict back | Dismiss the review (needs write access), or submit a newer review | `--vote reset` |

GitHub models a review as one object with a body, line comments and a verdict. Azure DevOps has no such object: comments are threads and the verdict is a separate vote on the reviewer entry.

## GitHub

### List the pull requests that wait for review

The search qualifiers [1]:

- `review-requested:USERNAME` matches pull requests where that person is asked for review. If the person is on a team that is asked, the requests for that team appear too.
- `user-review-requested:@me` matches pull requests that the dev was asked directly to review.
- `team-review-requested:TEAMNAME` matches pull requests with a review request for that team, written as `org/team`.
- A requested reviewer leaves the results after they review. The REST review requests page says the same: after a requested reviewer submits a review, they are no longer a requested reviewer [2].
- `draft:false` matches pull requests that are ready for review. `review:none`, `review:required`, `review:approved` and `review:changes_requested` filter on review status. `reviewed-by:USERNAME` finds what a person has reviewed.

The commands [3]:

- `gh search prs --review-requested=@me --state=open` is an example in the help text. The flag is described as "Filter on user or team requested to review". It maps to `review-requested:`, so it mixes direct requests and team requests.
- `gh search prs` takes raw qualifiers as separate arguments, so `gh search prs --state open user-review-requested:@me` and `gh search prs --state open team-review-requested:ORG/TEAM` separate the two.
- `gh search prs` crosses repositories. `--repo OWNER/REPO` and `--owner` narrow it. Its JSON fields do not include review data: `assignees, author, authorAssociation, body, closedAt, commentsCount, createdAt, id, isDraft, isLocked, isPullRequest, labels, number, repository, state, title, updatedAt, url`.
- `gh pr list -R OWNER/REPO --search "<query>"` takes the same search syntax for one repository, and its JSON fields include `reviewRequests`, `latestReviews`, `reviewDecision`, `isDraft`, `author` and `headRefOid`.
- Not asked at all: `gh pr list --search "-author:@me"`, optionally with `draft:false`.

**Unverified:** that `@me` works inside the raw qualifiers `user-review-requested:` and `review-requested:` when passed through `gh search prs` as an argument. The docs show `user-review-requested:@me` for the web search, and the help shows `@me` only for the flag.

**Unverified:** that the default limit of 30 and the search API's rate limit are enough for a poll. `--limit` raises the count.

### Read the diff

- `gh pr diff P` prints the unified diff. `--patch` prints patch format, `--name-only` prints file names, `--exclude` drops files by glob, and `--color never` keeps escape codes out [3].
- REST `GET /repos/{owner}/{repo}/pulls/{pull_number}` returns the diff with the media type `application/vnd.github.diff` [4].
- REST `GET /repos/{owner}/{repo}/pulls/{pull_number}/files` returns `filename`, `status`, `patch` and `previous_filename` per file, at most 3000 files, 100 per page [4].

**Unverified:** the size limit of the diff media type. The page read states none.

### Read the reviews and the threads

- Threads: `gh api graphql`, field `reviewThreads` of the pull request. Each thread has `path`, `line`, `startLine`, `diffSide`, `isResolved`, `isOutdated`, `subjectType`, `viewerCanReply`, `viewerCanResolve` and `comments` [5]. The spec already reads `isResolved` this way.
- Reviews: `gh pr view P --json reviews,latestReviews,reviewRequests,reviewDecision` [3]. In GraphQL, `latestReviews` is the latest review per user that is not pending, and `viewerLatestReview` is the dev's own latest review [5].
- Review states are `PENDING`, `COMMENTED`, `APPROVED`, `CHANGES_REQUESTED` and `DISMISSED` [5].
- REST `GET .../pulls/P/reviews` lists reviews in chronological order, and `GET .../pulls/P/reviews/R/comments` lists the comments of one review [6].

### Write a comment on a line, seen at once

REST `POST /repos/{owner}/{repo}/pulls/{pull_number}/comments` through `gh api` [7]:

- Required: `body`, `commit_id` (the head commit, `headRefOid`) and `path`.
- `line` is required unless `subject_type` is `file`. `side` is `LEFT` or `RIGHT`. `start_line` and `start_side` make a comment that spans lines.
- `position` is closing down. The docs say to use `line`.
- `in_reply_to` makes a reply. The spec already replies with the GraphQL mutation `addPullRequestReviewThreadReply`.
- The page says: "This endpoint triggers notifications." It also warns of secondary rate limiting when content is created too quickly.

`gh pr comment P --body "..."` writes a comment on the conversation, not on a line. `gh pr review` has no flag for a line [3].

**Unverified:** that this endpoint publishes the comment at once and never adds it to a pending review, and what it answers when the dev already has a pending review on the pull request. The page read does not say.

### Write a pending review

A pending review exists only on GitHub. "Before you submit your review, your line comments are pending and only visible to you." [8]

1. Create: REST `POST /repos/{owner}/{repo}/pulls/{pull_number}/reviews` with `commit_id`, an optional `body` and a `comments` array, and without `event`. "By leaving this blank, you set the review action state to `PENDING`." Each comment needs `path` and `body`, and takes `line`, `side`, `start_line` and `start_side` [6].
2. Add a thread later: GraphQL `addPullRequestReviewThread`, described as "Adds a new thread to a pending Pull Request Review." Its input takes `pullRequestReviewId` or `pullRequestId`, `path`, `body`, `line`, `side`, `startLine`, `startSide` and `subjectType` [5].
3. Change it: `PUT .../reviews/R` changes the body. `PATCH /repos/{owner}/{repo}/pulls/comments/{comment_id}` changes a comment, and `DELETE` on the same path removes one [6] [7].
4. Submit: REST `POST .../reviews/R/events` with `event` set to `APPROVE`, `REQUEST_CHANGES` or `COMMENT` and an optional `body`. Without `event` the API answers 422. GraphQL has `submitPullRequestReview` for the same [5] [6].
5. Discard: REST `DELETE .../reviews/R`. "Submitted reviews cannot be deleted." GraphQL has `deletePullRequestReview` [5] [6].

`gh pr review` cannot make a pending review: it always submits with `--approve`, `--request-changes` or `--comment` [3].

**Unverified:** that a user can hold only one pending review per pull request, and that `addPullRequestReviewThread` with only `pullRequestId` starts a pending review when none exists. Both are widely reported and no page read states them.

**Unverified:** that creating a pending review notifies nobody. The create endpoint carries the sentence "This endpoint triggers notifications" without a word on the pending case. The statement that pending comments are visible only to the author suggests that nobody is notified.

### Approve, request changes, or comment as a review

- `gh pr review P --approve`, `gh pr review P --request-changes --body "..."` and `gh pr review P --comment --body "..."` [3].
- The same in one call with line comments: REST `POST .../reviews` with `event` and `comments`. `body` is required for `REQUEST_CHANGES` and `COMMENT` [6].
- "Pull request authors cannot approve their own pull requests." [8]
- "The Request changes option is purely informational and will not prevent merging unless" a ruleset or a branch protection rule requires reviews [8].
- A review can be made on behalf of teams: the review has the field `onBehalfOf` [5].

**Unverified:** how `onBehalfOf` gets its value. No input of a review mutation sets it, so GitHub seems to derive it from the open team requests.

### Which writes notify

| Write | What the source says |
| --- | --- |
| Create a review with an event | "This endpoint triggers notifications." [6] |
| Create a line comment or a reply | "This endpoint triggers notifications." [7] |
| Submit a pending review | The submit endpoint has no such sentence [6]. **Unverified**, but it publishes the same content as the row above |
| Dismiss a review | Not stated. The dismissal message "will be added to the pull request conversation" [9] |
| Request or re-request a reviewer | "This endpoint triggers notifications." [2] |
| Delete a pending review, edit or delete a comment | Not stated. **Unverified** |

Who receives them: by default a user gets notifications for a conversation when they watch the repository, opened the pull request, were assigned, commented, were mentioned alone or as a team, or changed the state of the thread [10].

**Unverified:** that the dev gets no notification for their own review. The page read does not cover a user's own activity.

### Which writes can be taken back

| Write | Taken back with | Limit |
| --- | --- | --- |
| Pending review | `DELETE .../reviews/R` [6] | Only before it is submitted |
| Line comment or reply | `DELETE /repos/{owner}/{repo}/pulls/comments/{comment_id}`, or edit it with `PATCH` [7] | A notification that was sent stays sent |
| Conversation comment | `gh pr comment P --delete-last --yes`, or `--edit-last` [3] | Only the dev's last comment |
| Submitted review body | `PUT .../reviews/R` changes the text [6] | The review stays |
| Approval or change request | `PUT .../reviews/R/dismissals` with a required `message` [6], or a newer review, since `latestReviews` holds the latest per user [5] | See below |

- A submitted review cannot be deleted [6].
- "Dismissing a review changes the status of the review to a review comment", and the required message goes into the conversation [9].
- "Repository administrators or people with write access can dismiss a review." On a protected branch the caller must be an administrator or on the list of people allowed to dismiss [6] [9].

**Unverified:** that a reviewer without write access can dismiss their own review. If not, the only way back from an approval is a newer review, for example `gh pr review P --comment`. Whether a later `COMMENTED` review cancels an earlier approval for the merge rules is also not stated.

## Azure DevOps

### List the pull requests that wait for review

`az repos pr list` takes `--reviewer`, `--creator`, `--status {abandoned, active, all, completed}`, `--project`, `--repository`, `--top` and `--skip` [11]. In the extension source [12]:

- The command builds a `GitPullRequestSearchCriteria` with `reviewer_id` and `creator_id`. Without a repository it calls the project-wide endpoint, with one it calls the repository endpoint.
- `--reviewer` goes through `resolve_identity_as_id`. A UUID passes through unchanged. The literal `me` becomes the id of the logged-in user. Anything else is looked up as a display name, an email address or an alias.

The REST endpoint is `GET {organization}/{project}/_apis/git/pullrequests` [13]:

- `searchCriteria.reviewerId`: "If set, search for pull requests that have this identity as a reviewer."
- `searchCriteria.status` defaults to active. `searchCriteria.creatorId` filters on the author.
- There is no criterion for draft state or for the vote. The host filters on the fields of the answer.

Each pull request in the answer has `isDraft`, `createdBy` and `reviewers` [13]. Each reviewer entry has:

- `vote`: 10 approved, 5 approved with suggestions, 0 no vote, -5 waiting for author, -10 rejected.
- `isRequired`, `hasDeclined` and `isFlagged`.
- `isContainer`, true for a group or a team. The field is marked deprecated in favor of the descriptor, but the sample answer still shows it on a team entry.
- `votedFor`: "Groups and teams can be reviewers on pull requests but can not vote directly. When a member of the group or team votes, that vote is rolled up into the group or team vote."

So the three cases are:

- **As a person:** the dev's own entry is in `reviewers` and its `vote` is 0. `az repos pr list --reviewer me --status active --detect false`, then filter out drafts and the dev's own pull requests.
- **As a team:** an entry with `isContainer` true for a team the dev belongs to, and no entry of the dev with a vote. Asking with the team's id as `--reviewer` lists them.
- **Not asked:** `az repos pr list --status active` without `--reviewer`, minus the two sets above and minus `createdBy` the dev.

**Unverified:** that `searchCriteria.reviewerId` with the dev's own id also returns pull requests where only a team of the dev is a reviewer. The description says only "this identity". If it does not, the host needs the ids of the dev's teams and one call per team.

**Unverified:** that `--reviewer` resolves a team by its display name. The help says "this user", and the docs say the value can be a display name or an email address [14]. A UUID avoids the lookup.

**Unverified:** the default page size when `--top` is not passed.

### Read the diff

Azure DevOps has no `az repos pr diff`, and no REST call that returns a unified diff of a pull request. The pieces are:

- `GET .../pullRequests/{pullRequestId}/iterations/{iterationId}/changes` lists the changed files of an iteration: `changeTrackingId`, `changeType`, `item` with the path and object id, and `originalPath`. `$compareTo` defaults to 0, the common commit of the source and target branches. `$top` defaults to 100 and stops at 2000, and `nextSkip` and `nextTop` page through [15].
- Iteration 1 is the head of the source branch when the pull request was created. Each push to the source branch makes a new iteration [15].
- The pull request holds `sourceRefName`, `targetRefName`, `lastMergeSourceCommit` and `lastMergeTargetCommit` [13]. With them a local clone can run `git diff <target commit>...<source commit>` after a fetch. This is the simplest way, and the factory already holds clones.
- `az repos pr checkout --id P` checks out the source branch locally [14].

**Unverified:** that Azure DevOps serves `refs/pull/{id}/merge`, and the `az devops invoke` resource names for iterations and their changes. The extension's client reaches the changes list by the location id `4216bdcf-b6b1-4d59-8b82-c34cc183fc8b` [12].

### Read the threads

The spec already reads the pull request threads endpoint and its `status` field. For a review, the fields that matter are [16]:

- `threadContext`: `filePath` plus `leftFileStart`, `leftFileEnd`, `rightFileStart` and `rightFileEnd`. Each position has `line`, which starts at 1, and `offset`, which starts at 0.
- `pullRequestThreadContext`: `iterationContext` with `firstComparingIteration` and `secondComparingIteration`, `changeTrackingId`, and `trackingCriteria` when the server moved the thread to a later iteration.
- `status`: `unknown`, `active`, `fixed`, `wontFix`, `closed`, `byDesign` or `pending`.
- `isDeleted` on the thread, "which happens when all comments are deleted", and `isDeleted` on a comment, "soft-deleted".
- A comment's `commentType` is `text`, `codeChange` or `system`, so system messages share the list with human comments.

### Write a comment on a line

REST `POST {organization}/{project}/_apis/git/repositories/{repositoryId}/pullRequests/{pullRequestId}/threads` [16]. The documented example for a line of a file:

```json
{
  "comments": [{ "parentCommentId": 0, "content": "...", "commentType": 1 }],
  "status": 1,
  "threadContext": {
    "filePath": "/new_feature.cpp",
    "rightFileStart": { "line": 5, "offset": 1 },
    "rightFileEnd": { "line": 5, "offset": 13 }
  },
  "pullRequestThreadContext": {
    "changeTrackingId": 1,
    "iterationContext": { "firstComparingIteration": 1, "secondComparingIteration": 2 }
  }
}
```

- Without `threadContext` the thread is a comment on the whole pull request.
- `changeTrackingId` "can be found by looking at the iteration's changes list. Must be set for pull requests with iteration support." So a line comment needs the changes list first.
- `leftFile*` positions comment on the old side of the diff, `rightFile*` on the new side.
- The `az repos pr` group has no command for threads: its commands are `checkout`, `create`, `list`, `set-vote`, `show` and `update`, with the subgroups `policy`, `reviewer` and `work-item` [11]. The call goes through `az devops invoke`, as the reply in the spec does.

**Unverified:** the `az devops invoke` resource name for creating a thread. The spec uses `pullRequestThreadComments` for replies. The extension's client reaches threads by the location id `ab6e2e5d-a0b7-4153-b64a-a4efe0d49449` [12].

**Unverified:** what the server does with a line comment that lacks `pullRequestThreadContext`, or that names an offset past the end of the line.

### A pending review

No source read shows a way to hold comments back on Azure DevOps:

- The review guide tells a reviewer to type the comment and choose **Comment**. It names no draft, no pending state and no submit step [17].
- The thread status `pending` is a public status. The guide defines it as "The issue in this comment is under review and awaits something else." It does not hide the thread [17].
- The REST reference has no review object and no publish call. A thread has a `publishedDate` from its creation [16].

So on Azure DevOps the host has to keep the draft review in its own store and write every thread and the vote when the dev submits. Doing the same on GitHub would give both trackers one behavior. The GitHub pending review is then an optional extra, with the cost that it is tied to one user and one pull request.

**Unverified:** that Azure DevOps has no draft comment feature at all. The absence was read from three pages, not from a statement.

### Vote

`az repos pr set-vote --id P --vote {approve, approve-with-suggestions, reject, reset, wait-for-author}` [11]. In the extension source [12]:

- The values map to 10, 5, -10, 0 and -5.
- The command reads the pull request, then sends `PUT .../pullRequests/P/reviewers/{id of the logged-in user}` with the vote. It always votes as the logged-in user.
- That endpoint is described as "Add a reviewer to a pull request or cast a vote" [18]. So a vote by somebody who is not yet a reviewer adds them as one.

What the votes mean [17]:

- **Approve** and **Approve with suggestions** are votes and do not complete the pull request.
- **Wait for author** asks the author to look at the comments. "If a required reviewer sets this option, the vote blocks PR approval."
- **Reject** says the changes are not acceptable. The guide asks for a comment with the reason. From a required reviewer it also blocks.
- **Reset feedback** "Clears your vote. The absence of a vote doesn't prevent a PR from being completed."

The closest match to GitHub's request for changes is `wait-for-author`. `reject` is stronger. Neither carries a text, so the reason goes into a thread.

A team's vote is not set directly. A member's vote rolls up into the team's entry, and the member's entry lists the team in `votedFor` [13].

`PATCH .../reviewers/{reviewerId}` changes only `isFlagged` and `hasDeclined` [19]. The CLI has no command for declining a review.

**Unverified:** that an author can or cannot vote on their own pull request, that a vote is accepted on a draft pull request, and whether a new push resets votes. The last one depends on a branch policy.

### Which writes notify

The default subscriptions for Git [20]:

| Subscription | Who it notifies, in the words of the docs |
| --- | --- |
| Pull request reviewers added or removed | "Notifies you when you or another user gets added or removed from a pull request that you created." |
| Pull request changes | "Notifies you when changes are made to a pull request you created, or changes are made to a pull request for which you're assigned as a reviewer." |
| Comment added to pull request | "Notifies you about comments added to a pull request that you created, or a discussion you're involved in." |
| Pull request completion failures | "Notifies you when a pull request you created fails to complete." |

- A new thread or a reply notifies the author, and the people already in that discussion.
- A first vote by somebody who was not a reviewer adds a reviewer, which notifies the author.
- Each user and each team can turn these subscriptions off, so the list is a default and not a guarantee.

**Unverified:** that a vote counts as a "change" of the pull request and so notifies the author and the other reviewers, that the person who made the change gets no notification, and that deleting or editing a comment or resetting a vote notifies anybody.

### Which writes can be taken back

| Write | Taken back with | Limit |
| --- | --- | --- |
| Vote | `az repos pr set-vote --id P --vote reset` [11] | The dev stays in the reviewer list |
| Reviewer entry that the vote added | `az repos pr reviewer remove --id P --reviewers <me>` [11] | Reviewers that a branch policy requires cannot be removed [17] |
| Comment | `DELETE .../threads/{threadId}/comments/{commentId}` [21], or edit its content | The delete is soft: the comment keeps its place with `isDeleted` true [16] |
| Thread | Delete all its comments. The thread then has `isDeleted` true [16] | There is no call that deletes a thread |
| Thread status | `PATCH` on the thread with a new `status` (`update_thread` in the extension's client [12]) | None stated |

**Unverified:** that only the author of a comment can delete it, and what the web page shows in place of a deleted comment. The delete page states no rule.

## What this means for the map

- Listing needs no new mechanism on either tracker: one search per GitHub host and one list call per Azure DevOps project, both through commands the spec already allows.
- The two trackers disagree on the shape of a review. A design that holds the draft in the host and publishes it in one step fits both. On GitHub the publish is one REST call with `event` and `comments`. On Azure DevOps it is one thread per comment and then the vote, which is not atomic: a failure in the middle leaves some threads written.
- Every publish notifies people, and a sent notification cannot be recalled on either tracker. Only GitHub's pending review and the host's own draft are silent.
- The verdict is reversible on Azure DevOps (`reset`) and only partly on GitHub (dismiss needs write access, and leaves a message).
- The Azure DevOps diff should come from the local clone. The REST route needs the iteration list, the changes list and one content call per file.

## Unverified facts

GitHub:

1. `@me` inside the raw qualifiers `user-review-requested:` and `review-requested:` through `gh search prs`.
2. The default limit of 30 and the search rate limit against a poll.
3. The size limit of the diff media type.
4. That the single line comment endpoint publishes at once, and its answer while the dev holds a pending review.
5. One pending review per user and pull request, and that `addPullRequestReviewThread` with only `pullRequestId` starts one.
6. That a pending review notifies nobody.
7. How `onBehalfOf` gets its value.
8. That submitting a pending review notifies, and that deleting a pending review or editing or deleting a comment does not.
9. That the dev gets no notification for their own review.
10. That a reviewer without write access can dismiss their own review, and that a later comment review cancels an earlier approval.

Azure DevOps:

 1. That `searchCriteria.reviewerId` with the dev's id returns pull requests where only the dev's team is a reviewer.
 2. That `--reviewer` resolves a team by display name.
 3. The default page size of `az repos pr list` without `--top`.
 4. That `refs/pull/{id}/merge` exists, and the `az devops invoke` resource names for iterations, iteration changes, threads and reviewers.
 5. The server's answer to a line comment without `pullRequestThreadContext` or with a bad offset.
 6. That there is no draft comment feature at all.
 7. Voting on one's own pull request, voting on a draft, and vote reset on a new push.
 8. That a vote notifies as a pull request change, that the initiator is skipped, and that a delete, an edit or a vote reset notifies nobody.
 9. Who may delete a comment, and what the page shows for a deleted one.

Each of these can become a live-suite case on the standing draft pull requests that the suite already uses, except 11, 12 and 17, which need a second account or a team.

## Sources

1. GitHub Docs, Searching issues and pull requests: <https://docs.github.com/en/search-github/searching-on-github/searching-issues-and-pull-requests>
2. GitHub REST, Review requests: <https://docs.github.com/en/rest/pulls/review-requests>
3. Local help of `gh` 2.108.0: `gh search prs --help`, `gh pr list --help`, `gh pr view --help`, `gh pr diff --help`, `gh pr review --help`, `gh pr comment --help`
4. GitHub REST, Pull requests: <https://docs.github.com/en/rest/pulls/pulls>
5. GitHub's public GraphQL schema, read by introspection through `gh api graphql` on 2026-12-29: the types `PullRequest`, `PullRequestReview`, `PullRequestReviewThread`, `ReviewRequest`, the enums `PullRequestReviewEvent`, `PullRequestReviewState` and `DiffSide`, and the inputs of `addPullRequestReview`, `addPullRequestReviewThread`, `submitPullRequestReview`, `deletePullRequestReview`, `dismissPullRequestReview` and `updatePullRequestReview`
6. GitHub REST, Pull request reviews: <https://docs.github.com/en/rest/pulls/reviews>
7. GitHub REST, Pull request review comments: <https://docs.github.com/en/rest/pulls/comments>
8. GitHub Docs, Reviewing proposed changes in a pull request: <https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/reviewing-changes-in-pull-requests/reviewing-proposed-changes-in-a-pull-request>
9. GitHub Docs, Dismissing a pull request review: <https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/reviewing-changes-in-pull-requests/dismissing-a-pull-request-review>
10. GitHub Docs, About notifications: <https://docs.github.com/en/subscriptions-and-notifications/concepts/about-notifications>
11. Local help of `azure-cli` 2.90.0 with `azure-devops` 1.0.11: `az repos pr --help`, `az repos pr list --help`, `az repos pr set-vote --help`, `az repos pr reviewer --help`, `az repos pr reviewer add --help`, `az repos pr reviewer remove --help`
12. Source of the installed `azure-devops` extension 1.0.11: `azext_devops/dev/repos/pull_request.py` (`list_pull_requests`, `vote_pull_request`, `_convert_vote_to_int`), `azext_devops/dev/common/identities.py` (`resolve_identity_as_id`, `resolve_identity`) and `azext_devops/devops_sdk/v5_0/git/git_client_base.py`. Upstream: <https://github.com/Azure/azure-devops-cli-extension>
13. Azure DevOps REST 7.1, Pull Requests, Get Pull Requests By Project: <https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-requests/get-pull-requests-by-project?view=azure-devops-rest-7.1>
14. Microsoft Learn, View, filter, and open pull requests: <https://learn.microsoft.com/en-us/azure/devops/repos/git/view-pull-requests?view=azure-devops>
15. Azure DevOps REST 7.1, Pull Request Iteration Changes, Get: <https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-iteration-changes/get?view=azure-devops-rest-7.1>
16. Azure DevOps REST 7.1, Pull Request Threads, Create: <https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-threads/create?view=azure-devops-rest-7.1>
17. Microsoft Learn, Review and comment on pull requests: <https://learn.microsoft.com/en-us/azure/devops/repos/git/review-pull-requests?view=azure-devops>
18. Azure DevOps REST 7.1, Pull Request Reviewers, Create Pull Request Reviewer: <https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-reviewers/create-pull-request-reviewer?view=azure-devops-rest-7.1>
19. Azure DevOps REST 7.1, Pull Request Reviewers, Update Pull Request Reviewer: <https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-reviewers/update-pull-request-reviewer?view=azure-devops-rest-7.1>
20. Microsoft Learn, Default and supported notifications: <https://learn.microsoft.com/en-us/azure/devops/organizations/notifications/oob-built-in-notifications?view=azure-devops>
21. Azure DevOps REST 7.1, Pull Request Thread Comments, Delete: <https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-thread-comments/delete?view=azure-devops-rest-7.1>
