use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::azure::{Board, Scope, start_move};
use crate::holds::Holds;
use crate::plots::{Plots, settle};
use crate::projects::{
    AppState, Failure, Project, gh, host_and_path, refuse, run_command, run_tracker,
};
use crate::runs::ListedRun;
use crate::runs::{clip, outside, teardown};
use crate::stages::Stage;
use crate::tracker_writes;
use crate::work_items::{
    Discussion, Facts, ItemComment, LinkedPullRequest, Owner, PullRequestStatus, Related, Thread,
    WorkItem, derive, derive_shown, from_issue, from_pages, issue_comments, plot_holders,
    related_issues, review_threads,
};

#[cfg(test)]
mod live;

const ISSUES_QUERY: &str = include_str!("github_issues.graphql");
pub const RELEASE: &[&str] = &["--remove-assignee", "@me"];

#[derive(Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Waiting,
    Failed,
    Ok,
}

/// The latest poll of one project. Only its plots are stored. Any status but `Ok` is the stale mark.
/// The work items hold tracker facts alone, with every linked pull request, since `replace` passes
/// them on to other projects. `Holds::own` leaves out those of others, and `with_runs` puts the
/// factory's runs on top.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PollResult {
    #[serde(skip)]
    tracker: Tracker,
    /// Counts `replace` calls, so a poll that began before one is dropped as outdated.
    #[serde(skip)]
    replaced: u64,
    #[serde(skip)]
    error: Option<String>,
    status: Status,
    /// From the start of a poll, or from the command that asks for one, to its end.
    reading: bool,
    work_items: Option<Vec<WorkItem>>,
    plots: Plots,
    /// By work item number. Empty until `with_runs`.
    runs: BTreeMap<i64, Vec<ListedRun>>,
    /// The same, for the work items whose folder of a working run is there, or whose teardown is not
    /// over yet.
    worktrees: BTreeMap<i64, ListedWorktree>,
    /// The work items whose unasked teardown the last look put off, because of `Holds::awaited`, each
    /// with its merged pull requests: the last commit of each, by handle.
    #[serde(skip)]
    held_back: BTreeMap<i64, BTreeMap<String, String>>,
    removal_blockers: Vec<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ListedWorktree {
    tearing_down: bool,
    /// The teardown is a skill and has no farmhand yet.
    waiting: bool,
    /// The projects whose first good poll an unasked teardown waits for.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    waits_for: BTreeSet<String>,
}

impl PollResult {
    pub fn has_plot(&self, number: i64) -> bool {
        self.plots.contains(&Some(number))
    }

    /// As the last good poll had it, with the pull requests of every project.
    pub fn listed(&self, number: i64) -> Option<&WorkItem> {
        let mut items = self.work_items.as_ref()?.iter();
        items.find(|item| item.number == number)
    }

    /// The pull requests of every work item that the last good poll listed. `None` before that one.
    pub fn linked(&self) -> Option<BTreeMap<i64, Vec<LinkedPullRequest>>> {
        let items = self.work_items.as_ref()?.iter();
        let linked = items.map(|item| (item.number, item.pull_requests.clone()));
        Some(linked.collect())
    }

    fn waiting(tracker: Tracker, plots: Plots) -> PollResult {
        PollResult {
            tracker,
            replaced: 0,
            error: None,
            status: Status::Waiting,
            reading: true,
            work_items: None,
            plots,
            runs: BTreeMap::new(),
            worktrees: BTreeMap::new(),
            held_back: BTreeMap::new(),
            removal_blockers: vec![],
        }
    }

    /// With the moves on their way too. The plots leave those out: a move that fails has to find its
    /// work item in its old place.
    pub fn with_runs(mut self, state: &AppState, holds: &Holds, id: i64) -> PollResult {
        self.work_items = self.work_items.map(|items| {
            let items = with_runs(state, holds, id, items);
            let moving = state.moving.lock().unwrap();
            let shown = |item: WorkItem| match moving.get(&(id, item.number)) {
                Some(target) => item.moving_to(*target),
                None => item,
            };
            items.into_iter().map(shown).collect()
        });
        let worktrees = state.worktrees(id);
        self.runs = state.listed_runs(id, &worktrees);
        let torn_down = state.torn_down(id);
        let in_line = state.numbers_in_line(id);
        let listed = worktrees.union(&torn_down).map(|number| {
            let tearing_down = torn_down.contains(number);
            let held_back = self.held_back.get(number);
            let waits_for = held_back
                .filter(|_| !tearing_down && state.can_tear_down_unasked(id, *number))
                .map(|merged| holds.awaited(id, *number, merged));
            let listed = ListedWorktree {
                tearing_down,
                waiting: tearing_down && in_line.contains(number),
                waits_for: waits_for.unwrap_or_default(),
            };
            (*number, listed)
        });
        self.worktrees = listed.collect();
        self.removal_blockers = state.removal_blockers(id);
        self
    }
}

