use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize, Serializer};

use crate::azure::{Link, States};
use crate::stages::Stage;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Issue {
    number: i64,
    title: String,
    url: String,
    #[serde(default)]
    body: String,
    state: String,
    state_reason: Option<String>,
    labels: Nodes<Label>,
    assignees: Nodes<Account>,
    closed_by_pull_requests_references: Nodes<PullRequest>,
}

#[derive(Deserialize)]
struct Page<R> {
    data: PageData<R>,
}

#[derive(Deserialize)]
struct PageData<R> {
    viewer: Account,
    repository: R,
}

#[derive(Deserialize)]
struct AllIssues {
    issues: Nodes<Issue>,
}

#[derive(Deserialize)]
struct OneIssue {
    issue: Issue,
}

pub fn from_issue(json: &str) -> Result<Facts, serde_json::Error> {
    let page: Page<OneIssue> = serde_json::from_str(json)?;
    let me = &page.data.viewer.login;
    Ok(page.data.repository.issue.facts(me))
}

/// Parses the `--slurp` output of the poll query, an array of pages, into work items.
pub fn from_pages(json: &str) -> Result<Vec<WorkItem>, serde_json::Error> {
    let pages: Vec<Page<AllIssues>> = serde_json::from_str(json)?;
    let me = pages
        .first()
        .map(|p| p.data.viewer.login.clone())
        .unwrap_or_default();
    Ok(pages
        .into_iter()
        .flat_map(|p| p.data.repository.issues.nodes)
        .filter_map(|issue| issue.work_item(&me))
        .collect())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reviewed {
    pull_request: ReviewedPullRequest,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewedPullRequest {
    url: String,
    review_threads: Nodes<ReviewThread>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewThread {
    id: String,
    is_resolved: bool,
    path: String,
    /// `None` once a later commit changed the line.
    line: Option<u64>,
    comments: FirstComments,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FirstComments {
    total_count: usize,
    nodes: Vec<GitHubComment>,
}

#[derive(Deserialize)]
struct GitHubComment {
    url: String,
    body: String,
    /// `None` for an account that is gone.
    author: Option<Account>,
}

impl GitHubComment {
    fn into_comment(self) -> Comment {
        Comment {
            author: self.author.map_or("ghost".into(), |a| a.login),
            body: self.body,
        }
    }
}

#[derive(Deserialize)]
struct Commented {
    issue: CommentedIssue,
}

#[derive(Deserialize)]
struct CommentedIssue {
    comments: Nodes<GitHubComment>,
}

/// From the pages of their query.
pub fn issue_comments(json: &str) -> Result<Vec<ItemComment>, serde_json::Error> {
    let pages: Vec<Page<Commented>> = serde_json::from_str(json)?;
    let comments = pages
        .into_iter()
        .flat_map(|page| page.data.repository.issue.comments.nodes);
    Ok(comments
        .map(|comment| ItemComment {
            url: comment.url.clone(),
            format: Format::Markdown,
            comment: comment.into_comment(),
        })
        .collect())
}

#[derive(Deserialize)]
struct RelatedTo {
    issue: RelatedIssues,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelatedIssues {
    parent: Option<RelatedIssue>,
    sub_issues: FirstIssues,
    blocked_by: FirstIssues,
    blocking: FirstIssues,
    duplicate_of: Option<RelatedIssue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FirstIssues {
    total_count: usize,
    nodes: Vec<Option<RelatedIssue>>,
}

impl From<Option<RelatedIssue>> for FirstIssues {
    fn from(issue: Option<RelatedIssue>) -> FirstIssues {
        FirstIssues {
            total_count: issue.iter().count(),
            nodes: vec![issue],
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelatedIssue {
    number: i64,
    title: String,
    url: String,
    state: String,
    issue_type: Option<IssueType>,
}

#[derive(Deserialize)]
struct IssueType {
    name: String,
}

pub fn related_issues(json: &str) -> Result<Vec<Related>, serde_json::Error> {
    let page: Page<RelatedTo> = serde_json::from_str(json)?;
    let issue = page.data.repository.issue;
    let kinds = [
        ("Parent", issue.parent.into()),
        ("Sub-issues", issue.sub_issues),
        ("Blocked by", issue.blocked_by),
        ("Blocking", issue.blocking),
        ("Duplicate of", issue.duplicate_of.into()),
    ];
    let kinds = kinds.into_iter().filter(|(_, first)| first.total_count > 0);
    Ok(kinds
        .map(|(kind, FirstIssues { total_count, nodes })| {
            let issues = nodes.into_iter().flatten();
            let items: Vec<_> = issues
                .map(|issue| RelatedItem {
                    number: issue.number,
                    url: issue.url,
                    title: Some(issue.title),
                    kind: issue.issue_type.map(|kind| kind.name),
                    closed: issue.state == "CLOSED",
                    state: Some(issue.state.to_lowercase()),
                })
                .collect();
            Related {
                kind: kind.into(),
                unread: total_count.saturating_sub(items.len()),
                items,
            }
        })
        .collect())
}

/// The link of a pull request and its review threads, from the pages of their query.
pub fn review_threads(json: &str) -> Result<(String, Vec<Discussion>), serde_json::Error> {
    let pages: Vec<Page<Reviewed>> = serde_json::from_str(json)?;
    let (mut link, mut threads) = (String::new(), vec![]);
    for page in pages {
        let pull_request = page.data.repository.pull_request;
        link = pull_request.url;
        let read = pull_request.review_threads.nodes.into_iter();
        threads.extend(read.map(|thread| {
            let FirstComments { total_count, nodes } = thread.comments;
            let first = nodes.first();
            Discussion {
                resolved: thread.is_resolved,
                unread: total_count.saturating_sub(nodes.len()),
                thread: Thread {
                    id: thread.id,
                    url: first.map_or(&link, |first| &first.url).clone(),
                    file: Some(thread.path),
                    line: thread.line,
                    comments: nodes.into_iter().map(GitHubComment::into_comment).collect(),
                },
            }
        }));
    }
    Ok((link, threads))
}

#[derive(Deserialize)]
struct Nodes<T> {
    nodes: Vec<T>,
}

#[derive(Deserialize)]
struct Label {
    name: String,
}

#[derive(Deserialize)]
struct Account {
    login: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequest {
    is_draft: bool,
    state: String,
    url: String,
    head_ref_oid: String,
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    New,
    NeedsInfo,
    ReadyForAgent,
    ReadyForHuman,
    Triaging,
    Working,
    Drafted,
    ReadyForMerge,
    Done,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    ReadyForAgent,
    ReadyForHuman,
    New,
    Publish,
    Unpublish,
    SendBack,
}

pub const READY_FOR_AGENT: &str = "ready-for-agent";
pub const READY_FOR_HUMAN: &str = "ready-for-human";
const READY_TAGS: [&str; 2] = [READY_FOR_AGENT, READY_FOR_HUMAN];
/// But for `wontfix`: a work item with that one is Hidden.
const TRIAGE_TAGS: [&str; 4] = [
    "needs-triage",
    "needs-info",
    READY_FOR_AGENT,
    READY_FOR_HUMAN,
];

#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Owner {
    Mine,
    Unassigned,
    Other,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WorkItem {
    pub number: i64,
    pub title: String,
    pub url: String,
    kind: String,
    // shortcut: every snapshot carries every body; load it on its own once a project's snapshot is slow.
    body: String,
    body_format: Format,
    pub labels: Vec<String>,
    assignees: Vec<String>,
    state: State,
    /// As the tracker reports it, whatever the tags say.
    in_progress: bool,
    #[serde(skip)]
    category: Category,
    pub owner: Owner,
    agent_active: bool,
    pending: bool,
    #[serde(skip)]
    pub pull_requests: Vec<LinkedPullRequest>,
    /// The unresolved ones of the open pull request that a run of the factory opened. `None` without
    /// such a pull request.
    #[serde(rename = "unresolvedThreads", serialize_with = "count")]
    pub threads: Option<Vec<Thread>>,
    /// Of an Azure DevOps work item only.
    #[serde(skip)]
    pub place: Option<Place>,
}

fn count<S: Serializer>(threads: &Option<Vec<Thread>>, to: S) -> Result<S::Ok, S::Error> {
    threads.as_ref().map(Vec::len).serialize(to)
}

#[derive(Clone, PartialEq, Debug)]
pub struct LinkedPullRequest {
    pub url: String,
    /// What the tracker's CLI takes: a link for `gh`, which names the repository too, and an id for
    /// `az`.
    pub handle: String,
    /// The ids of its Azure DevOps project and repository, which outlive a new name.
    pub ids: Option<(String, String)>,
    pub status: PullRequestStatus,
}

#[derive(Clone, PartialEq, Debug)]
pub enum PullRequestStatus {
    Draft,
    Published,
    /// Merged, or closed without a merge. `merged` is the last commit of a merged one. It is always
    /// `None` on Azure DevOps, where only a read of the pull request itself tells.
    Closed {
        merged: Option<String>,
    },
}

impl LinkedPullRequest {
    pub fn is_closed(&self) -> bool {
        matches!(self.status, PullRequestStatus::Closed { .. })
    }

    /// The address of a GitHub repository, or the id of an Azure DevOps one.
    pub fn repository(&self) -> &str {
        match &self.ids {
            Some((_, id)) => id,
            None => self.url.rsplit_once("/pull/").map_or("", |(repo, _)| repo),
        }
    }
}

/// A review thread, in the words of other people.
#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct Thread {
    pub id: String,
    pub url: String,
    /// `None` for a thread on the whole pull request.
    pub file: Option<String>,
    pub line: Option<u64>,
    pub comments: Vec<Comment>,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct Comment {
    pub author: String,
    pub body: String,
}

/// A thread of a pull request, for the Threads tab.
#[derive(Serialize)]
pub struct Discussion {
    #[serde(flatten)]
    pub thread: Thread,
    pub resolved: bool,
    /// How many more comments the tracker has.
    pub unread: usize,
}

/// A comment on a work item. Both trackers list them flat.
#[derive(Serialize)]
pub struct ItemComment {
    #[serde(flatten)]
    pub comment: Comment,
    pub url: String,
    pub format: Format,
}

/// The work items that the tracker relates to one in the same way.
#[derive(Serialize)]
pub struct Related {
    pub kind: String,
    pub items: Vec<RelatedItem>,
    /// How many more the tracker has.
    pub unread: usize,
}

/// `None` is what the tracker does not tell. Azure DevOps names only the id of a work item that is in
/// another organization or that the dev may not read.
#[derive(Serialize)]
pub struct RelatedItem {
    pub number: i64,
    pub url: String,
    pub title: Option<String>,
    pub kind: Option<String>,
    pub state: Option<String>,
    pub closed: bool,
}

/// A change in the tracker after which a run of the work item makes no sense.
#[derive(Clone, PartialEq, Debug)]
pub struct Edit {
    pub what: String,
    /// The work item is Done or Hidden now.
    pub is_over: bool,
}

/// What a write to an Azure DevOps work item, or a read of its related ones, has to know.
#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    pub rev: i64,
    pub state: String,
    pub category: Category,
    /// The first state of the category that the kind has.
    pub first_in_progress: Option<String>,
    pub first_proposed: Option<String>,
    pub links: Vec<Link>,
    pub states: Arc<States>,
}

impl WorkItem {
    pub fn has_label(&self, name: &str) -> bool {
        self.labels.iter().any(|l| l == name)
    }

    pub fn ready_tags(&self) -> Vec<&str> {
        let is_set = |tag: &&str| self.has_label(tag);
        READY_TAGS.into_iter().filter(is_set).collect()
    }

    pub fn triage_tags_besides(&self, kept: &str) -> Vec<&str> {
        let goes = |tag: &&str| *tag != kept && self.has_label(tag);
        TRIAGE_TAGS.into_iter().filter(goes).collect()
    }

    /// The handles of the drafts, or of the published ones.
    pub fn open_pull_requests(&self, drafts: bool) -> impl Iterator<Item = &str> {
        let status = if drafts {
            PullRequestStatus::Draft
        } else {
            PullRequestStatus::Published
        };
        let all = self.pull_requests.iter();
        let wanted = all.filter(move |pr| pr.status == status);
        wanted.map(|pr| pr.handle.as_str())
    }

    pub fn closed_pull_requests(&self) -> impl Iterator<Item = &LinkedPullRequest> {
        self.pull_requests.iter().filter(|pr| pr.is_closed())
    }

    pub fn has_open_pull_request(&self) -> bool {
        self.open_pull_request(|_| true).is_some()
    }

    pub fn open_pull_request(&self, wanted: impl Fn(&str) -> bool) -> Option<&LinkedPullRequest> {
        let mut all = self.pull_requests.iter();
        all.find(|pr| !pr.is_closed() && wanted(&pr.handle))
    }

    /// The state follows, so this comes before `with_run` and `moving_to`.
    pub fn without_pull_requests(
        mut self,
        is_left_out: impl Fn(&LinkedPullRequest) -> bool,
    ) -> WorkItem {
        self.pull_requests.retain(|pr| !is_left_out(pr));
        self.state = tracked_state(self.category, &self.labels, &self.pull_requests);
        self
    }

    /// Drafted or Ready-for-merge, by the tracker facts.
    pub fn is_out_for_review(&self) -> bool {
        matches!(self.state, State::Drafted | State::ReadyForMerge)
    }

    pub fn is_done(&self) -> bool {
        self.state == State::Done
    }

    /// Who has it, when that is not the dev.
    pub fn taken_by(&self) -> Option<String> {
        (self.owner == Owner::Other).then(|| self.assignees.join(", "))
    }

    /// A triage run sets the triage tags itself, so none of them ends it. `was_for_human` is whether
    /// `ready-for-human` was there when the run started.
    pub fn edit_that_ends_a_run(&self, triages: bool, was_for_human: bool) -> Option<Edit> {
        let over = match self.category {
            Category::Completed => Some("It is done."),
            Category::Removed => Some("It was closed without being done."),
            _ if !triages && self.has_label("wontfix") => Some("It has the tag `wontfix` now."),
            _ => None,
        };
        let what = if let Some(over) = over {
            over.into()
        } else if let Some(other) = self.taken_by() {
            format!("It is assigned to {other} now.")
        } else if !triages && !was_for_human && self.has_label(READY_FOR_HUMAN) {
            format!("It has the tag `{READY_FOR_HUMAN}` now.")
        } else {
            return None;
        };
        Some(Edit {
            what,
            is_over: over.is_some(),
        })
    }

    /// Where a move takes the work item, from tracker facts alone. `None` when it does not apply.
    pub fn target_of(&self, action: Action) -> Option<State> {
        if self.owner == Owner::Other {
            return None;
        }
        Some(match (action, self.state) {
            (Action::ReadyForAgent, State::New | State::NeedsInfo | State::ReadyForHuman) => {
                State::ReadyForAgent
            }
            (Action::ReadyForHuman, State::New | State::NeedsInfo | State::ReadyForAgent) => {
                State::ReadyForHuman
            }
            (Action::New, State::ReadyForAgent | State::ReadyForHuman) => {
                self.with_no_ready_tag(self.in_progress)
            }
            (Action::Publish, State::Drafted) => State::ReadyForMerge,
            (Action::Unpublish, State::ReadyForMerge) => State::Drafted,
            (Action::SendBack, State::Working | State::NeedsInfo) if self.in_progress => {
                // Only on GitHub do other assignees keep it in progress.
                self.with_no_ready_tag(self.place.is_none() && self.assignees.len() > 1)
            }
            _ => return None,
        })
    }

    fn with_no_ready_tag(&self, in_progress: bool) -> State {
        state_with_no_ready_tag(self.has_label("needs-info"), in_progress)
    }

    /// Shows a move whose tracker writes are still on their way. `None` before its target is known.
    pub fn moving_to(mut self, target: Option<State>) -> WorkItem {
        self.pending = true;
        self.state = target.unwrap_or(self.state);
        self
    }

    fn can_be_triaged(&self) -> bool {
        self.owner != Owner::Other
            && matches!(
                self.state,
                State::New | State::NeedsInfo | State::ReadyForHuman
            )
    }

    fn can_be_worked_on(&self) -> bool {
        self.owner != Owner::Other
            && matches!(
                self.state,
                State::New | State::ReadyForHuman | State::ReadyForAgent | State::Working
            )
    }

    /// `first` is the first stage of the run.
    pub fn can_start(&self, first: Stage) -> bool {
        match first {
            Stage::Triage => self.can_be_triaged(),
            Stage::Rework => self.owner != Owner::Other && self.is_out_for_review(),
            _ => self.can_be_worked_on(),
        }
    }

    /// The `{kind}` of a branch name. GitHub knows no kind but Issue, so the `bug` label decides.
    pub fn branch_kind(&self) -> &'static str {
        let is_bug = match self.place {
            Some(_) => self.kind == "Bug",
            None => self.has_label("bug"),
        };
        if is_bug { "fix" } else { "feat" }
    }

    /// Rows 4 and 5 of the rule list. Rows 0 to 3 are hard evidence and come first. `pending` and
    /// `active` are the state that a run start still on its way, and an unfinished run, give. One
    /// that waits for its first farmhand gives none.
    pub fn with_run(mut self, pending: Option<State>, active: Option<Option<State>>) -> WorkItem {
        self.pending = pending.is_some();
        self.agent_active = active.is_some();
        let outranked = self.is_done() || self.is_out_for_review();
        if let Some(state) = active.flatten().or(pending)
            && !outranked
        {
            self.state = state;
        }
        self
    }
}

/// `torn_down` are the work items whose teardown waits or runs. None of them is a seed. Another
/// person's work item has a plot only for its worktree, whatever its state. An unassigned one in
/// progress has a plot only for its run or its worktree.
pub fn plot_holders(
    items: &[WorkItem],
    torn_down: &BTreeSet<i64>,
    worktrees: &BTreeSet<i64>,
) -> Vec<i64> {
    items
        .iter()
        .filter(|w| match w.state {
            State::Done => false,
            _ if torn_down.contains(&w.number) => true,
            _ if w.owner == Owner::Other => worktrees.contains(&w.number),
            State::Triaging | State::Working | State::Drafted | State::ReadyForMerge => {
                w.owner == Owner::Mine
                    || w.pending
                    || w.agent_active
                    || worktrees.contains(&w.number)
            }
            State::New | State::NeedsInfo | State::ReadyForAgent | State::ReadyForHuman => false,
        })
        .map(|w| w.number)
        .collect()
}

/// Rows 8 to 10 of the rule list.
fn state_with_no_ready_tag(needs_info: bool, in_progress: bool) -> State {
    if needs_info {
        State::NeedsInfo
    } else if in_progress {
        State::Working
    } else {
        State::New
    }
}

/// Where the tracker says a work item is, spelled as Azure DevOps spells its state categories.
#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
pub enum Category {
    Proposed,
    InProgress,
    Resolved,
    Completed,
    Removed,
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Markdown,
    Html,
}

/// What a tracker says about one work item, in the terms of the rule list.
pub struct Facts {
    pub number: i64,
    pub title: String,
    pub url: String,
    pub kind: String,
    pub body: String,
    pub body_format: Format,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub owner: Owner,
    pub category: Category,
    pub pull_requests: Vec<LinkedPullRequest>,
    pub place: Option<Place>,
}

impl Issue {
    fn work_item(self, me: &str) -> Option<WorkItem> {
        derive(self.facts(me))
    }

    fn facts(self, me: &str) -> Facts {
        let assignees: Vec<String> = self.assignees.nodes.into_iter().map(|a| a.login).collect();
        let category = match (self.state.as_str(), self.state_reason.as_deref()) {
            ("CLOSED", Some("NOT_PLANNED" | "DUPLICATE")) => Category::Removed,
            ("CLOSED", _) => Category::Completed,
            _ if assignees.is_empty() => Category::Proposed,
            _ => Category::InProgress,
        };
        let owner = if assignees.iter().any(|a| a == me) {
            Owner::Mine
        } else if assignees.is_empty() {
            Owner::Unassigned
        } else {
            Owner::Other
        };
        let linked = self.closed_by_pull_requests_references.nodes.into_iter();
        let pull_requests = linked.map(|pr| LinkedPullRequest {
            handle: pr.url.clone(),
            url: pr.url,
            ids: None,
            status: match pr.state.as_str() {
                "OPEN" if pr.is_draft => PullRequestStatus::Draft,
                "OPEN" => PullRequestStatus::Published,
                state => PullRequestStatus::Closed {
                    merged: (state == "MERGED").then_some(pr.head_ref_oid),
                },
            },
        });
        Facts {
            number: self.number,
            title: self.title,
            url: self.url,
            kind: "Issue".into(),
            body: self.body,
            body_format: Format::Markdown,
            labels: self.labels.nodes.into_iter().map(|l| l.name).collect(),
            assignees,
            owner,
            category,
            pull_requests: pull_requests.collect(),
            place: None,
        }
    }
}

/// The rule list, rows 0 to 3 and 6 to 10. `with_run` adds rows 4 and 5.
/// `None` is Hidden: the work item appears nowhere.
pub fn derive(facts: Facts) -> Option<WorkItem> {
    (!is_hidden(&facts.labels, facts.category)).then(|| derive_shown(facts))
}

pub fn is_hidden(labels: &[String], category: Category) -> bool {
    category == Category::Removed || labels.iter().any(|l| l == "wontfix")
}

fn is_in_progress(category: Category) -> bool {
    matches!(category, Category::InProgress | Category::Resolved)
}

fn tracked_state(
    category: Category,
    labels: &[String],
    pull_requests: &[LinkedPullRequest],
) -> State {
    let tagged = |tag: &str| labels.iter().any(|l| l == tag);
    let any = |status| pull_requests.iter().any(|pr| pr.status == status);
    if category == Category::Completed {
        State::Done
    } else if any(PullRequestStatus::Draft) {
        State::Drafted
    } else if any(PullRequestStatus::Published) {
        State::ReadyForMerge
    } else if tagged(READY_FOR_HUMAN) {
        State::ReadyForHuman
    } else if tagged(READY_FOR_AGENT) {
        State::ReadyForAgent
    } else {
        state_with_no_ready_tag(tagged("needs-info"), is_in_progress(category))
    }
}

/// For a work item that is not Hidden, or whose state does not matter.
pub fn derive_shown(facts: Facts) -> WorkItem {
    let state = tracked_state(facts.category, &facts.labels, &facts.pull_requests);
    WorkItem {
        number: facts.number,
        title: facts.title,
        url: facts.url,
        kind: facts.kind,
        body: facts.body,
        body_format: facts.body_format,
        agent_active: false,
        pending: false,
        labels: facts.labels,
        assignees: facts.assignees,
        state,
        in_progress: is_in_progress(facts.category),
        category: facts.category,
        owner: facts.owner,
        pull_requests: facts.pull_requests,
        threads: None,
        place: facts.place,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn issue(
        state: &str,
        reason: Option<&str>,
        labels: &[&str],
        assignees: &[&str],
        prs: &[(bool, &str)],
    ) -> Issue {
        serde_json::from_value(json!({
            "number": 7, "title": "T", "url": "https://github.com/o/r/issues/7",
            "state": state, "stateReason": reason,
            "labels": {"nodes": labels.iter().map(|n| json!({"name": n})).collect::<Vec<_>>()},
            "assignees": {"nodes": assignees.iter().map(|l| json!({"login": l})).collect::<Vec<_>>()},
            "closedByPullRequestsReferences": {"nodes": prs.iter()
                .map(|(draft, state)| json!({"isDraft": draft, "state": state,
                    "url": "https://github.com/o/r/pull/8", "headRefOid": "c0ffee"}))
                .collect::<Vec<_>>()},
        }))
        .unwrap()
    }

    fn open(labels: &[&str], assignees: &[&str], prs: &[(bool, &str)]) -> Issue {
        issue("OPEN", None, labels, assignees, prs)
    }

    fn state(issue: Issue) -> Option<State> {
        derive(issue.facts("me")).map(|w| w.state)
    }

    #[test]
    fn row_0_closed_as_not_planned_or_duplicate_or_wontfix_is_hidden() {
        assert_eq!(
            state(issue("CLOSED", Some("NOT_PLANNED"), &[], &[], &[])),
            None
        );
        assert_eq!(
            state(issue("CLOSED", Some("DUPLICATE"), &[], &[], &[])),
            None
        );
        assert_eq!(state(open(&["wontfix"], &[], &[])), None);
    }

    #[test]
    fn row_1_closed_as_completed_or_with_no_reason_is_done() {
        assert_eq!(
            state(issue("CLOSED", Some("COMPLETED"), &[], &[], &[])),
            Some(State::Done)
        );
        assert_eq!(
            state(issue("CLOSED", None, &[], &[], &[])),
            Some(State::Done)
        );
    }

    #[test]
    fn row_2_open_pull_requests_none_a_draft_is_ready_for_merge() {
        assert_eq!(
            state(open(&[], &[], &[(false, "OPEN")])),
            Some(State::ReadyForMerge)
        );
    }

    #[test]
    fn row_3_any_open_draft_pull_request_is_drafted() {
        assert_eq!(
            state(open(&[], &[], &[(false, "OPEN"), (true, "OPEN")])),
            Some(State::Drafted)
        );
    }

    #[test]
    fn rows_4_and_5_a_run_beats_tags_and_assignees_but_not_hard_evidence() {
        for of_run in [State::Working, State::Triaging] {
            let with_run = |issue: Issue| {
                let item = derive(issue.facts("me"))
                    .unwrap()
                    .with_run(None, Some(Some(of_run)));
                assert!(item.agent_active);
                item.state
            };
            for issue in [
                open(&[], &[], &[]),
                open(&["needs-info"], &["me"], &[]),
                open(&["ready-for-human"], &[], &[]),
                open(&[], &["me"], &[]),
            ] {
                assert_eq!(with_run(issue), of_run);
            }
            assert_eq!(with_run(open(&[], &[], &[(true, "OPEN")])), State::Drafted);
            assert_eq!(with_run(issue("CLOSED", None, &[], &[], &[])), State::Done);
        }
    }

    #[test]
    fn a_move_leads_where_the_rule_list_puts_what_is_left() {
        let target = |labels: &[&str], assignees: &[&str], action| {
            let item = open(labels, assignees, &[]).work_item("me").unwrap();
            item.target_of(action)
        };
        let ready = "ready-for-agent";
        assert_eq!(target(&[ready], &[], Action::New), Some(State::New));
        assert_eq!(target(&[ready], &["me"], Action::New), Some(State::Working));
        assert_eq!(
            target(&[ready, "needs-info"], &[], Action::New),
            Some(State::NeedsInfo)
        );
        assert_eq!(target(&[], &["me"], Action::SendBack), Some(State::New));
        assert_eq!(
            target(&["needs-info"], &["me"], Action::SendBack),
            Some(State::NeedsInfo)
        );
        assert_eq!(
            target(&[], &["me", "octocat"], Action::SendBack),
            Some(State::Working)
        );
    }

    #[test]
    fn a_bug_gets_a_fix_branch_and_anything_else_a_feat_branch() {
        let kind = |labels| {
            derive(open(labels, &[], &[]).facts("me"))
                .unwrap()
                .branch_kind()
        };
        assert_eq!(kind(&["bug", "ready-for-agent"]), "fix");
        assert_eq!(kind(&["enhancement"]), "feat");
    }

    #[test]
    fn rows_6_to_8_triage_tags() {
        assert_eq!(
            state(open(&["ready-for-human"], &[], &[])),
            Some(State::ReadyForHuman)
        );
        assert_eq!(
            state(open(&["ready-for-agent"], &[], &[])),
            Some(State::ReadyForAgent)
        );
        assert_eq!(
            state(open(&["needs-info"], &[], &[])),
            Some(State::NeedsInfo)
        );
    }

    #[test]
    fn row_9_open_and_assigned_is_working() {
        assert_eq!(state(open(&[], &["someone"], &[])), Some(State::Working));
    }

    #[test]
    fn row_10_everything_else_is_new() {
        assert_eq!(state(open(&[], &[], &[])), Some(State::New));
        assert_eq!(
            state(open(&["needs-triage", "bug"], &[], &[])),
            Some(State::New)
        );
    }

    #[test]
    fn hidden_outranks_done_and_pull_requests() {
        assert_eq!(
            state(issue("CLOSED", Some("COMPLETED"), &["wontfix"], &[], &[])),
            None
        );
        assert_eq!(state(open(&["wontfix"], &[], &[(false, "OPEN")])), None);
    }

    #[test]
    fn hard_evidence_beats_a_tag() {
        assert_eq!(
            state(issue(
                "CLOSED",
                Some("COMPLETED"),
                &["needs-info"],
                &[],
                &[]
            )),
            Some(State::Done)
        );
        assert_eq!(
            state(open(&["ready-for-agent"], &[], &[(true, "OPEN")])),
            Some(State::Drafted)
        );
    }

    #[test]
    fn a_tag_beats_the_bare_tracker_state() {
        assert_eq!(
            state(open(&["needs-info"], &["me"], &[])),
            Some(State::NeedsInfo)
        );
        assert_eq!(
            state(open(&["ready-for-agent"], &["someone"], &[])),
            Some(State::ReadyForAgent)
        );
    }

    #[test]
    fn several_triage_tags_the_furthest_wins() {
        assert_eq!(
            state(open(
                &["needs-info", "ready-for-agent", "ready-for-human"],
                &[],
                &[]
            )),
            Some(State::ReadyForHuman)
        );
        assert_eq!(
            state(open(&["needs-info", "ready-for-agent"], &[], &[])),
            Some(State::ReadyForAgent)
        );
    }

    #[test]
    fn only_open_pull_requests_count() {
        assert_eq!(
            state(open(&[], &[], &[(false, "MERGED")])),
            Some(State::New)
        );
        assert_eq!(
            state(open(
                &["needs-info"],
                &[],
                &[(true, "CLOSED"), (false, "OPEN")]
            )),
            Some(State::ReadyForMerge)
        );
    }

    #[test]
    fn a_tag_ends_a_working_run_and_never_a_triage_run() {
        for (tag, is_over) in [("wontfix", true), (READY_FOR_HUMAN, false)] {
            let item = derive_shown(open(&[tag], &["me"], &[]).facts("me"));
            let edit = item.edit_that_ends_a_run(false, false).unwrap();
            assert!(edit.what.contains(tag) && edit.is_over == is_over);
            assert_eq!(item.edit_that_ends_a_run(true, false), None);
        }
    }

    #[test]
    fn an_unassigned_work_item_in_progress_has_a_plot_only_for_its_run_or_worktree() {
        let drafted =
            |assignees: &[&str]| derive_shown(open(&[], assignees, &[(true, "OPEN")]).facts("me"));
        let (none, its_worktree) = (BTreeSet::new(), BTreeSet::from([7]));
        let holds = |item: WorkItem, worktrees| !plot_holders(&[item], &none, worktrees).is_empty();
        assert!(holds(drafted(&["me"]), &none));
        assert!(!holds(drafted(&[]), &none));
        assert!(holds(drafted(&[]), &its_worktree));
        assert!(holds(drafted(&[]).with_run(None, Some(None)), &none));
        assert!(holds(
            drafted(&[]).with_run(Some(State::Drafted), None),
            &none
        ));
    }

    #[test]
    fn ownership_is_mine_unassigned_or_other() {
        let owner =
            |assignees: &[&str]| derive(open(&[], assignees, &[]).facts("me")).unwrap().owner;
        assert_eq!(owner(&[]), Owner::Unassigned);
        assert_eq!(owner(&["someone"]), Owner::Other);
        assert_eq!(owner(&["someone", "me"]), Owner::Mine);
    }
}
