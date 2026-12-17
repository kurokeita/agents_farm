# Tracker facts: what `az` and `gh` allow

Research date: 2026-12-17. Scope: a single-user localhost tool that polls work
items from Azure DevOps (Scrum process) and GitHub, claims them, moves their
state, and derives a board from state, tags or labels, and linked pull requests.

## How to read this file

- Sources are official Microsoft Learn and GitHub Docs pages plus local `--help`
  output. Tool versions on the research machine: `azure-cli` 2.90.0 with the
  `azure-devops` extension 1.0.11, and `gh` 2.106.1.
- No live tracker data was queried or changed. Nothing here was confirmed by
  running a command against a real organization or repository.
- Each claim carries a source tag such as `[S3]` (see Sources) or `[help]`
  (local help output of the named command), or `[ext]` (the Python source of
  the installed `azure-devops` extension 1.0.11, read but not run).
- **UNVERIFIED** marks a claim that no source read for this file states. Treat
  each one as a test to run before the spec depends on it. They are collected
  in "Unverified items" near the end.

## Short answers

1. Azure DevOps has real workflow states with categories. GitHub issues have
   only open and closed, so any "in progress" signal on GitHub must come from a
   label, an assignee, or a linked pull request.
2. Both trackers can be listed, claimed, relabeled, and moved with the CLIs
   alone. Neither CLI offers an atomic claim. Azure DevOps offers optimistic
   concurrency through the REST API (`test /rev`). GitHub offers none.
3. Polling is cheap on both at a 30 to 60 second interval for one user.
4. Cheaper-than-polling options that work without a public endpoint:
   - Azure DevOps: a changed-since WIQL filter, or the reporting revisions API
     with a continuation token. Service hook webhooks cannot target localhost.
   - GitHub: the `since` parameter plus ETag conditional requests (a 304 is
     free). `gh event listen` pushes pull request events to a local process,
     but it is a preview, covers pull requests only, and needs an enabled
     account.

---

## Azure DevOps (Scrum process)

### States and state categories

Default Scrum states:

| Work item type | States (default) | Source |
| --- | --- | --- |
| Product Backlog Item | New, Approved, Committed, Done, Removed | [S1] [S2] |
| Bug | New, Approved, Committed, Done, Removed | [S1] [S2] |
| Task | To Do, In Progress, Done, Removed | To Do, Done, Removed: [S2]. In Progress: **UNVERIFIED** (three pages show the Task workflow only as an image [S1] [S2] [S39]) |

State categories and the default Scrum mapping [S2]:

| Category | Scrum states | Board behavior |
| --- | --- | --- |
| Proposed | New, Approved, To Do (Task) | First board column; on the backlog |
| In Progress | Committed | Middle board columns |
| Resolved | none by default | Behaves like In Progress in many tools |
| Completed | Done | Last board column; off the backlog |
| Removed | Removed | Hidden from backlog and board |

Notes:

- Task "In Progress" mapping to the In Progress category is **UNVERIFIED** for
  the same reason as above.
- The REST API spells categories without spaces. The documented sample shows
  `Proposed`, `InProgress`, `Resolved`, `Completed` [S4]. The spelling of the
  removed category in API output is **UNVERIFIED**.
- Moving into an In Progress state sets Activated By and Activated Date. Moving
  backward clears them. These are system fields; do not write them [S2].

### Legal transitions

- In an inherited process the default workflow defines "forward and backward
  transitions between each state" [S3]. The Scrum guidance says most types
  "support both forward and backward transitions" [S1].
- A custom state gets bidirectional transitions to and from all existing
  states automatically [S3].
- Practical reading: any state to any state is normally allowed. This is an
  inference from the two points above, not a quoted guarantee.
- A process can still block a move. The Scrum page lists "Workflow rules or
  process customization limit transitions" as a cause of failed state changes,
  and required-field rules can block a save [S1].