/// Without the work items that another project holds.
fn with_runs(state: &AppState, holds: &Holds, id: i64, items: Vec<WorkItem>) -> Vec<WorkItem> {
    let planting = state.planting.lock().unwrap();
    let runs = state.unfinished_runs(id);
    items
        .into_iter()
        .filter(|item| holds.elsewhere(id, item.number).is_none())
        .map(|item| {
            let pending = planting.get(&(id, item.number)).map(|p| p.state);
            let active = runs.get(&item.number).copied();
            holds.own(id, item).with_run(pending, active)
        })
        .collect()
}

/// Polls one project until it is gone. The sleep follows the poll, so polls never overlap.
pub fn start(state: &Arc<AppState>, id: i64, tracker: Tracker) {
    let poll = PollResult::waiting(tracker, state.plots(id));
    state.polls.lock().unwrap().insert(id, poll);
    let repoll = Arc::new(Notify::new());
    state.repoll.lock().unwrap().insert(id, repoll.clone());
    let state = state.clone();
    tokio::spawn(async move {
        while let Some(tracker) = state.tracker(id) {
            let replaced = begin(&state, id);
            let begun = state.begun_runs(id);
            state.learn_repository(id).await;
            let result = match tracker.read_all(&kept(&state, id)).await {
                Ok(mut items) => {
                    let read = read_threads(&state, id, &tracker, &mut items).await;
                    read.map(|()| items)
                }
                failed => failed,
            };
            if let Err(e) = &result {
                eprintln!("poll of project {id} failed: {e}");
            }
            if record(&state, id, &tracker, replaced, result) {
                // First, since the teardown Notice says why the run was stopped.
                outside::stop_edited(&state, id, begun).await;
                teardown::look_after(&state, id).await;
                tokio::select! {
                    () = tokio::time::sleep(state.poll_interval) => {}
                    () = repoll.notified() => {}
                }
            }
        }
    });
}

fn begin(state: &AppState, id: i64) -> Option<u64> {
    let mut polls = state.polls.lock().unwrap();
    let poll = polls.get_mut(&id)?;
    poll.reading = true;
    let _ = state.changes.send(());
    Some(poll.replaced)
}

/// For a new tracker scope: the next poll starts at once. The plots go, unless only the iteration
/// is new: what is planted then stays until it is done, as it does when a sprint ends.
pub fn reset(state: &AppState, id: i64, tracker: Tracker, keep_plots: bool) {
    let mut polls = state.polls.lock().unwrap();
    if !polls.contains_key(&id) {
        return; // A removal can end between the save and here.
    }
    let plots = if keep_plots {
        state.plots(id)
    } else {
        vec![None]
    };
    let poll = PollResult::waiting(tracker, plots);
    store_plots(state, id, &poll.plots);
    polls.insert(id, poll);
    settle_all(state, &mut polls);
    poll_now(state, id);
}

fn poll_now(state: &AppState, id: i64) {
    if let Some(repoll) = state.repoll.lock().unwrap().get(&id) {
        repoll.notify_one();
    }
}

fn store_plots(state: &AppState, id: i64, plots: &[Option<i64>]) {
    if let Err(e) = state.save_plots(id, plots) {
        eprintln!("could not store the plots of project {id}: {e}");
    }
}

/// Of every project, since a work item that one of them holds has no plot in the others.
pub fn settle_all(state: &AppState, polls: &mut BTreeMap<i64, PollResult>) {
    let holds = state.holds(polls);
    for (id, poll) in polls {
        settle_plots(state, &holds, *id, poll);
    }
}

fn settle_plots(state: &AppState, holds: &Holds, id: i64, poll: &mut PollResult) {
    let Some(items) = poll.work_items.clone() else {
        return;
    };
    let holders = plot_holders(
        &with_runs(state, holds, id, items),
        &state.torn_down(id),
        &state.worktrees(id),
    );
    let plots = settle(&poll.plots, &holders);
    if plots != poll.plots {
        store_plots(state, id, &plots);
        poll.plots = plots;
    }
}

/// After a failed poll the last work items stay. A poll of an old tracker scope is dropped.
/// `false` when a `replace` outdated the poll, so the project needs a new read at once.
fn record(
    state: &AppState,
    id: i64,
    tracker: &Tracker,
    replaced: Option<u64>,
    work_items: Result<Vec<WorkItem>, String>,
) -> bool {
    let mut polls = state.polls.lock().unwrap();
    let Some(poll) = polls.get_mut(&id).filter(|p| p.tracker == *tracker) else {
        return true;
    };
    if Some(poll.replaced) != replaced {
        return false;
    }
    if let Err(e) = state.report_poll(id, work_items.as_ref().err().map(String::as_str)) {
        eprintln!("could not store the poll notice of project {id}: {e}");
    }
    poll.reading = false;
    poll.error = work_items.as_ref().err().cloned();
    match work_items {
        Ok(items) => {
            poll.status = Status::Ok;
            poll.work_items = Some(items);
            settle_all(state, &mut polls);
        }
        Err(_) => poll.status = Status::Failed,
    }
    let _ = state.changes.send(());
    true
}

fn replaced(state: &AppState, id: i64) -> Option<u64> {
    state.polls.lock().unwrap().get(&id).map(|p| p.replaced)
}

/// Not after a change of the tracker scope during the look: another organization can have the same
/// pull request numbers.
pub fn hold_back(
    state: &AppState,
    id: i64,
    tracker: &Tracker,
    held_back: BTreeMap<i64, BTreeMap<String, String>>,
) {
    let mut polls = state.polls.lock().unwrap();
    let poll = polls.get_mut(&id).filter(|p| p.tracker == *tracker);
    if let Some(poll) = poll.filter(|p| p.held_back != held_back) {
        poll.held_back = held_back;
        let _ = state.changes.send(());
    }
}

pub fn held_back(state: &AppState, id: i64, number: i64) -> BTreeMap<String, String> {
    let polls = state.polls.lock().unwrap();
    let held_back = polls.get(&id).and_then(|p| p.held_back.get(&number));
    held_back.cloned().unwrap_or_default()
}

/// At once, since the look can go on for long and its teardown can end before that.
pub fn let_go(state: &AppState, id: i64, number: i64) {
    let mut polls = state.polls.lock().unwrap();
    if let Some(poll) = polls.get_mut(&id)
        && poll.held_back.remove(&number).is_some()
    {
        let _ = state.changes.send(());
    }
}

/// `None` for a project that is not polled.
pub fn status(state: &AppState, id: i64) -> Option<Status> {
    state.polls.lock().unwrap().get(&id).map(|p| p.status)
}

pub fn taken_by(state: &AppState, id: i64, number: i64) -> Option<String> {
    last_read(state, id, number)?.taken_by()
}

/// The tracker of the latest poll with those work items of `numbers` that it lists, as the project
/// counts them, and the holds that it counts by. `None` after a failed one.
pub fn latest(
    state: &AppState,
    id: i64,
    numbers: &BTreeSet<i64>,
) -> Option<(Tracker, BTreeMap<i64, WorkItem>, Holds)> {
    let polls = state.polls.lock().unwrap();
    let poll = polls.get(&id).filter(|p| p.status == Status::Ok)?;
    let items = poll.work_items.as_ref()?.iter();
    let wanted = items.filter(|item| numbers.contains(&item.number));
    let holds = state.holds(&polls);
    let items = wanted.map(|item| (item.number, holds.own(id, item.clone())));
    Some((poll.tracker.clone(), items.collect(), holds))
}

/// The work items on a plot, with an unfinished run or with a worktree, which an Azure DevOps poll
/// reads even when they have left the scope.
pub fn kept(state: &AppState, id: i64) -> Vec<i64> {
    let mut kept: BTreeSet<i64> = state.unfinished_runs(id).into_keys().collect();
    kept.extend(state.worktrees(id));
    let polls = state.polls.lock().unwrap();
    let plots = polls.get(&id).into_iter().flat_map(|p| &p.plots);
    kept.extend(plots.copied().flatten());
    kept.into_iter().collect()
}

/// Derives again after a run changed, with the tracker facts at hand.
pub fn refresh(state: &AppState, id: i64) {
    let mut polls = state.polls.lock().unwrap();
    if polls.contains_key(&id) {
        settle_all(state, &mut polls);
    }
    drop(polls);
    let _ = state.changes.send(());
}