- The rule that blocks a move: condition "A work item state moved from ..."
  with action "Restrict the transition to state ...". On the cloud service a
  rule can also restrict transitions by group membership ("Current user is
  member of group ...") [S40] [S41].
- Rules are enforced for REST API callers too, so they apply to `az` [S41].
  The error text an API caller receives is not stated: **UNVERIFIED**.
- `bypassRules=true` on the REST update skips rules, but needs the project
  permission "Bypass rules on work item updates" [S41]. Do not design around
  it.
- On-premises XML and Hosted XML processes define transitions explicitly, so
  they can be narrower [S3] [S13].

### What an organization can customize

All from [S3]:

- Add custom states (up to 32 per work item type), each mapped to a category.
- Hide inherited states. Their name, color, and category cannot be changed.
- Only one state can sit in the Completed category. Adding a custom Completed
  state hides the inherited one, so "Done" may not exist in a given project.
- Custom state names cannot be renamed after creation.
- Custom reasons are not supported. Reasons are system defaults such as
  "Moved to state Triaged".
- A work item left in a hidden or removed state keeps that value and must be
  moved to a valid state before any other edit.

Consequence for the spec: do not hard-code state names. Map by category.

### Discovering the real states at runtime

| Need | Call | Source |
| --- | --- | --- |
| States with category | `GET {org}/{project}/_apis/wit/workitemtypes/{type}/states?api-version=7.1` returns `name`, `color`, `category` | [S4] |
| States plus transition map | `GET {org}/{project}/_apis/wit/workitemtypes/{type}?api-version=7.1` returns `states` and `transitions` (a map from each source state to a list of `{to, actions}`) | [S17] |

The `azure-devops` extension has no dedicated command for these [help: `az
boards`, `az boards work-item`]. Reach them with `az devops invoke` (generic
REST caller; `--api-version` defaults to 5.0, so pass it) or `az rest` [help].

- `az devops invoke` run with no `--area` and no `--resource` returns the list
  of resource locations for the organization, which is how to look up the
  names [ext]. The exact `--area` and `--resource` names for these two
  endpoints are **UNVERIFIED** (looking them up needs a live call).
- `az rest` needs `--resource 499b84ac-1321-427f-aa17-267ca6975798` for Azure
  DevOps URLs. This is the resource ID the extension itself requests a token
  for [ext]. Use with `az rest` is an inference: **UNVERIFIED**.

### Querying work items

Command [help: `az boards query`]:

```sh
az boards query --org "$ORG" --project "$PROJECT" -o json --wiql "
SELECT [System.Id], [System.State], [System.Tags], [System.AssignedTo]
FROM workitems
WHERE [System.TeamProject] = '<project name>'
  AND [System.WorkItemType] IN ('Product Backlog Item', 'Bug', 'Task')
  AND [System.State] IN ('Approved', 'Committed')
  AND [System.Tags] CONTAINS 'agent-ready'
  AND [System.AssignedTo] = @Me
  AND [System.ChangedDate] >= '2026-12-17'
ORDER BY [System.ChangedDate] DESC"
```

Facts:

- `az boards query` "only supports flat queries". It takes `--wiql`, `--id`,
  or `--path`. It has no `--top` and no time precision flag [help].
- What the command does, from the installed extension source [ext]:
  - It sends the WIQL to the organization, not the project. `--project` is
    used only to resolve `--path`. So `@project` has no project to resolve to:
    write the project name as a literal. (That `@project` then fails is an
    inference from the code: **UNVERIFIED**.)
  - It does not pass `timePrecision` or `$top`.
  - After the WIQL call it fetches the SELECT columns for the returned IDs in
    batches of 200, so the output contains field values.
  - It returns at most the first 1,000 work items and drops the rest with an
    info-level log line only.
- WIQL field, operator, and macro support used above: `IN`, `CONTAINS` on
  tags, `@Me`, `@project`, `@Today - N`, `ORDER BY`, ISO 8601 date literals
  [S5].
- Unassigned items: compare the identity field with an empty string, as the
  WIQL reference does for other identity fields (`[System.CreatedBy] = ''`)
  [S5]. Use on `System.AssignedTo` is **UNVERIFIED**.
- Tags are matched one clause per tag with `CONTAINS` or `NOT CONTAINS`. A tag
  starting with `@` cannot be queried. Work items with no tags at all cannot be
  queried for [S11].
- The REST WIQL endpoint returns only IDs and URLs, whatever the SELECT list
  says. Details need a second call [S5] [S6]. `az boards query` makes that
  second call itself [ext].
- Batch read: `POST {org}/{project}/_apis/wit/workitemsbatch?api-version=7.1`
  with `ids`, `fields`, `$expand`, `errorPolicy`; maximum 200 IDs [S18].

Limits [S7] [S5] [S10]:

| Limit | Value |
| --- | --- |
| Query results | 20,000 items; truncated with no error |
| Query execution time | 30 seconds on the cloud service, then error VS402335 |
| WIQL length | 32,000 characters |
| Tags per query | Keep under 25 or the query likely times out [S11] |
| `az boards query` own row cap | 1,000 work items [ext] |

Date precision pitfall: the REST endpoint has a `timePrecision` parameter, and
without it a date literal is compared by day [S5] [S6]. `az boards query`
never sets it [ext]. So through the CLI a changed-since filter has day
precision at best, and the server's response to a literal that carries a
time of day is **UNVERIFIED**. For a watermark finer than a day, call the WIQL
REST endpoint with `timePrecision=true`, or filter on `System.ChangedDate`
client-side after a day-precision query.

Query performance guidance [S10]: put a date or range clause near the top,
always name the project, avoid `<>`, `NOT`, `EVER`, and `CONTAINS` on anything
but tags, and sort only on core fields.

### Assigning, changing state, and tags

Command [help: `az boards work-item update`]:

```sh
az boards work-item update --org "$ORG" --id 123 \
  --assigned-to me \
  --state "Committed" \
  --fields "System.Tags=agent-claimed"
```

Facts and pitfalls:

- **Assign to the current user with `--assigned-to me`.** The help does not
  mention it [help], but the extension resolves the literal value `me` (any
  case) to the signed-in identity. A value containing a space or `@` is sent
  unchanged as a display name or email; any other value is looked up as an
  alias. An empty string unassigns [ext]. The REST API accepts a display name
  for identity fields [S8].
- Every flag of `az boards work-item update` becomes a JSON Patch `add`
  operation on the field. The command never sends `replace`, `remove`, or
  `test` [ext].
- `--state` and `--reason` exist. Reasons are system-defined in inherited
  processes [help] [S3].
- `az boards work-item update` takes `--id` only, with no project flag [help].
- Send state, assignee, and tags in one update. Each update creates a
  revision, single-field updates are the leading cause of rate limiting, and
  REST updates stop at 10,000 revisions per work item [S10] [S7].
- **Tags are one field.** `System.Tags` is a single string with tags separated
  by a semicolon and a space, for example `"Tag1; Tag2"` [S8]. There is no
  per-tag add or remove flag in the CLI [help].
  - Tag rules: 400 characters or fewer, no comma or semicolon, at most 100
    tags per work item, case-sensitive per the docs [S11] [S7].
  - Creating a tag that does not exist yet needs the project-level "Create tag
    definition" permission [S11].
  - REST sample: `op: add` on `/fields/System.Tags` with `"Tag1; Tag2"` returns
    a work item whose tags are `"Tag0; Tag1; Tag2"`, which suggests `add`
    merges with existing tags. `op: replace` is the documented way to set the
    full list [S8].
  - `az --fields "System.Tags=..."` sends `add` [ext]. If `add` merges, the
    CLI can add a tag but can never remove one, and removal needs a REST
    `replace` with the full remaining list. Whether `add` truly merges is
    **UNVERIFIED** and is the first thing to test.
- **No atomic claim in the CLI.** The REST update accepts a JSON Patch
  `{"op":"test","path":"/rev","value":N}` step, which makes the update fail if
  the work item changed since revision N [S8]. `az boards work-item update`
  has no revision flag [help]. A safe claim is: read `rev`, then PATCH with
  `test /rev` through `az devops invoke` or `az rest` using content type
  `application/json-patch+json` [S8] [help].
- `validateOnly=true` on the REST update checks a change without saving, which
  can test whether a state move is legal [S8].
- **HTML versus Markdown fields.** Partly verified: the points below come from
  a search summary of the Azure DevOps blog post [S42], which was not read in
  full. Treat the details as **UNVERIFIED** until tested.
  - Large text fields (Description, Acceptance Criteria, Repro Steps) default
    to HTML, including for items created through the API.
  - Markdown is opted into per work item and per field. Through REST this is
    an extra patch operation that sets `/multilineFieldsFormat/<field
    reference name>` to `Markdown`.
  - A field saved as Markdown cannot be switched back to HTML.
  - `az boards work-item update --description` sends only an `add` on
    `System.Description` and no format operation [ext]. So Markdown text
    written through the CLI lands in an HTML field unless the field was
    already converted. Writing Markdown needs the REST patch.
  - `--discussion` writes to `System.History` [ext]. The format of comments
    is **UNVERIFIED**.
- Long text fields hold up to 1 million characters [S7].

### Pull requests and work items

How a link is created:

- At creation: `az repos pr create --work-items 123 456` [help].
- Later: `az repos pr work-item add --id <pr> --work-items 123` [help].
- In the web UI, typing `#` in a pull request description opens the work item
  picker [S19].
- The link is stored on the work item as an external link of artifact type
  `PullRequestId` ("Pull Request" link name, relation type `ArtifactLink`)
  [S9]. The artifact URI template is
  `vstfs:///Git/PullRequestId/{projectId}/{repositoryId}/{pullRequestId}` [S12].
  Whether the separators arrive URL-encoded in relation URLs is **UNVERIFIED**.

Finding the pull requests for a work item:

```sh
az boards work-item show --org "$ORG" --id 123 --expand relations -o json
# keep relations where rel == "ArtifactLink" and url contains "/Git/PullRequestId/"
# the pull request ID is the last segment of the url
```

`--expand` accepts `all`, `fields`, `links`, `none`, `relations`; the default
is `all` [help]. `az boards work-item relation show --id 123` returns the same
relations with friendly names [help]. The exact shape of a pull request
relation in the output (for example an `attributes.name` of "Pull Request") is
**UNVERIFIED**.

The reverse direction: `az repos pr work-item list --id <pr>` [help], or the
REST pull request call with `includeWorkItemRefs=true` [S12].

A fallback that needs no link: `az repos pr list --source-branch <branch>
--status all` when the tool names branches itself [help].

Draft versus published, and status:

```sh
az repos pr show --org "$ORG" --id 456 --query "{draft:isDraft,status:status,merge:mergeStatus}"
```

- `isDraft` is a boolean, "Draft / WIP pull request" [S12].
- `status` is `active`, `abandoned`, or `completed` [S12] [help].
- `az repos pr update --id 456 --draft false` publishes; `--draft true`
  converts back to draft [help].
- `az repos pr list` filters by `--status`, `--creator`, `--source-branch`,
  `--target-branch`, `--top`, `--skip`. It has no draft filter [help].
- That `az repos pr show` prints the REST `isDraft` field unchanged is
  **UNVERIFIED** (the field is documented for REST; the CLI output was not
  inspected).

Side effect to plan for: completing a pull request can move linked work items.
The option is "Complete linked work items after merging"
(`--transition-work-items` in the CLI). It skips items already Resolved or
Completed, and items blocked by rules [S14] [help]. A state keyword before
`#ID` in the description, such as `Fixes #456`, also moves the item [S14]. The
tracker state can therefore change without the tool acting.

### Polling cost, rate limits, and change feeds

Rate limits [S15]:

- There is no fixed request-count quota. Usage is measured in throughput
  units (TSTUs). The limit is 200 TSTUs per user in any sliding five-minute
  window. One TSTU is the average load of a typical user over five minutes.
- Over the limit, requests are delayed (milliseconds up to 30 seconds), then
  blocked with HTTP 429 and error TF400733.
- Headers: `Retry-After`, `X-RateLimit-Resource`, `X-RateLimit-Delay`,
  `X-RateLimit-Limit`, `X-RateLimit-Remaining`, `X-RateLimit-Reset`,
  `X-RateLimit-Cost`. All but `X-RateLimit-Delay` arrive before delays start.
- Per-call TSTU cost cannot be computed in advance. It is visible on the
  organization's usage monitoring page.
- Whether `az boards` commands surface these headers is **UNVERIFIED**
  (`az devops invoke` and `az rest` return bodies; `--debug` shows more).

Cost estimate (inference, not a documented figure): one narrow WIQL query plus
one batch read every 30 to 60 seconds is far below a typical interactive
user's load.

Cheaper than a full poll, usable from localhost:

| Option | How | Fit | Source |
| --- | --- | --- | --- |
| Changed-since WIQL | Add `[System.ChangedDate] >= '<last poll time>'` and read only returned IDs | Best default. Misses nothing if the watermark overlaps slightly | [S5] [S10] |
| Reporting revisions API | `GET {org}/{project}/_apis/wit/reporting/workitemrevisions` with `continuationToken` (a watermark), `startDateTime`, `fields`, `types`, `includeLatestOnly`, `includeTagRef`, `includeDeleted`. Response carries `continuationToken`, `isLastBatch`, `nextLink` | True incremental feed. Microsoft recommends it over queries for bulk reads. Project-wide, so filter client-side | [S13] [S10] |
| ETag conditional requests | Not documented in the pages read | **UNVERIFIED**; assume unavailable | none |

Push options and why they do not fit:

| Option | Limit | Source |
| --- | --- | --- |
| Service hook, Web Hooks consumer | Needs "a public HTTPS endpoint"; "Webhooks can't target localhost (loopback)" | [S20] |
| Service hook, Azure Storage queue or Service Bus consumer | Events land in a queue the local tool could read with outbound calls only. Needs an Azure subscription, a queue, and "Edit subscriptions" permission (project administrators by default). That a client pulls from the queue is standard queue behavior but not stated on the page: **UNVERIFIED** | [S21] [S22] |

Service hook events exist for work item created, updated, deleted, restored,
commented, and for pull request created, updated, merge attempted. The
`workitem.updated` event can filter by area path, changed field, work item
type, and tag [S23].

---

## GitHub

### Issue states and state reasons

- `state` is `open` or `closed` [S24].
- `state_reason` is `completed`, `not_planned`, `duplicate`, `reopened`, or
  null. It is ignored unless `state` changes in the same call [S24].
- There is no built-in "in progress" state. The board must derive it from
  labels, assignees, or a linked pull request.
- Custom fields in GitHub Projects were out of scope for this file.

Commands [help: `gh issue close`, `gh issue reopen`]:

```sh
gh issue close 123 --reason "completed"        # or "not planned", "duplicate"
gh issue close 123 --duplicate-of 456
gh issue reopen 123
gh api -X PATCH "repos/{owner}/{repo}/issues/123" -f state=closed -f state_reason=not_planned
```

### Listing issues

```sh
gh issue list --state open --label "agent-ready" --assignee "@me" \
  --limit 100 --json number,title,state,stateReason,labels,assignees,updatedAt,closedByPullRequestsReferences
```

Facts [help: `gh issue list`]:

- Default state is `open`. Default limit is 30; raise it with `--limit`.
- Filters: `--state {open|closed|all}`, `--label` (repeatable, all must
  match), `--assignee`, `--author`, `--milestone`, `--type`, `--search`.
- `--assignee "@me"` is a documented example.
- JSON fields include `assignees`, `labels`, `state`, `stateReason`,
  `updatedAt`, `closedByPullRequestsReferences`, `issueType`.

REST equivalent [S24]:

```sh
gh api --method GET "repos/{owner}/{repo}/issues" \
  -f state=all -f labels=agent-ready -f assignee=none \
  -f sort=updated -f since=2026-12-17T00:00:00Z -f per_page=100
```

- `assignee` accepts a login, `none`, or `*`.
- `since` returns only items updated after the given ISO 8601 time.
- `per_page` defaults to 30, maximum 100.
- **This endpoint also returns pull requests.** Tell them apart by the
  `pull_request` key.
- `gh api` sends fields as a POST body unless `--method GET` is given [help:
  `gh api`].

### Assignees and labels

Commands [help: `gh issue edit`]:

```sh
gh issue edit 123 --add-assignee "@me" --add-label "agent-claimed" --remove-label "agent-ready"
gh issue edit 123 --remove-assignee "@me"
gh label create "agent-claimed" --color 0E8A16 --description "Claimed by the factory" --force
```

Facts:

- `@me` is supported for `--add-assignee` and `--remove-assignee` [help].
- An issue holds up to 10 assignees. Adding does not replace existing ones
  [S25].
- Labels are separate objects, added and removed one by one. This is the main
  contrast with the single Azure DevOps tags field [S26].
- REST: `POST .../issues/{n}/labels` adds, `DELETE .../issues/{n}/labels/{name}`
  removes one, `PUT .../issues/{n}/labels` replaces all [S26].
- Whether adding a label that does not exist in the repository creates it or
  fails is not stated: **UNVERIFIED**. Create labels up front with
  `gh label create --force`, which updates an existing label instead of
  failing [help: `gh label create`].
- Whether `gh issue edit` with several flags is one API call or several is
  **UNVERIFIED**. If several, a failure can leave a half-applied claim.
- **No atomic claim.** No source describes a compare-and-set for assignees or
  labels. Conditional requests are not supported for POST, PATCH, PUT, or
  DELETE [S29]. A claim is: add assignee and label, re-read the issue, and
  back off if another assignee or claim label appears. For one user on one
  machine a local lock is enough.
- For many mutations, wait at least one second between requests [S29].

### How pull requests link to issues

| Mechanism | Rule | Source |
| --- | --- | --- |
| Closing keywords in the pull request description | `close`, `closes`, `closed`, `fix`, `fixes`, `fixed`, `resolve`, `resolves`, `resolved`, any case, optional colon | [S27] |
| Default branch only | Keywords are interpreted only when the pull request targets the default branch | [S27] |
| Cross-repository | `Fixes owner/repo#100` | [S27] |
| Effect | Merging the linked pull request into the default branch closes the issue | [S27] |
| Keywords in commit messages | Close the issue on merge, but the pull request is **not** listed as linked | [S27] |
| Manual link (Development sidebar) | Up to ten issues per pull request. From the pull request sidebar, the issue must be in the same repository | [S27] |
| Branch created for an issue | A pull request from that branch is linked automatically (feature marked public preview) | [S28] |
| Unlink a keyword link | Edit the description to remove the keyword | [S27] |

`gh pr create` documents the same rule: mention `Fixes #123` or `Closes #123`
in the body [help: `gh pr create`].

Reading the links:

```sh
gh issue view 123 --json closedByPullRequestsReferences,state,stateReason
gh pr view 456 --json closingIssuesReferences,isDraft,state,mergedAt
gh issue develop --list 123          # linked branches
gh pr list --head "<branch>" --state all --json number,isDraft,state
```

- `closedByPullRequestsReferences` is an issue JSON field and
  `closingIssuesReferences` is a pull request JSON field [help: `gh issue
  view`, `gh pr view`].
- The GraphQL description of `closedByPullRequestsReferences` is "List of open
  pull requests referenced from this issue" [S32]. Whether `gh` also returns
  merged or closed pull requests in that field is **UNVERIFIED**. Until
  tested, do not rely on it to detect a merged pull request; read the pull
  request by number or by head branch instead.
- The issue timeline also records links (`ConnectedEvent`,
  `CrossReferencedEvent` with `willCloseTarget`) [S32].
- `gh pr list --head` does not support the `owner:branch` form [help].

### Draft versus ready pull requests

- Draft pull requests cannot be merged, and code owners are not asked to
  review until the pull request is marked ready [S31].
- REST: `draft` boolean on a pull request; `state` is `open` or `closed`;
  `merged` and `merged_at` tell merged from closed. List items carry
  `merged_at` but no `merged` key [S30].
- Draft pull requests depend on the plan: public repositories on Free; public
  and private on Team and Enterprise Cloud [S30].

Commands [help: `gh pr create`, `gh pr ready`, `gh pr list`, `gh pr view`]:

```sh
gh pr create --draft --title "..." --body "Fixes #123"
gh pr view 456 --json isDraft,state,mergedAt
gh pr list --draft --state open --json number,isDraft,headRefName
gh pr ready 456            # mark ready
gh pr ready 456 --undo     # back to draft
gh api "repos/{owner}/{repo}/pulls/456" --jq '{draft, state, merged}'
```

`gh pr list --state` accepts `open`, `closed`, `merged`, `all` [help].

### Polling cost, rate limits, and change feeds

Rate limits:

| Limit | Value | Source |
| --- | --- | --- |
| REST, authenticated user | 5,000 requests per hour | [S33] |
| REST secondary | 100 concurrent requests; 900 points per minute (GET 1 point, mutations 5); 80 content-creating requests per minute and 500 per hour | [S33] |
| GraphQL | 5,000 points per hour; 2,000 points per minute secondary; queries cost at least 1 point, mutations 5 | [S34] |
| Search API | 30 requests per minute; 1,000 results per search | [S35] |
| Over the limit | 403 or 429 with `x-ratelimit-remaining: 0`; honor `retry-after`. GraphQL returns 200 with an error body | [S33] [S34] |
| Headers | `x-ratelimit-limit`, `-remaining`, `-used`, `-reset`, `-resource` | [S33] |

Which API each `gh` subcommand uses (REST, GraphQL, or Search) is
**UNVERIFIED**. If `gh issue list --search` uses the Search API, the 30 per
minute limit applies to it.

Cost estimate (arithmetic on the documented limits): one REST list call every
30 seconds is 120 requests per hour, 2.4 percent of the hourly budget, before
any savings from 304 responses.

Cheaper than a full poll, usable from localhost:

| Option | How | Fit | Source |
| --- | --- | --- | --- |
| `since` filter | `repos/{owner}/{repo}/issues?since=<last poll>&state=all&sort=updated` | Best default. Returns issues and pull requests changed since the watermark | [S24] |
| ETag conditional GET | Send `if-none-match` with the last `etag`. A 304 "does not count against your primary rate limit" when sent with an Authorization header | Makes an idle poll free | [S29] |
| Events API | `GET /repos/{owner}/{repo}/events`, built for polling with ETag and `X-Poll-Interval` | Poor for a board: latency is "anywhere from 30s to 6h", capped at 300 events and 30 days | [S36] |
| `gh event listen` | Streams CloudEvents for one pull request to stdout: review submitted, state changed (merged, closed, reopened, ready, draft), head changed, merge conflict, check suite completed | Push without a public endpoint, but a preview, pull requests only, github.com only, needs an account "enabled for event subscriptions", subscriptions expire after 24 hours, no replay of missed events | [help: `gh event`, `gh event listen`] |

`gh api` usage for a conditional request [help: `gh api`]:

```sh
gh api -i -H 'If-None-Match: "<etag>"' "repos/{owner}/{repo}/issues?since=...&state=all"
```

`-i` prints the status line and headers, including `etag`. How `gh api`
reports a 304 (exit code and output) is **UNVERIFIED**. `gh api --cache` is a
local time-based cache, not a conditional request [help].

Push options and why they do not fit:

| Option | Limit | Source |
| --- | --- | --- |
| Repository webhooks | GitHub sends an HTTP request to the URL you give it, so the receiver must be reachable from GitHub. The page does not use the words "publicly reachable" (inference) | [S37] |
| `gh webhook forward` (extension `cli/gh-webhook`) | Forwards webhooks to a local URL, but "only designed for use during testing and development" and "not supported for use in production environments". One user at a time per repository | [S38] |

GitHub's general advice is to use webhooks instead of polling, make requests
serially, and obey `x-poll-interval` when present [S29].

---

## Design consequences for the factory

These are recommendations drawn from the facts above, not sourced facts.

1. Model the board on Azure DevOps state categories, not state names, and read
   the name-to-category map at startup [S3] [S4].
2. On GitHub, treat "claimed" and "in progress" as labels plus assignee, since
   only open and closed exist [S24].
3. Keep one watermark per tracker and poll with a changed-since filter. Add
   ETags on GitHub.
4. Re-read after every claim. Use `test /rev` on Azure DevOps when a claim
   must be safe against a concurrent edit [S8].
5. Expect state to change without the tool: pull request completion can move
   Azure DevOps work items, and a merged pull request closes linked GitHub
   issues [S14] [S27].
6. Do not use closing keywords in commit messages as the link of record on
   GitHub. Put the keyword in the pull request description [S27].
7. Batch field changes into one Azure DevOps update [S10].

## Unverified items

Each needs one small test against a scratch project or repository.

Azure DevOps:

1. Task has an "In Progress" state mapped to the In Progress category.
2. API spelling of the removed state category.
3. The error an API caller gets when a rule blocks a state transition.
4. `az devops invoke` area and resource names for work item type states, work
   item types, work item update, and WIQL; `az rest` with the Azure DevOps
   resource ID.
5. Whether `@project` fails in `az boards query --wiql`.
6. How the server treats a `ChangedDate` literal with a time of day when
   `timePrecision` is not set.
7. `[System.AssignedTo] = ''` as the unassigned filter.
8. That `--assigned-to me` assigns the signed-in user (read from source, not
   run).
9. Whether `op: add` on `System.Tags` merges with existing tags.
10. Markdown in large text fields: the `multilineFieldsFormat` patch, its
    one-way nature, and the format of comments.
11. Shape and encoding of a pull request relation in `az boards work-item
    show` output.
12. That `az repos pr show` output includes `isDraft` as in REST.
13. Whether any `az` command exposes rate limit headers; ETag support.
14. Reading service hook events from a Storage queue or Service Bus from a
    local process.

GitHub:

 1. Whether `closedByPullRequestsReferences` from `gh` includes merged or
    closed pull requests.
 2. Behavior when adding a label that does not exist.
 3. Whether `gh issue edit` with several flags is atomic.
 4. Which API (REST, GraphQL, Search) each `gh` list command uses.
 5. How `gh api` reports a 304 response.
 6. Whether the account can use `gh event listen` (preview enablement).

## Sources

Local help output (tool versions above): `az boards`, `az boards query`,
`az boards work-item` (`show`, `update`, `relation` and its subcommands),
`az repos pr` (`list`, `show`, `update`, `create`, `work-item` and its
subcommands), `az devops invoke`, `az rest`, `gh issue` (`list`, `view`,
`edit`, `close`, `reopen`, `develop`), `gh pr` (`list`, `view`, `ready`,
`create`, `edit`), `gh label`, `gh label create`, `gh search issues`,
`gh api`, `gh event`, `gh event listen`.

Microsoft Learn:

- [S1] Scrum process work item types and workflow: <https://learn.microsoft.com/en-us/azure/devops/boards/work-items/guidance/scrum-process-workflow?view=azure-devops>
- [S2] Workflow states and state categories: <https://learn.microsoft.com/en-us/azure/devops/boards/work-items/workflow-and-state-categories?view=azure-devops>
- [S3] Customize the workflow of an inherited process: <https://learn.microsoft.com/en-us/azure/devops/organizations/settings/work/customize-process-workflow?view=azure-devops>
- [S4] REST, Work Item Type States, List: <https://learn.microsoft.com/en-us/rest/api/azure/devops/wit/work-item-type-states/list?view=azure-devops-rest-7.1>
- [S5] WIQL syntax reference: <https://learn.microsoft.com/en-us/azure/devops/boards/queries/wiql-syntax?view=azure-devops>
- [S6] REST, Wiql, Query By Wiql: <https://learn.microsoft.com/en-us/rest/api/azure/devops/wit/wiql/query-by-wiql?view=azure-devops-rest-7.1>
- [S7] Work tracking, process, and project limits: <https://learn.microsoft.com/en-us/azure/devops/organizations/settings/work/object-limits?view=azure-devops>
- [S8] REST, Work Items, Update: <https://learn.microsoft.com/en-us/rest/api/azure/devops/wit/work-items/update?view=azure-devops-rest-7.1>
- [S9] Link type reference: <https://learn.microsoft.com/en-us/azure/devops/boards/queries/link-type-reference?view=azure-devops>
- [S10] Integration best practices: <https://learn.microsoft.com/en-us/azure/devops/integrate/concepts/integration-bestpractices?view=azure-devops>
- [S11] Add tags to work items: <https://learn.microsoft.com/en-us/azure/devops/boards/queries/add-tags-to-work-items?view=azure-devops>
- [S12] REST, Pull Requests, Get Pull Request: <https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-requests/get-pull-request?view=azure-devops-rest-7.1>
- [S13] REST, Reporting Work Item Revisions: <https://learn.microsoft.com/en-us/rest/api/azure/devops/wit/reporting-work-item-revisions/read-reporting-revisions-get?view=azure-devops-rest-7.1>
- [S14] Auto-complete work items with pull requests: <https://learn.microsoft.com/en-us/azure/devops/boards/work-items/auto-complete-work-items-pull-requests?view=azure-devops>
- [S15] Rate and usage limits: <https://learn.microsoft.com/en-us/azure/devops/integrate/concepts/rate-limits?view=azure-devops>
- [S16] Custom rules: <https://learn.microsoft.com/en-us/azure/devops/organizations/settings/work/custom-rules?view=azure-devops>
- [S17] REST, Work Item Types, Get: <https://learn.microsoft.com/en-us/rest/api/azure/devops/wit/work-item-types/get?view=azure-devops-rest-7.1>
- [S18] REST, Work Items, Get Work Items Batch: <https://learn.microsoft.com/en-us/rest/api/azure/devops/wit/work-items/get-work-items-batch?view=azure-devops-rest-7.1>
- [S19] Link work items to objects: <https://learn.microsoft.com/en-us/azure/devops/boards/backlogs/add-link?view=azure-devops>
- [S20] Service hooks, Webhooks: <https://learn.microsoft.com/en-us/azure/devops/service-hooks/services/webhooks?view=azure-devops>
- [S21] Service hooks overview: <https://learn.microsoft.com/en-us/azure/devops/service-hooks/overview?view=azure-devops>
- [S22] Service hook consumers: <https://learn.microsoft.com/en-us/azure/devops/service-hooks/consumers?view=azure-devops>
- [S23] Service hook events: <https://learn.microsoft.com/en-us/azure/devops/service-hooks/events?view=azure-devops>

GitHub Docs:

- [S24] REST, Issues: <https://docs.github.com/en/rest/issues/issues>
- [S25] REST, Issue assignees: <https://docs.github.com/en/rest/issues/assignees>
- [S26] REST, Labels: <https://docs.github.com/en/rest/issues/labels>
- [S27] Linking a pull request to an issue: <https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/linking-a-pull-request-to-an-issue>
- [S28] Creating a branch for an issue: <https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/creating-a-branch-for-an-issue>
- [S29] Best practices for using the REST API: <https://docs.github.com/en/rest/using-the-rest-api/best-practices-for-using-the-rest-api>
- [S30] REST, Pull requests: <https://docs.github.com/en/rest/pulls/pulls>
- [S31] About pull requests: <https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/proposing-changes-to-your-work-with-pull-requests/about-pull-requests>
- [S32] GraphQL reference, issues and pull requests: <https://docs.github.com/en/graphql/reference/issues> and <https://docs.github.com/en/graphql/reference/pulls>
- [S33] Rate limits for the REST API: <https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api>
- [S34] Rate limits and query limits for the GraphQL API: <https://docs.github.com/en/graphql/overview/rate-limits-and-query-limits-for-the-graphql-api>
- [S35] REST, Search: <https://docs.github.com/en/rest/search/search>
- [S36] REST, Events: <https://docs.github.com/en/rest/activity/events>
- [S37] About webhooks: <https://docs.github.com/en/webhooks/about-webhooks>
- [S38] Using the GitHub CLI to forward webhooks for testing: <https://docs.github.com/en/webhooks/testing-and-troubleshooting-webhooks/using-the-github-cli-to-forward-webhooks-for-testing>

Source quality notes:

- Pages [S16] to [S20], [S22] to [S38] were read through a fetch helper that
  returned short quotes; some long pages were truncated and partly summarized.
  Service hook event IDs other than `workitem.updated` and
  `workitem.commented` were seen as headings only.
- [S39] to [S41] were read the same way. [S42] is known only from a web
  search summary; a Microsoft Learn page on Markdown in work item fields was
  not found (one guessed URL returned 404).
- `[ext]` claims come from `azext_devops/dev/boards/work_item.py`,
  `dev/common/identities.py`, `dev/common/services.py`, and
  `dev/team/invoke.py` in extension version 1.0.11. Another version may
  differ.

Added sources:

- [S39] Choose a process (workflow states): <https://learn.microsoft.com/en-us/azure/devops/boards/work-items/guidance/choose-process?view=azure-devops>
- [S40] Apply rules to workflow states: <https://learn.microsoft.com/en-us/azure/devops/organizations/settings/work/apply-rules-to-workflow-states?view=azure-devops>
- [S41] Rules and rule evaluation reference: <https://learn.microsoft.com/en-us/azure/devops/organizations/settings/work/rule-reference?view=azure-devops>
- [S42] Azure DevOps Blog, Markdown support arrives for work items: <https://devblogs.microsoft.com/devops/markdown-support-arrives-for-work-items/>

## Command map

Placeholders: `$ORG` organization URL, `N` work item or issue number, `P` pull
request number, `R` work item revision. Rows marked (U) depend on an entry in
"Unverified items".

| Fact needed | Azure DevOps | GitHub |
| --- | --- | --- |
| List candidates | `az boards query --org $ORG --wiql "SELECT [System.Id], [System.State], [System.Tags], [System.AssignedTo] FROM workitems WHERE [System.TeamProject] = '<project>' AND [System.WorkItemType] IN ('Product Backlog Item','Bug','Task') AND [System.State] IN (...) AND [System.Tags] CONTAINS '<tag>'" -o json` (returns at most 1,000 items) | `gh issue list --state open --label <label> --limit 100 --json number,title,state,stateReason,labels,assignees,updatedAt` |
| List changed since last poll | Same query plus `AND [System.ChangedDate] >= '<date>'` (day precision through the CLI; use the WIQL REST endpoint with `timePrecision=true` for finer) | `gh api --method GET "repos/{owner}/{repo}/issues" -f state=all -f since=<ISO time> -f per_page=100` (drop entries that have a `pull_request` key) |
| Read one item | `az boards work-item show --org $ORG --id N --expand relations -o json` | `gh issue view N --json number,state,stateReason,labels,assignees,closedByPullRequestsReferences` |
| Discover states | `GET $ORG/<project>/_apis/wit/workitemtypes/{type}/states?api-version=7.1` through `az devops invoke` or `az rest` (U: invoke area and resource names) | Not needed: `open`, `closed`, plus `state_reason` |
| Claim (assign to self) | `az boards work-item update --org $ORG --id N --assigned-to me` (U: read from source, not run) | `gh issue edit N --add-assignee "@me"` |
| Claim safely | REST PATCH, content type `application/json-patch+json`: `[{"op":"test","path":"/rev","value":R}, {"op":"add","path":"/fields/System.AssignedTo","value":"<identity>"}]` | None available; re-read after the edit |
| Set state | `az boards work-item update --org $ORG --id N --state "<state name>"` | `gh issue close N --reason "completed"` or `"not planned"`; `gh issue reopen N` |
| Add tag or label | `az boards work-item update --org $ORG --id N --fields "System.Tags=<tag>"` (sends `add`; U: whether `add` merges or overwrites) | `gh issue edit N --add-label "<label>"` |
| Remove tag or label | REST PATCH `[{"op":"replace","path":"/fields/System.Tags","value":"<remaining tags joined by semicolon and space>"}]`; no CLI flag | `gh issue edit N --remove-label "<label>"` |
| Find linked pull requests | `az boards work-item show --org $ORG --id N --expand relations` then keep `ArtifactLink` relations whose URL contains `/Git/PullRequestId/` (U: relation shape) | `gh issue view N --json closedByPullRequestsReferences` (U: may list open pull requests only); fallback `gh pr list --head <branch> --state all --json number,isDraft,state` |
| Work items or issues for a pull request | `az repos pr work-item list --org $ORG --id P` | `gh pr view P --json closingIssuesReferences` |
| Read draft status | `az repos pr show --org $ORG --id P --query "{draft:isDraft,status:status}"` | `gh pr view P --json isDraft,state,mergedAt` |
| Publish a draft | `az repos pr update --org $ORG --id P --draft false` | `gh pr ready P` |
| Create a linked draft pull request | `az repos pr create --org $ORG --project <project> --repository <repo> --source-branch <branch> --draft true --work-items N --title "..."` | `gh pr create --draft --title "..." --body "Fixes #N"` |