/// Swaps in fresh facts of one work item, from a read with `kept`, and before `Holds::own`. `None`
/// is Hidden. The caller refreshes. The other projects that list it get the facts too, so that it is
/// in the right state there once it is let go.
pub fn replace(
    state: &AppState,
    id: i64,
    tracker: &Tracker,
    number: i64,
    kept: &[i64],
    item: Option<WorkItem>,
) {
    let mut polls = state.polls.lock().unwrap();
    let url = tracker.url_of(number);
    // Not the whole tracker: a run has no scope, and the project may have a new one.
    let same_item = |p: &PollResult| p.tracker.url_of(number).eq_ignore_ascii_case(&url);
    // Any other `None` can also be a work item outside the Azure DevOps scope of this project alone.
    let is_gone = matches!(tracker, Tracker::GitHub(_)) || kept.contains(&number);
    if item.is_some() || is_gone {
        for (_, other) in polls.iter_mut().filter(|(o, p)| **o != id && same_item(p)) {
            let Some(items) = other.work_items.as_mut() else {
                continue;
            };
            let Some(place) = items.iter().position(|w| w.number == number) else {
                continue;
            };
            let old = items.remove(place);
            if let Some(mut fresh) = item.clone() {
                // Each project reads those of its own pull request.
                fresh.threads = old.threads;
                items.insert(place, fresh);
            }
            other.replaced += 1;
        }
    }
    let Some(poll) = polls.get_mut(&id).filter(|p| same_item(p)) else {
        return;
    };
    poll.replaced += 1;
    let Some(items) = poll.work_items.as_mut() else {
        return;
    };
    let place = items.iter().position(|w| w.number == number);
    match (place, item) {
        (Some(place), Some(item)) => items[place] = item,
        (Some(place), None) => {
            items.remove(place);
        }
        (None, Some(item)) => items.push(item),
        (None, None) => {}
    }
}

// shortcut: one call after the other, about half a second each; run them side by side once a project
// has dozens of open pull requests.
async fn read_threads(
    state: &AppState,
    id: i64,
    tracker: &Tracker,
    items: &mut [WorkItem],
) -> Result<(), String> {
    for item in items.iter_mut().filter(|item| item.is_out_for_review()) {
        if let Some((link, repo_url)) = state.opened_pull_request(id, item.number) {
            item.threads = tracker.threads(item, &link, &repo_url).await?;
        }
    }
    Ok(())
}

/// One work item as a poll has it, for `replace`.
pub async fn read_one(
    state: &AppState,
    id: i64,
    tracker: &Tracker,
    number: i64,
    kept: &[i64],
) -> Result<Option<WorkItem>, String> {
    let mut item = tracker.read_one(number, kept).await?;
    read_threads(state, id, tracker, item.as_mut_slice()).await?;
    Ok(item)
}

/// As the last good poll had it, also after a failed one. `None` while another project holds it.
pub fn last_read(state: &AppState, id: i64, number: i64) -> Option<WorkItem> {
    let polls = state.polls.lock().unwrap();
    let holds = state.holds(&polls);
    if holds.elsewhere(id, number).is_some() {
        return None;
    }
    let item = polls.get(&id)?.listed(number)?;
    Some(holds.own(id, item.clone()))
}

/// `Holds::check_guess`, by the last good poll of the project.
pub fn check_guess(
    polls: &BTreeMap<i64, PollResult>,
    holds: &Holds,
    (id, number): (i64, i64),
) -> Result<(), Failure> {
    let item = polls.get(&id).and_then(|poll| poll.listed(number));
    item.map_or(Ok(()), |item| holds.check_guess(id, item))
}

pub fn on_board(state: &AppState, id: i64, number: i64) -> Result<(Tracker, WorkItem), Failure> {
    let found = state.tracker(id).zip(last_read(state, id, number));
    let message = || format!("#{number} is not on the board");
    found.ok_or_else(|| refuse(StatusCode::NOT_FOUND, message()))
}

/// The Overview tab reads this when the dev opens it, and never with a poll.
pub async fn list_related(
    State(state): State<Arc<AppState>>,
    UrlPath((id, number)): UrlPath<(i64, i64)>,
) -> Result<Json<Vec<Related>>, Failure> {
    let (tracker, item) = on_board(&state, id, number)?;
    let related = tracker.related(&item).await;
    related
        .map(Json)
        .map_err(|e| refuse(StatusCode::BAD_GATEWAY, e))
}

/// Brings in what was written to one work item, ahead of the next poll. The caller refreshes.
pub async fn reread(state: &AppState, id: i64, tracker: &Tracker, number: i64) {
    let kept = [number];
    match read_one(state, id, tracker, number, &kept).await {
        Ok(item) => replace(state, id, tracker, number, &kept, item),
        Err(e) => {
            eprintln!("could not read #{number} of project {id} again: {e}");
            poll_now(state, id);
        }
    }
}

/// Refresh in the detail pane: one read of one work item, outside the project's timer.
pub async fn refresh_one(
    State(state): State<Arc<AppState>>,
    UrlPath((id, number)): UrlPath<(i64, i64)>,
    // Unread: only a JSON request makes the browser stop another site from sending it.
    _: Json<Value>,
) -> Result<Json<Value>, Failure> {
    let tracker = state
        .tracker(id)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such project"))?;
    state.check_not_removing(id)?;
    let failed = |e| refuse(StatusCode::BAD_GATEWAY, e);
    // A run that ended during the read brought newer facts, so read again.
    let (kept, item) = loop {
        let before = replaced(&state, id);
        let kept = kept(&state, id);
        let item = read_one(&state, id, &tracker, number, &kept)
            .await
            .map_err(failed)?;
        if replaced(&state, id) == before {
            break (kept, item);
        }
    };
    replace(&state, id, &tracker, number, &kept, item);
    refresh(&state, id);
    Ok(Json(json!({})))
}

/// Refresh in the top bar: the project's next poll starts now. During a poll it waits for that one.
pub async fn refresh_project(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<i64>,
    // Unread: only a JSON request makes the browser stop another site from sending it.
    _: Json<Value>,
) -> Result<Json<Value>, Failure> {
    let no_project = || refuse(StatusCode::NOT_FOUND, "no such project");
    let mut changes = state.changes.subscribe();
    {
        let mut polls = state.polls.lock().unwrap();
        let poll = polls.get_mut(&id).ok_or_else(no_project)?;
        state.check_not_removing(id)?;
        if !poll.reading {
            poll.reading = true;
            let _ = state.changes.send(());
            poll_now(&state, id);
        }
    }
    loop {
        {
            let polls = state.polls.lock().unwrap();
            let poll = polls.get(&id).ok_or_else(no_project)?;
            if !poll.reading {
                let failed = poll
                    .error
                    .clone()
                    .map(|e| refuse(StatusCode::BAD_GATEWAY, e));
                return failed.map_or(Ok(Json(json!({}))), Err);
            }
        }
        // An error is only that it missed some.
        let _ = changes.recv().await;
    }
}

/// What a run start wrote, so that one that fails can take it back.
#[derive(Default, Serialize, Deserialize)]
pub struct StartWrites {
    pub claimed: bool,
    /// The ready tags that it removed.
    pub untagged: Vec<String>,
    /// From one state to another. Only on Azure DevOps.
    pub moved: Option<(String, String)>,
}

/// The tracker scope that a project reads.
#[derive(Clone, PartialEq)]
pub enum Tracker {
    GitHub(Repo),
    AzureDevOps(Board),
}

impl Tracker {
    /// `None` is a Tracker URL that no save lets through.
    pub fn of(project: &Project) -> Option<Tracker> {
        Tracker::at(&project.tracker_url, &project.scope)
    }

    /// The host in `url` says which tracker it is.
    pub fn at(url: &str, scope: &Scope) -> Option<Tracker> {
        let board = Board::of(url, scope.clone()).map(Tracker::AzureDevOps);
        board.or_else(|| Repo::of(url).map(Tracker::GitHub))
    }

    pub fn url_of(&self, number: i64) -> String {
        match self {
            Tracker::GitHub(repo) => {
                format!("https://github.com/{}/issues/{number}", repo.path())
            }
            Tracker::AzureDevOps(board) => board.url_of(number),
        }
    }

    /// As part of a folder name and of a git ref. Setup scripts make host names of it, so it has only
    /// lowercase letters, digits and single hyphens.
    pub fn slug(&self) -> String {
        let name = match self {
            Tracker::GitHub(repo) => repo.path(),
            Tracker::AzureDevOps(board) => format!("{}/{}", board.organization, board.project),
        };
        let name = name.to_ascii_lowercase();
        let words = name.split(|c: char| !c.is_ascii_alphanumeric());
        let words: Vec<_> = words.filter(|w| !w.is_empty()).collect();
        words.join("-")
    }

    /// All that `start_writes` is about to write.
    pub fn plan_writes(&self, item: &WorkItem, first: Stage) -> Result<StartWrites, String> {
        Ok(StartWrites {
            claimed: item.owner == Owner::Unassigned,
            untagged: item.ready_tags().into_iter().map(String::from).collect(),
            moved: match self {
                Tracker::GitHub(_) => None,
                Tracker::AzureDevOps(_) => start_move(item, first)?,
            },
        })
    }

    /// `own` is as in `Board::start_writes`. GitHub has no conflict to read the work item again after.
    pub async fn start_writes(
        &self,
        item: &WorkItem,
        first: Stage,
        written: &mut StartWrites,
        own: impl Fn(&WorkItem) -> Option<WorkItem>,
    ) -> Result<(), String> {
        match self {
            Tracker::GitHub(repo) => repo.start_writes(item, written).await,
            Tracker::AzureDevOps(board) => board.start_writes(item, first, written, own).await,
        }
    }

    pub async fn undo_start(&self, number: i64, written: &StartWrites) -> Result<(), String> {
        match self {
            Tracker::GitHub(repo) => repo.undo_start(number, written).await,
            Tracker::AzureDevOps(board) => board.undo_start(number, written).await,
        }
    }

    pub async fn release(&self, number: i64) -> Result<(), String> {
        match self {
            Tracker::GitHub(repo) => repo.edit(number, RELEASE).await.map(drop),
            Tracker::AzureDevOps(board) => board.release(number).await,
        }
    }

    async fn read_all(&self, kept: &[i64]) -> Result<Vec<WorkItem>, String> {
        match self {
            Tracker::GitHub(repo) => repo.read_issues().await,
            Tracker::AzureDevOps(board) => board.read(kept, None).await,
        }
    }

    /// `None` is Hidden, or outside the scope.
    pub async fn read_one(&self, number: i64, kept: &[i64]) -> Result<Option<WorkItem>, String> {
        match self {
            Tracker::GitHub(repo) => repo.read_issue(number).await.map(derive),
            Tracker::AzureDevOps(board) => Ok(board.read(kept, Some(number)).await?.pop()),
        }
    }

    /// Reads a Hidden one too, wherever it is in the project. `None` is gone.
    pub async fn read_any(&self, number: i64) -> Result<Option<WorkItem>, String> {
        match self {
            Tracker::GitHub(repo) => Ok(Some(derive_shown(repo.read_issue(number).await?))),
            Tracker::AzureDevOps(board) => board.read_any(number).await,
        }
    }

    /// The unresolved review threads of the pull request at `link`, which an agent wrote. `None`
    /// unless it is an open one of `item`, in the repository at `repo_url`.
    async fn threads(
        &self,
        item: &WorkItem,
        link: &str,
        repo_url: &str,
    ) -> Result<Option<Vec<Thread>>, String> {
        match self {
            Tracker::GitHub(_) => match Repo::of(repo_url) {
                Some(repo) => repo.threads(item, link).await,
                None => Ok(None),
            },
            Tracker::AzureDevOps(board) => board.threads(item, link, repo_url).await,
        }
    }

    /// Every comment of a work item.
    pub async fn comments(&self, number: i64) -> Result<Vec<ItemComment>, String> {
        match self {
            Tracker::GitHub(repo) => repo.comments(number).await,
            Tracker::AzureDevOps(board) => board.comments(number).await,
        }
    }

    /// The work items that the tracker relates to `item`, by kind. Azure DevOps has the links from the
    /// last read of `item`, and GitHub reads them now.
    pub async fn related(&self, item: &WorkItem) -> Result<Vec<Related>, String> {
        match self {
            Tracker::GitHub(repo) => repo.related(item.number).await,
            Tracker::AzureDevOps(board) => board.related(item).await,
        }
    }

    /// The last commit of each closed pull request. `None` is one that was closed without a merge.
    pub async fn merges(&self, item: &WorkItem) -> Result<Vec<Option<String>>, String> {
        let mut merges = vec![];
        for pull_request in item.closed_pull_requests() {
            merges.push(self.merge(pull_request).await?);
        }
        Ok(merges)
    }

    /// The last commit of a merged pull request. `None` is one that is open or was closed without a
    /// merge.
    pub async fn merge(&self, pull_request: &LinkedPullRequest) -> Result<Option<String>, String> {
        match (self, &pull_request.status) {
            (Tracker::AzureDevOps(board), PullRequestStatus::Closed { .. }) => {
                board.merged(&pull_request.handle).await
            }
            (_, PullRequestStatus::Closed { merged }) => Ok(merged.clone()),
            _ => Ok(None),
        }
    }
}

/// A GitHub repository, as the tracker of a project or of a run.
#[derive(Clone, PartialEq)]
pub struct Repo {
    owner: String,
    name: String,
}

impl Repo {
    pub fn of(tracker_url: &str) -> Option<Repo> {
        let (_, repo) = host_and_path(tracker_url)?;
        let (owner, name) = repo.split_once('/')?;
        Some(Repo {
            owner: owner.into(),
            name: name.into(),
        })
    }

    pub fn path(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    async fn query(&self, operation: &str, options: &[&str]) -> Result<String, String> {
        let owner = format!("owner={}", self.owner);
        let name = format!("name={}", self.name);
        let operation = format!("operationName={operation}");
        let query = format!("query={ISSUES_QUERY}");
        let mut args = vec!["api", "graphql"];
        args.extend(options);
        args.extend(["-f", &owner, "-f", &name, "-f", &operation, "-f", &query]);
        gh(&args).await
    }

    // shortcut: a full read of every issue each poll (1 GraphQL point per 100 issues), no changed-since; fine for one dev's repos.
    async fn read_issues(&self) -> Result<Vec<WorkItem>, String> {
        let out = self.query("Issues", &["--paginate", "--slurp"]).await?;
        from_pages(&out).map_err(|e| format!("unexpected poll output: {e}"))
    }

    async fn read_issue(&self, number: i64) -> Result<Facts, String> {
        let number = format!("number={number}");
        let out = self.query("OneIssue", &["-F", &number]).await?;
        from_issue(&out).map_err(|e| format!("unexpected issue output: {e}"))
    }

    /// See `Tracker::threads`.
    async fn threads(self, item: &WorkItem, link: &str) -> Result<Option<Vec<Thread>>, String> {
        let number_in = |url: &str| url.rsplit('/').next().map(String::from);
        let number = number_in(link.trim_end_matches('/'));
        // Here, so nothing is asked about one that is closed or on another repository.
        if item
            .open_pull_request(|url| number_in(url) == number)
            .is_none()
        {
            return Ok(None);
        }
        let Ok((repo, number)) = clip::on_github(self, link).await? else {
            return Ok(None);
        };
        let (url, threads) = repo.review_threads(&number.to_string()).await?;
        let unresolved = threads.into_iter().filter(|t| !t.resolved);
        let is_open = item.open_pull_request(|open| open == url).is_some();
        Ok(is_open.then(|| unresolved.map(|t| t.thread).collect()))
    }

    pub async fn review_threads(&self, number: &str) -> Result<(String, Vec<Discussion>), String> {
        let number = format!("number={number}");
        let options = ["--paginate", "--slurp", "-F", &number];
        let out = self.query("ReviewThreads", &options).await?;
        review_threads(&out).map_err(|e| format!("unexpected review threads output: {e}"))
    }

    async fn comments(&self, number: i64) -> Result<Vec<ItemComment>, String> {
        let number = format!("number={number}");
        let options = ["--paginate", "--slurp", "-F", &number];
        let out = self.query("IssueComments", &options).await?;
        issue_comments(&out).map_err(|e| format!("unexpected comments output: {e}"))
    }

    async fn related(&self, number: i64) -> Result<Vec<Related>, String> {
        let number = format!("number={number}");
        let out = self.query("RelatedIssues", &["-F", &number]).await?;
        related_issues(&out).map_err(|e| format!("unexpected related issues output: {e}"))
    }

    /// Each write counts before its answer: one that fails can have gone through all the same.
    async fn start_writes(&self, item: &WorkItem, written: &mut StartWrites) -> Result<(), String> {
        if item.owner == Owner::Unassigned {
            let claim = ["--add-assignee", "@me"];
            written.claimed = true;
            written.claimed = self.edit(item.number, &claim).await?;
        }
        let ready_tags = item.ready_tags();
        if !ready_tags.is_empty() {
            let untag = ["--remove-label", &ready_tags.join(",")];
            written.untagged = ready_tags.into_iter().map(String::from).collect();
            if !self.edit(item.number, &untag).await? {
                written.untagged.clear();
            }
        }
        Ok(())
    }

    async fn undo_start(&self, number: i64, written: &StartWrites) -> Result<(), String> {
        let released = if written.claimed {
            self.edit(number, RELEASE).await
        } else {
            Ok(true)
        };
        let retagged = if written.untagged.is_empty() {
            Ok(true)
        } else {
            let retag = ["--add-label", &written.untagged.join(",")];
            self.edit(number, &retag).await
        };
        released.and(retagged).map(drop)
    }

    /// See `write`.
    pub async fn edit(&self, number: i64, change: &[&str]) -> Result<bool, String> {
        let (number, repo) = (number.to_string(), self.path());
        let mut args = vec!["issue", "edit", &number, "--repo", &repo];
        args.extend(change);
        write(&args).await
    }

    /// Where GitHub has it now, since a renamed or transferred repository still answers to its old name.
    pub async fn present(&self) -> Result<Repo, String> {
        let path = self.path();
        let url = gh(&["repo", "view", &path, "--json", "url", "--jq", ".url"]).await?;
        Repo::of(url.trim()).ok_or_else(|| format!("unexpected gh output: {url}"))
    }

    // No alt text: `gh` refuses one on a video.
    pub async fn post_clip(
        &self,
        pull_request: u64,
        text: &str,
        clip: &Path,
    ) -> Result<(), String> {
        let (number, repo) = (pull_request.to_string(), self.path());
        let clip = clip.display().to_string();
        let mut args = vec!["pr", "comment", &number, "--repo", &repo];
        args.extend(["--body", text, "--attach", &clip]);
        // Not through `gh()`, since an upload can take longer than its time limit.
        write_by(&args, run_command("gh", &args)).await.map(drop)
    }
}

/// Leaves the thread as open as it was. `false` when tracker writes are off.
pub async fn reply(thread: &str, text: &str) -> Result<bool, String> {
    if !tracker_writes::allow(&format!("a reply in the thread {thread}")) {
        return Ok(false);
    }
    let query = format!("query={}", include_str!("github_reply.graphql"));
    let thread = format!("thread={thread}");
    let args = [
        "api", "graphql", "-f", &query, "-f", &thread, "-F", "body=@-",
    ];
    run_tracker("gh", &args, text).await.map(|_| true)
}

/// `false` when tracker writes are off, so nothing was written.
pub async fn write(args: &[&str]) -> Result<bool, String> {
    write_by(args, gh(args)).await
}

async fn write_by(
    args: &[&str],
    call: impl Future<Output = Result<String, String>>,
) -> Result<bool, String> {
    if !tracker_writes::allow(&format!("gh {}", args.join(" "))) {
        return Ok(false);
    }
    let written = call.await.map(|_| true);
    // GitHub asks for at least one second between mutating requests.
    tokio::time::sleep(Duration::from_secs(1)).await;
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poll_that_began_before_a_replace_is_dropped() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let state = AppState::new(db, "unused".into(), Duration::ZERO, Duration::ZERO, 24);
        let url = "https://github.com/acme/widgets";
        let tracker = Tracker::GitHub(Repo::of(url).unwrap());
        let poll = PollResult::waiting(tracker.clone(), vec![None]);
        state.polls.lock().unwrap().insert(1, poll);
        let status = || state.polls.lock().unwrap()[&1].status;

        replace(&state, 1, &tracker, 41, &[], None);
        assert!(!record(&state, 1, &tracker, Some(0), Ok(vec![])));
        assert!(status() == Status::Waiting);

        assert!(record(&state, 1, &tracker, Some(1), Ok(vec![])));
        assert!(status() == Status::Ok);
    }

    #[test]
    fn a_work_item_that_is_gone_for_every_project_leaves_the_others_too() {
        let none = json!({"nodes": []});
        let issue = json!({"number": 41, "title": "", "url": "", "body": "", "state": "OPEN",
            "labels": none, "assignees": none, "closedByPullRequestsReferences": none});
        let page = json!({"data": {"viewer": {"login": "me"}, "repository": {"issue": issue}}});
        let old = || vec![derive_shown(from_issue(&page.to_string()).unwrap())];
        let azure = "https://dev.azure.com/acme/farm";
        for (url, kept, is_gone) in [
            ("https://github.com/acme/widgets", &[][..], true),
            (azure, &[41], true),
            (azure, &[], false),
            (azure, &[42], false),
        ] {
            let db = rusqlite::Connection::open_in_memory().unwrap();
            let state = AppState::new(db, "unused".into(), Duration::ZERO, Duration::ZERO, 24);
            let tracker = Tracker::at(url, &Scope::default()).unwrap();
            for id in [1, 2] {
                let mut poll = PollResult::waiting(tracker.clone(), vec![None]);
                poll.work_items = Some(old());
                state.polls.lock().unwrap().insert(id, poll);
            }
            let listed = |id| state.polls.lock().unwrap()[&id].work_items.clone().unwrap();

            replace(&state, 1, &tracker, 41, kept, None);

            assert!(listed(1).is_empty());
            assert_eq!(listed(2).is_empty(), is_gone, "{url} {kept:?}");
            let in_flight = record(&state, 2, &tracker, Some(0), Ok(old()));
            assert_eq!(in_flight, !is_gone, "{url} {kept:?}");
            assert_eq!(listed(2).is_empty(), is_gone, "{url} {kept:?}");
        }
    }
}
